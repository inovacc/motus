//! This machine's identity: one self-signed certificate (P-256, valid ten years), made on first
//! use and used as client and as server. The certificate is stored in the clear; the private key
//! only sealed with DPAPI (label `motus-link-key/1`). There is no authority: a machine is the
//! SHA-256 of its certificate, its pin.
//!
//! A key that does not unseal or parse, or a certificate that does not belong to it, is an error
//! that names the file. Nothing here regenerates an identity once one exists, and there is no
//! reset: a new identity would break every pairing.
//!
//! Deviation: the original ran a certificate authority and issued certificates from it; here
//! there is one certificate per machine and no authority. The technique taken from it is the
//! write that is never seen half done (see `files`).

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair};
use sha2::{Digest, Sha256};
use time::{Date, Duration, Month, OffsetDateTime, PrimitiveDateTime, Time};

use crate::files::{Lock, write_atomic};

/// The certificate, in the clear (DER).
pub const CERTIFICATE_FILE: &str = "identity.cert";
/// The private key (PKCS#8 DER), sealed with DPAPI. Never written any other way.
pub const KEY_FILE: &str = "identity.key";
/// Held while an identity is created or loaded, so two processes starting at once end with one.
pub const LOCK_FILE: &str = "identity.lock";
/// DPAPI's entropy for the key.
pub const KEY_LABEL: &[u8] = b"motus-link-key/1";

/// How long the certificate is valid, in days.
const VALID_DAYS: i64 = 3650;

/// The private key bytes: out of `Debug`, not `Clone`, overwritten when dropped.
struct KeyBytes(Vec<u8>);

impl Drop for KeyBytes {
    fn drop(&mut self) {
        // Best effort without `unsafe` or a new dependency: the compiler is free to remove a
        // write that nothing reads, and `black_box` is what keeps it from doing so here.
        for byte in self.0.iter_mut() {
            *byte = 0;
        }
        std::hint::black_box(&self.0);
    }
}

pub struct Identity {
    /// The certificate, DER.
    pub certificate_der: Vec<u8>,
    /// Lower-case hex SHA-256 of the certificate.
    pub pin: String,
    key: KeyBytes,
}

impl Identity {
    /// The private key as PKCS#8 DER, for the TLS layer. Do not log it, copy it into a file or
    /// keep it longer than the connection set-up needs.
    pub fn private_key_pkcs8(&self) -> &[u8] {
        &self.key.0
    }

    /// What the certificate says about itself (dates, key type).
    pub fn info(&self) -> Result<CertInfo> {
        describe(&self.certificate_der)
    }
}

impl fmt::Debug for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity")
            .field("pin", &self.pin)
            .field(
                "certificate_der",
                &format_args!("{} bytes", self.certificate_der.len()),
            )
            .field("key", &"<sealed, not shown>")
            .finish()
    }
}

/// Lower-case hex SHA-256 of a certificate's DER: the pin.
pub fn pin(certificate_der: &[u8]) -> String {
    Sha256::digest(certificate_der)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Loads this machine's identity from `dir` (the caller's `<data>\link`), making it on first
/// use. `name` is only the common name of a new certificate: nobody checks it. Creation and
/// loading happen under a lock, so two processes starting at once end with one identity.
///
/// It is an error, naming the file, when the sealed key does not unseal or parse, when the
/// certificate is not one a key could belong to, when the two do not match, or when only one of
/// the two files exists. None of these is repaired or replaced.
pub fn load_or_create(dir: &Path, name: &str) -> Result<Identity> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let _lock = Lock::acquire(&dir.join(LOCK_FILE))?;
    let cert_path = dir.join(CERTIFICATE_FILE);
    let key_path = dir.join(KEY_FILE);
    match (cert_path.exists(), key_path.exists()) {
        (true, true) => load(dir),
        (false, false) => create(dir, name),
        (true, false) => bail!(
            "{} exists but {} does not: the identity is incomplete and is not made again, \
             because a new one would break every pairing",
            cert_path.display(),
            key_path.display()
        ),
        (false, true) => bail!(
            "{} exists but {} does not: the identity is incomplete and is not made again, \
             because a new one would break every pairing",
            key_path.display(),
            cert_path.display()
        ),
    }
}

