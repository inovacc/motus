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
    let certificate_der = std::fs::read(&cert_path)
        .with_context(|| format!("reading the certificate {}", cert_path.display()))?;
    let sealed = std::fs::read(&key_path)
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

/// Reads the few fields of a certificate that identity needs. A small reader of DER, enough for
/// the certificates this package makes; anything it cannot read is an error.
pub fn describe(der: &[u8]) -> Result<CertInfo> {
    let bad = || anyhow!("not a certificate in DER");
    let (tag, certificate, _) = tlv(der).ok_or_else(bad)?;
    if tag != 0x30 {
        return Err(bad());
    }
    let (tag, tbs, _) = tlv(certificate).ok_or_else(bad)?;
    if tag != 0x30 {
        return Err(bad());
    }
    let mut fields = Vec::new();
    let mut rest = tbs;
    while let Some((tag, content, after)) = tlv(rest) {
        fields.push((tag, content));
        rest = after;
    }
    // [0] version (optional), serial, signature, issuer, validity, subject, public key.
    let skip = usize::from(fields.first().is_some_and(|(tag, _)| *tag == 0xA0));
    let [
        (_, _),
        (_, _),
        (_, _),
        (0x30, validity),
        (_, _),
        (0x30, spki),
        ..,
    ] = fields[skip..]
    else {
        return Err(bad());
    };
    let (t1, not_before, after) = tlv(validity).ok_or_else(bad)?;
    let (t2, not_after, _) = tlv(after).ok_or_else(bad)?;
    let not_before = parse_time(t1, not_before)?;
    let not_after = parse_time(t2, not_after)?;

    let (_, algorithm, after) = tlv(spki).ok_or_else(bad)?;
    let (tag, bits, _) = tlv(after).ok_or_else(bad)?;
    if tag != 0x03 || bits.first() != Some(&0) {
        return Err(bad());
    }
    // id-ecPublicKey, then prime256v1.
    const P256: [u8; 19] = [
        0x06, 0x07, 0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01, 0x06, 0x08, 0x2A, 0x86, 0x48, 0xCE,
        0x3D, 0x03, 0x01, 0x07,
    ];
    let p256 = algorithm == P256;
    Ok(CertInfo {
        not_before,
        not_after,
        p256,
        public_key: bits[1..].to_vec(),
    })
}

/// One DER element: its tag, its content and what follows it.
fn tlv(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *bytes.first()?;
    let first = *bytes.get(1)?;
    let (len, header) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let count = usize::from(first & 0x7F);
        if count == 0 || count > 4 {
            return None;
        }
        let mut len = 0usize;
        for b in bytes.get(2..2 + count)? {
            len = (len << 8) | usize::from(*b);
        }
        (len, 2 + count)
    };
    let content = bytes.get(header..header.checked_add(len)?)?;
    Some((tag, content, &bytes[header + len..]))
}

/// A UTCTime (`YYMMDDHHMMSSZ`, years 1950 to 2049) or GeneralizedTime (`YYYYMMDDHHMMSSZ`).
fn parse_time(tag: u8, content: &[u8]) -> Result<OffsetDateTime> {
    let text = std::str::from_utf8(content).context("a time that is not text")?;
    let digits = |s: &str| -> Result<i32> { s.parse().with_context(|| format!("time {text:?}")) };
    let (year, rest) = match tag {
        0x17 if text.len() == 13 => {
            let yy = digits(&text[..2])?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, &text[2..])
        }
        0x18 if text.len() == 15 => (digits(&text[..4])?, &text[4..]),
        _ => bail!("a time in a form this reader does not know: {text:?}"),
    };
    if !rest.ends_with('Z') {
        bail!("a time that is not UTC: {text:?}");
    }
    let part = |i: usize| digits(&rest[i..i + 2]);
    let date = Date::from_calendar_date(
        year,
        Month::try_from(u8::try_from(part(0)?)?).context("month")?,
        u8::try_from(part(2)?)?,
    )
    .context("date")?;
    let time = Time::from_hms(
        u8::try_from(part(4)?)?,
        u8::try_from(part(6)?)?,
        u8::try_from(part(8)?)?,
    )
    .context("time of day")?;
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
}