fn create(dir: &Path, name: &str) -> Result<Identity> {
    let key_pair = KeyPair::generate().map_err(|e| anyhow!("generating the key: {e}"))?;
    let mut params = CertificateParams::default();
    params.distinguished_name.push(DnType::CommonName, name);
    params.extended_key_usages = vec![
        ExtendedKeyUsagePurpose::ServerAuth,
        ExtendedKeyUsagePurpose::ClientAuth,
    ];
    // An hour back, so a peer whose clock is a little behind does not see a certificate from the
    // future.
    let now = OffsetDateTime::now_utc();
    params.not_before = now - Duration::hours(1);
    params.not_after = now + Duration::days(VALID_DAYS);
    let certificate = params
        .self_signed(&key_pair)
        .map_err(|e| anyhow!("signing the certificate: {e}"))?;
    let certificate_der = certificate.der().to_vec();
    let key = KeyBytes(key_pair.serialize_der());

    let sealed = seal(&key.0)?;
    // The key first, the certificate last: the certificate is what makes an identity exist.
    write_atomic(&dir.join(KEY_FILE), &sealed)?;
    write_atomic(&dir.join(CERTIFICATE_FILE), &certificate_der)?;
    Ok(Identity {
        pin: pin(&certificate_der),
        certificate_der,
        key,
    })
}

fn load(dir: &Path) -> Result<Identity> {
    let cert_path = dir.join(CERTIFICATE_FILE);
    let key_path = dir.join(KEY_FILE);
    let certificate_der = crate::files::read_capped(&cert_path)
        .with_context(|| format!("reading the certificate {}", cert_path.display()))?;
    let sealed = crate::files::read_capped(&key_path)
        .with_context(|| format!("reading the sealed key {}", key_path.display()))?;
    let key = KeyBytes(unseal(&sealed).with_context(|| {
        format!(
            "{} does not unseal (another Windows user or machine, or the file is damaged); \
             it was left as it is",
            key_path.display()
        )
    })?);
    let key_pair = KeyPair::try_from(key.0.as_slice()).map_err(|e| {
        anyhow!(
            "{} unsealed but is not a usable key: {e}; it was left as it is",
            key_path.display()
        )
    })?;
    let info = describe(&certificate_der)
        .with_context(|| format!("{} is not a usable certificate", cert_path.display()))?;
    if !info.p256 {
        bail!("{} does not hold a P-256 key", cert_path.display());
    }
    if info.public_key != key_pair.public_key_raw() {
        bail!(
            "{} does not belong to the key in {}; neither was changed",
            cert_path.display(),
            key_path.display()
        );
    }
    Ok(Identity {
        pin: pin(&certificate_der),
        certificate_der,
        key,
    })
}

#[cfg(windows)]
fn seal(plain: &[u8]) -> Result<Vec<u8>> {
    win32::dpapi::protect(plain, KEY_LABEL).map_err(|e| anyhow!("sealing the key: {e}"))
}

#[cfg(windows)]
fn unseal(sealed: &[u8]) -> Result<Vec<u8>> {
    win32::dpapi::unprotect(sealed, KEY_LABEL).map_err(|e| anyhow!("{e}"))
}

/// Motus runs on Windows only; elsewhere the key could not be sealed, so nothing is stored.
#[cfg(not(windows))]
fn seal(_plain: &[u8]) -> Result<Vec<u8>> {
    bail!("sealing a key needs Windows")
}

#[cfg(not(windows))]
fn unseal(_sealed: &[u8]) -> Result<Vec<u8>> {
    bail!("unsealing a key needs Windows")
}

/// What a certificate's DER says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    pub not_before: OffsetDateTime,
    pub not_after: OffsetDateTime,
    /// Whether the public key is an elliptic-curve key on P-256 (prime256v1).
    pub p256: bool,
    /// The public key point as the certificate holds it (uncompressed, 65 bytes for P-256).
    pub public_key: Vec<u8>,
}

/// The AlgorithmIdentifier of a P-256 key, exactly: the content of a SEQUENCE of the OID
/// id-ecPublicKey (1.2.840.10045.2.1) and the OID prime256v1 (1.2.840.10045.3.1.7).
const P256_ALGORITHM: [u8; 19] = [
    0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE, 0x3D,
    0x03, 0x01, 0x07,
];

/// Reads the few fields of a certificate that identity needs. A small, strict reader of DER,
/// enough for the certificates this package makes: no input, however hostile, can make it panic,
/// and anything it cannot read, or that is not exactly the shape it expects (trailing bytes,
/// indefinite or non-minimal lengths, wrong tags), is an error.
///
/// `p256` is true only when the key's AlgorithmIdentifier is exactly a SEQUENCE of id-ecPublicKey
/// and prime256v1 and the key is a BIT STRING with no unused bits holding a 65-byte uncompressed
/// point (it starts with 0x04).
///
/// The certificate's own signature is NOT verified here. That is acceptable at this layer: the
/// certificate is self-signed, so its signature proves nothing a stranger could not forge, and
/// what trust rests on is different and is checked elsewhere: a peer is the SHA-256 pin of the
/// whole DER (so no byte of a certificate can change unnoticed), and this machine's own
/// certificate must carry the public key of the sealed private key (`load` compares them).
pub fn describe(der: &[u8]) -> Result<CertInfo> {
    let bad = |what: &str| anyhow!("not a certificate in DER: {what}");
    let (certificate, rest) = element(der, 0x30).ok_or_else(|| bad("the outer SEQUENCE"))?;
    if !rest.is_empty() {
        return Err(bad("bytes after the certificate"));
    }
    let (tbs, rest) = element(certificate, 0x30).ok_or_else(|| bad("tbsCertificate"))?;
    let (_, rest) = element(rest, 0x30).ok_or_else(|| bad("signatureAlgorithm"))?;
    let (_, rest) = element(rest, 0x03).ok_or_else(|| bad("signatureValue"))?;
    if !rest.is_empty() {
        return Err(bad("bytes after the signature"));
    }

    let mut fields = Vec::new();
    let mut rest = tbs;
    while !rest.is_empty() {
        let (tag, content, after) = tlv(rest).ok_or_else(|| bad("an element of tbsCertificate"))?;
        fields.push((tag, content));
        rest = after;
    }
    // [0] version (optional), serial, signature, issuer, validity, subject, public key; then
    // optional extensions, which are not read.
    let skip = usize::from(fields.first().is_some_and(|(tag, _)| *tag == 0xA0));
    let Some(
        [
            (0x02, _),
            (0x30, _),
            (0x30, _),
            (0x30, validity),
            (0x30, _),
            (0x30, spki),
            ..,
        ],
    ) = fields.get(skip..)
    else {
        return Err(bad("the fields of tbsCertificate"));
    };
    let (t1, not_before, after) = tlv(validity).ok_or_else(|| bad("notBefore"))?;
    let (t2, not_after, after) = tlv(after).ok_or_else(|| bad("notAfter"))?;
    if !after.is_empty() {
        return Err(bad("bytes after notAfter"));
    }
    let not_before = parse_time(t1, not_before)?;
    let not_after = parse_time(t2, not_after)?;

    let (algorithm, after) = element(spki, 0x30).ok_or_else(|| bad("the key algorithm"))?;
    let (bits, after) = element(after, 0x03).ok_or_else(|| bad("the public key"))?;
    if !after.is_empty() {
        return Err(bad("bytes after the public key"));
    }
    let (unused, point) = bits
        .split_first()
        .ok_or_else(|| bad("an empty public key"))?;
    let p256 = algorithm == P256_ALGORITHM
        && *unused == 0
        && point.len() == 65
        && point.first() == Some(&4);
    Ok(CertInfo {
        not_before,
        not_after,
        p256,
        public_key: point.to_vec(),
    })
}

/// One DER element: its tag, its content and what follows it. `None` for anything that is not
/// well-formed DER or runs past the buffer: a high-tag-number tag, an indefinite length, a
/// non-minimal length, a length of more than four bytes, a length larger than what is left.
/// Nothing here indexes: every access is a checked `get`.
fn tlv(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *bytes.first()?;
    if tag & 0x1F == 0x1F {
        return None;
    }
    let first = *bytes.get(1)?;
    let (len, header) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let count = usize::from(first & 0x7F);
        if count == 0 || count > 4 {
            return None;
        }
        let digits = bytes.get(2..2 + count)?;
        if digits.first() == Some(&0) {
            return None;
        }
        let len = digits
            .iter()
            .fold(0usize, |len, b| (len << 8) | usize::from(*b));
        if len < 0x80 {
            return None;
        }
        (len, 2 + count)
    };
    let end = header.checked_add(len)?;
    Some((tag, bytes.get(header..end)?, bytes.get(end..)?))
}

/// An element with this tag: its content and what follows it.
fn element(bytes: &[u8], tag: u8) -> Option<(&[u8], &[u8])> {
    let (found, content, rest) = tlv(bytes)?;
    (found == tag).then_some((content, rest))
}

/// A UTCTime (`YYMMDDHHMMSSZ`, years 1950 to 2049) or GeneralizedTime (`YYYYMMDDHHMMSSZ`), read
/// as bytes: it must be ASCII digits and a final `Z`, so no input is ever sliced as text.
fn parse_time(tag: u8, content: &[u8]) -> Result<OffsetDateTime> {
    let shown = String::from_utf8_lossy(content);
    let bad = || anyhow!("a time in a form this reader does not know: {shown:?}");
    // `n` ASCII digits at `at`, as a number.
    let number = |at: usize, n: usize| -> Option<i32> {
        content.get(at..at + n)?.iter().try_fold(0i32, |acc, b| {
            b.is_ascii_digit().then(|| acc * 10 + i32::from(b - b'0'))
        })
    };
    let (year, at) = match (tag, content.len()) {
        (0x17, 13) => {
            let yy = number(0, 2).ok_or_else(bad)?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, 2)
        }
        (0x18, 15) => (number(0, 4).ok_or_else(bad)?, 4),
        _ => return Err(bad()),
    };
    if content.last() != Some(&b'Z') {
        return Err(bad());
    }
    let field = |i: usize| number(at + i, 2).ok_or_else(bad);
    let date = Date::from_calendar_date(
        year,
        Month::try_from(u8::try_from(field(0)?)?).map_err(|_| bad())?,
        u8::try_from(field(2)?)?,
    )
    .map_err(|_| bad())?;
    let time = Time::from_hms(
        u8::try_from(field(4)?)?,
        u8::try_from(field(6)?)?,
        u8::try_from(field(8)?)?,
    )
    .map_err(|_| bad())?;
    Ok(PrimitiveDateTime::new(date, time).assume_utc())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};

    fn files_under(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in std::fs::read_dir(&d).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let bytes = std::fs::read(&path).unwrap();
                    out.push((path, bytes));
                }
            }
        }
        out
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
    }

    #[test]
    fn created_once_and_loaded_the_same_the_second_time() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        let first = load_or_create(&dir, "desk").unwrap();
        let second = load_or_create(&dir, "another-name-is-ignored").unwrap();
        assert_eq!(first.pin, second.pin);
        assert_eq!(first.certificate_der, second.certificate_der);
        assert_eq!(first.private_key_pkcs8(), second.private_key_pkcs8());
        assert_eq!(first.pin.len(), 64);
        assert!(
            first
                .pin
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_eq!(first.pin, pin(&first.certificate_der));
    }

    #[test]
    fn the_key_is_never_on_disk_unsealed_and_no_temporary_file_is_left() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        let identity = load_or_create(&dir, "desk").unwrap();
        let key = identity.private_key_pkcs8().to_vec();
        assert!(key.len() > 30);
        // `02 01 01` (ECPrivateKey version 1) then `04 20` (an octet string of 32 bytes).
        let at = key
            .windows(5)
            .position(|w| w == [0x02, 0x01, 0x01, 0x04, 0x20])
            .expect("the scalar's place in the PKCS#8 key");
        let scalar = &key[at + 5..at + 37];
        let files = files_under(tmp.path());
        let names: BTreeSet<String> = files
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            BTreeSet::from([
                CERTIFICATE_FILE.to_string(),
                KEY_FILE.to_string(),
                LOCK_FILE.to_string()
            ]),
            "unexpected files (a temporary one left?)"
        );
        for (path, bytes) in &files {
            assert!(!contains(bytes, &key), "the key is in {}", path.display());
            assert!(
                !contains(bytes, b"PRIVATE KEY"),
                "PRIVATE KEY in {}",
                path.display()
            );
            // Nor the 32-byte secret scalar inside the PKCS#8 wrapper (the public point that
            // follows it is in the certificate, as it should be).
            assert!(!contains(bytes, scalar), "{}", path.display());
        }
        // The sealed file really is sealed: it does not unseal without the label.
        let sealed = std::fs::read(dir.join(KEY_FILE)).unwrap();
        assert!(win32::dpapi::unprotect(&sealed, b"another label").is_err());
        assert_eq!(win32::dpapi::unprotect(&sealed, KEY_LABEL).unwrap(), key);
    }

    #[test]
    fn a_corrupt_sealed_key_is_an_error_naming_the_file_and_changes_nothing() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        load_or_create(&dir, "desk").unwrap();
        let key_path = dir.join(KEY_FILE);
        let mut sealed = std::fs::read(&key_path).unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 0xFF;
        std::fs::write(&key_path, &sealed).unwrap();
        let before = files_under(&dir);
        let err = format!("{:#}", load_or_create(&dir, "desk").unwrap_err());
        assert!(err.contains(KEY_FILE), "{err}");
        let mut after = files_under(&dir);
        let mut before = before;
        before.sort();
        after.sort();
        assert_eq!(before, after, "a file was changed");
    }

    #[test]
    fn a_sealed_key_that_is_not_a_key_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        load_or_create(&dir, "desk").unwrap();
        let junk = win32::dpapi::protect(b"not a pkcs8 key at all", KEY_LABEL).unwrap();
        std::fs::write(dir.join(KEY_FILE), junk).unwrap();
        let err = format!("{:#}", load_or_create(&dir, "desk").unwrap_err());
        assert!(
            err.contains(KEY_FILE) && err.contains("not a usable key"),
            "{err}"
        );
    }

    #[test]
    fn a_certificate_swapped_for_another_is_an_error_and_nothing_is_regenerated() {
        let tmp = tempfile::tempdir().unwrap();
        let mine = tmp.path().join("mine");
        let other = tmp.path().join("other");
        let identity = load_or_create(&mine, "desk").unwrap();
        let stranger = load_or_create(&other, "stranger").unwrap();
        assert_ne!(identity.pin, stranger.pin);
        std::fs::copy(other.join(CERTIFICATE_FILE), mine.join(CERTIFICATE_FILE)).unwrap();
        let err = format!("{:#}", load_or_create(&mine, "desk").unwrap_err());
        assert!(
            err.contains(CERTIFICATE_FILE) && err.contains("does not belong"),
            "{err}"
        );
        assert_eq!(
            std::fs::read(mine.join(CERTIFICATE_FILE)).unwrap(),
            stranger.certificate_der,
            "the certificate was replaced"
        );
    }

    #[test]
    fn half_an_identity_is_an_error_not_a_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        load_or_create(&dir, "desk").unwrap();
        for gone in [CERTIFICATE_FILE, KEY_FILE] {
            let tmp2 = tempfile::tempdir().unwrap();
            let copy = tmp2.path().join("link");
            std::fs::create_dir_all(&copy).unwrap();
            for keep in [CERTIFICATE_FILE, KEY_FILE] {
                if keep != gone {
                    std::fs::copy(dir.join(keep), copy.join(keep)).unwrap();
                }
            }
            let err = format!("{:#}", load_or_create(&copy, "desk").unwrap_err());
            assert!(err.contains(gone) && err.contains("incomplete"), "{err}");
            assert!(!copy.join(gone).exists(), "{gone} was made");
        }
    }

    #[test]
    fn concurrent_first_use_yields_one_identity() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = Arc::new(tmp.path().join("link"));
        let threads = 8;
        let barrier = Arc::new(Barrier::new(threads));
        let handles: Vec<_> = (0..threads)
            .map(|i| {
                let (dir, barrier) = (dir.clone(), barrier.clone());
                std::thread::spawn(move || {
                    barrier.wait();
                    let id = load_or_create(&dir, &format!("t{i}")).unwrap();
                    (id.pin.clone(), id.private_key_pkcs8().to_vec())
                })
            })
            .collect();
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let pins: BTreeSet<&String> = results.iter().map(|(p, _)| p).collect();
        assert_eq!(pins.len(), 1, "{pins:?}");
        assert!(results.iter().all(|(_, k)| k == &results[0].1));
        let again = load_or_create(&dir, "x").unwrap();
        assert_eq!(&again.pin, pins.iter().next().unwrap().as_str());
        let names: BTreeSet<String> = files_under(&dir)
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
    }

    #[test]
    fn the_certificate_is_p256_and_valid_about_ten_years() {
        let tmp = tempfile::tempdir().unwrap();
        let identity = load_or_create(&tmp.path().join("link"), "desk").unwrap();
        let info = identity.info().unwrap();
        assert!(info.p256, "the key is not P-256");
        assert_eq!(info.public_key.len(), 65, "an uncompressed P-256 point");
        let days = (info.not_after - info.not_before).whole_days();
        assert!((3650..=3652).contains(&days), "{days} days");
        let now = OffsetDateTime::now_utc();
        assert!(info.not_before <= now && now < info.not_after);
        assert!((info.not_after - now).whole_days() >= 3649);
        // The PKCS#8 key is P-256 too: the certificate's point is the key's.
        let pair = KeyPair::try_from(identity.private_key_pkcs8()).unwrap();
        assert_eq!(pair.public_key_raw(), info.public_key.as_slice());
    }

    #[test]
    fn debug_does_not_show_the_key() {
        let tmp = tempfile::tempdir().unwrap();
        let identity = load_or_create(&tmp.path().join("link"), "desk").unwrap();
        let shown = format!("{identity:?} {identity:#?}");
        let key = identity.private_key_pkcs8();
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        let list = format!("{key:?}");
        assert!(!shown.contains(&hex) && !shown.contains(&list[..list.len().min(40)]));
        assert!(shown.contains(&identity.pin));
    }

    #[test]
    fn the_der_reader_refuses_what_is_not_a_certificate() {
        assert!(describe(&[]).is_err());
        assert!(describe(b"not der").is_err());
        assert!(describe(&[0x30, 0x03, 0x01, 0x01, 0x00]).is_err());
        let tmp = tempfile::tempdir().unwrap();
        let identity = load_or_create(&tmp.path().join("link"), "d").unwrap();
        let cut = &identity.certificate_der[..identity.certificate_der.len() / 2];
        assert!(describe(cut).is_err());
    }

    /// A real certificate, made once for the tests below.
    fn real_certificate() -> Vec<u8> {
        let tmp = tempfile::tempdir().unwrap();
        load_or_create(&tmp.path().join("link"), "d")
            .unwrap()
            .certificate_der
            .clone()
    }

    /// Where `needle` first occurs in `haystack`.
    fn find(haystack: &[u8], needle: &[u8]) -> usize {
        haystack
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("the bytes are in the certificate")
    }

    #[test]
    fn hostile_input_is_an_error_and_never_a_panic() {
        // Tag, length and content that lie: nothing may panic, everything is an error.
        let table: Vec<(&str, Vec<u8>)> = vec![
            ("empty", vec![]),
            ("a tag only", vec![0x30]),
            ("zero length", vec![0x30, 0x00]),
            ("indefinite length", vec![0x30, 0x80, 0x00, 0x00]),
            ("length past the buffer", vec![0x30, 0x05, 0x01]),
            (
                "long form past the buffer",
                vec![0x30, 0x84, 0xFF, 0xFF, 0xFF, 0xFF, 0x01],
            ),
            ("five length bytes", vec![0x30, 0x85, 1, 0, 0, 0, 0, 0]),
            (
                "a length that overflows usize",
                [vec![0x30, 0x88], vec![0xFF; 8], vec![0x00]].concat(),
            ),
            ("a length with no bytes", vec![0x30, 0x82]),
            (
                "a non-minimal long length",
                vec![0x30, 0x81, 0x02, 0x05, 0x00],
            ),
            ("a leading-zero length", vec![0x30, 0x82, 0x00, 0x90, 0x00]),
            ("a high tag number", vec![0x3F, 0x01, 0x00]),
            (
                "a SEQUENCE of nothing inside nothing",
                vec![0x30, 0x02, 0x30, 0x00],
            ),
            ("the wrong outer tag", vec![0x31, 0x00]),
            ("text", b"-----BEGIN CERTIFICATE-----".to_vec()),
        ];
        for (what, bytes) in &table {
            assert!(describe(bytes).is_err(), "{what}");
        }

        // Trailing data after a real certificate.
        let mut with_tail = real_certificate();
        with_tail.push(0x00);
        assert!(describe(&with_tail).is_err(), "bytes after the certificate");

        // A multibyte time field, read as text, used to panic: the same number of bytes.
        let der = real_certificate();
        let at = find(&der, &[0x17, 0x0D]);
        let mut multibyte = der.clone();
        multibyte[at + 2..at + 15].copy_from_slice(
            "éééééé"
                .as_bytes()
                .iter()
                .chain(b"Z")
                .copied()
                .collect::<Vec<_>>()
                .as_slice(),
        );
        assert!(describe(&multibyte).is_err(), "a multibyte UTCTime");
        // The parser itself, for both forms and for text that is not digits.
        let cases: [(u8, &[u8]); 11] = [
            // `:` is not a digit, but it is the byte after `9`: a reader that only subtracts '0'
            // would read the month "0:" as 10.
            (0x17, b"260:27000000Z"),
            (0x17, "éééééé".as_bytes()),
            (0x17, "ééééééZ".as_bytes()),
            (0x18, "ééééééé".as_bytes()),
            (0x18, "éééééééZ".as_bytes()),
            (0x17, b"26AB27000000Z"),
            (0x17, b"261327000000Z"),
            (0x17, b"260230000000Z"),
            (0x17, b"260227250000Z"),
            (0x17, b"2602270000000"),
            (0x19, b"260227000000Z"),
        ];
        for (tag, content) in cases {
            assert!(parse_time(tag, content).is_err(), "{tag:#x} {content:?}");
        }
        assert!(parse_time(0x17, b"260227123456Z").is_ok());
        assert!(parse_time(0x18, b"20260227123456Z").is_ok());
    }

    #[test]
    fn every_prefix_of_a_real_certificate_is_an_error() {
        let der = real_certificate();
        assert!(describe(&der).is_ok());
        for n in 0..der.len() {
            assert!(describe(&der[..n]).is_err(), "a prefix of {n} bytes");
        }
    }

    #[test]
    fn random_byte_flips_of_a_real_certificate_never_panic() {
        let der = real_certificate();
        // xorshift64 with a fixed seed: the same flips every run.
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut errors = 0;
        for _ in 0..4000 {
            let mut hostile = der.clone();
            for _ in 0..=(next() % 3) {
                let at = (next() as usize) % hostile.len();
                hostile[at] = (next() & 0xFF) as u8;
            }
            if next() % 7 == 0 {
                let keep = (next() as usize) % hostile.len();
                hostile.truncate(keep);
            }
            if describe(&hostile).is_err() {
                errors += 1;
            }
        }
        assert!(
            errors > 100,
            "the flips changed nothing the reader notices: {errors}"
        );
    }

    #[test]
    fn lengths_are_read_as_der_wants_them() {
        // Short and long forms, minimal.
        assert_eq!(tlv(&[0x04, 0x01, 0xAA]), Some((0x04, &[0xAA][..], &[][..])));
        let mut long = vec![0x04, 0x81, 0x80];
        long.extend([0u8; 0x80]);
        long.push(0x07);
        let (tag, content, rest) = tlv(&long).unwrap();
        assert_eq!((tag, content.len(), rest), (0x04, 0x80, &[0x07][..]));
        // Not minimal, indefinite, too long, past the end.
        assert!(tlv(&[0x04, 0x81, 0x05, 1, 2, 3, 4, 5]).is_none());
        assert!(tlv(&[0x04, 0x82, 0x00, 0x80]).is_none());
        assert!(tlv(&[0x04, 0x80]).is_none());
        assert!(tlv(&[0x04, 0x85, 1, 0, 0, 0, 0]).is_none());
        assert!(tlv(&[0x04, 0x03, 1]).is_none());
        assert!(tlv(&[0x1F, 0x01, 0x00]).is_none());
    }

    #[test]
    fn the_key_must_be_exactly_a_p256_key_to_count_as_one() {
        let der = real_certificate();
        let info = describe(&der).unwrap();
        assert!(info.p256);
        // The AlgorithmIdentifier sits before the BIT STRING: `30 13 <oids> 03 42 00 04 <point>`.
        let at = find(&der, &P256_ALGORITHM);
        let patched = |edit: &dyn Fn(&mut Vec<u8>)| {
            let mut copy = der.clone();
            edit(&mut copy);
            describe(&copy)
        };
        // Another curve (prime256v1's last byte changed): readable, and not P-256.
        assert!(!patched(&|d| d[at + 18] = 0x08).unwrap().p256);
        // Another algorithm OID.
        assert!(!patched(&|d| d[at + 8] = 0x03).unwrap().p256);
        // The OIDs in the other order, or with a different tag: not P-256.
        assert!(!patched(&|d| d[at] = 0x04).unwrap().p256);
        // Unused bits in the BIT STRING.
        assert!(!patched(&|d| d[at + 21] = 0x01).unwrap().p256);
        // A compressed point marker instead of 0x04.
        assert!(!patched(&|d| d[at + 22] = 0x02).unwrap().p256);
        // A BIT STRING that is not 65 bytes of point: the length byte shortened (it is a different
        // structure, so it is an error or not P-256, never accepted).
        assert!(patched(&|d| d[at + 20] = 0x41).map_or(true, |i| !i.p256));
        // The algorithm element with another tag (SET instead of SEQUENCE): an error.
        assert!(patched(&|d| d[at - 2] = 0x31).is_err());
        // The public key with another tag (OCTET STRING instead of BIT STRING): an error.
        assert!(patched(&|d| d[at + 19] = 0x04).is_err());
        // The intact certificate is still read.
        assert_eq!(describe(&der).unwrap(), info);
    }

    #[test]
    fn a_certificate_that_is_not_p256_is_refused_by_load_and_not_replaced() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("link");
        let identity = load_or_create(&dir, "desk").unwrap();
        let mut der = identity.certificate_der.clone();
        let at = find(&der, &P256_ALGORITHM);
        der[at + 18] = 0x08;
        std::fs::write(dir.join(CERTIFICATE_FILE), &der).unwrap();
        let err = format!("{:#}", load_or_create(&dir, "desk").unwrap_err());
        assert!(
            err.contains(CERTIFICATE_FILE) && err.contains("P-256"),
            "{err}"
        );
        assert_eq!(std::fs::read(dir.join(CERTIFICATE_FILE)).unwrap(), der);
    }
}
