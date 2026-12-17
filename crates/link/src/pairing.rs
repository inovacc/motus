//! Pairing two machines over one TCP connection (design, CUJ 1 and "Trust"): each side commits to
//! what it will show, both reveal, both persons compare a nine-digit code and answer, and a peer
//! file is written on a side only when both accepted. Blocking `std` sockets, no TLS: what is
//! sent is two certificates (never a key) and a few decisions, and what protects it is the code
//! the two persons compare.
//!
//! The wire is one JSON object per line, each line at most [`MAX_LINE`] bytes, each read under a
//! deadline, every object carrying `"v": 1`. In order (the dialer is the machine that connects):
//!
//! 1. dialer sends `commit` (SHA-256 of its offer's encoding),
//! 2. listener sends `commit`,
//! 3. dialer sends `offer` (its name, certificate, host, nonce); the listener checks it against
//!    the commitment it received first,
//! 4. listener sends `offer`; the dialer checks it the same way,
//! 5. each person compares [`code`] and answers; each side then sends `decision`.
//!
//! Both sides commit before either reveals, so neither can choose its offer after seeing the
//! other's: a machine in the middle cannot grind an offer that makes two codes agree.
//!
//! Anything oversized, malformed, out of order, of another version, late, or dropped ends the
//! session with an error and stores nothing.
//!
//! Deviation: the original committed only on the dialer's side, had the listener's person retype
//! the code, and issued certificates from an authority; here both sides commit, the person types
//! `yes`, and the grants each side gives are chosen in the session and stored only on that side.

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::grants::{ALL, Grant};
use crate::identity::{self, Identity};
use crate::peers::{Entry, Peer, Store, valid_host, valid_name};

/// The port `motus pair listen` opens by default.
pub const PAIRING_PORT: u16 = 47332;
/// The port a running node listens on for peers (a constant here for the firewall script and for
/// later use; pairing does not use it).
pub const LINK_PORT: u16 = 47331;
/// The protocol number every line carries.
pub const VERSION: u32 = 1;
/// The label the code is derived under.
pub const LABEL: &str = "motus-pair/1";
/// The longest line, newline excluded.
pub const MAX_LINE: usize = 16 * 1024;
/// The time to wait for the listener to be reached, by default.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// How long `listen` waits for a connection, by default.
pub const LISTEN_DEADLINE: Duration = Duration::from_secs(5 * 60);

/// A connection the session can read with a timeout and ask where it comes from. `TcpStream`
/// is one; a test wraps it to record what is sent.
pub trait Channel: Read + Write {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
    fn peer_ip(&self) -> Option<IpAddr>;
}

impl Channel for TcpStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }

    fn peer_ip(&self) -> Option<IpAddr> {
        self.peer_addr().ok().map(|a| a.ip())
    }
}

/// Why a pairing did not happen. Nothing is stored in any of these cases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairError {
    /// No answer at the address (the Codes table's `unreachable`).
    Unreachable(String),
    /// The other side speaks another protocol number (`incompatible`).
    Incompatible(String),
    /// A read or a wait ran out of time.
    Timeout(&'static str),
    /// A line that is too long, not JSON, not what comes next, or a connection that closed.
    Protocol(String),
    /// The offer revealed is not the one committed to first.
    CommitmentMismatch,
    /// An offer that cannot be shown: a bad name, certificate or host, or one that is this
    /// machine's own.
    InvalidOffer(String),
    /// A peer of that name is already stored with another certificate, or its file cannot be
    /// read, and `replace` was not given.
    Conflict(String),
    /// The socket or the peer files failed.
    Io(String),
}

impl PairError {
    /// The code of the design's table, or `failed` for what has no row of its own.
    pub fn code(&self) -> &'static str {
        match self {
            PairError::Unreachable(_) => "unreachable",
            PairError::Incompatible(_) => "incompatible",
            _ => "failed",
        }
    }
}

impl fmt::Display for PairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PairError::Unreachable(why) => write!(f, "unreachable: {why}"),
            PairError::Incompatible(why) => write!(f, "incompatible: {why}"),
            PairError::Timeout(what) => write!(f, "timed out waiting for {what}"),
            PairError::Protocol(why) => write!(f, "the other side broke the protocol: {why}"),
            PairError::CommitmentMismatch => f.write_str(
                "the other side revealed an offer that is not the one it committed to; \
                 someone may be in the middle",
            ),
            PairError::InvalidOffer(why) => write!(f, "the other side's offer is refused: {why}"),
            PairError::Conflict(why) => f.write_str(why),
            PairError::Io(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for PairError {}

/// A failed session, and whether the person had been shown the code yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFailure {
    pub code_shown: bool,
    pub error: PairError,
}

/// How a session that did not fail ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Both accepted; this peer was stored.
    Paired(Peer),
    /// This side's person declined; nothing stored.
    DeclinedByMe,
    /// The other side's person declined; nothing stored.
    DeclinedByPeer,
}

/// What one side tells the other about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub certificate_der: Vec<u8>,
    pub host: String,
    pub nonce: [u8; 32],
}

/// A field as it is hashed: its length as four bytes, big-endian, then its bytes. A field cannot
/// run into the next one, whatever the content.
fn lp(out: &mut Vec<u8>, field: &[u8]) {
    out.extend((field.len() as u32).to_be_bytes());
    out.extend(field);
}

impl Offer {
    /// The bytes that are committed to and compared: `lp("motus-pair/1 offer") lp(name)
    /// lp(certificate DER) lp(host) lp(nonce)`.
    pub fn encoding(&self) -> Vec<u8> {
        let mut out = Vec::new();
        lp(&mut out, format!("{LABEL} offer").as_bytes());
        lp(&mut out, self.name.as_bytes());
        lp(&mut out, &self.certificate_der);
        lp(&mut out, self.host.as_bytes());
        lp(&mut out, &self.nonce);
        out
    }

    /// SHA-256 of the encoding: what a side sends before it reveals.
    pub fn commitment(&self) -> [u8; 32] {
        Sha256::digest(self.encoding()).into()
    }
}

/// The nine-digit code both persons compare: the first eight bytes, as a big-endian number, of
/// `SHA-256( lp("motus-pair/1") lp(dialer's offer encoding) lp(listener's offer encoding) )`,
/// modulo 10^9, written with leading zeros. Both offers, whole, dialer first: a change to either
/// changes the code.
pub fn code(dialer: &Offer, listener: &Offer) -> String {
    let mut input = Vec::new();
    lp(&mut input, LABEL.as_bytes());
    lp(&mut input, &dialer.encoding());
    lp(&mut input, &listener.encoding());
    let digest = Sha256::digest(&input);
    let mut head = [0u8; 8];
    head.copy_from_slice(&digest[..8]);
    format!("{:09}", u64::from_be_bytes(head) % 1_000_000_000)
}

/// One line of the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase", deny_unknown_fields)]
pub enum Wire {
    Commit {
        v: u32,
        /// 64 hex digits.
        c: String,
    },
    Offer {
        v: u32,
        name: String,
        /// The certificate DER, in hex.
        certificate: String,
        host: String,
        /// 64 hex digits.
        nonce: String,
    },
    Decision {
        v: u32,
        accept: bool,
    },
}

impl Wire {
    pub fn commit(offer: &Offer) -> Wire {
        Wire::Commit {
            v: VERSION,
            c: to_hex(&offer.commitment()),
        }
    }

    pub fn offer(offer: &Offer) -> Wire {
        Wire::Offer {
            v: VERSION,
            name: offer.name.clone(),
            certificate: to_hex(&offer.certificate_der),
            host: offer.host.clone(),
            nonce: to_hex(&offer.nonce),
        }
    }

    pub fn decision(accept: bool) -> Wire {
        Wire::Decision { v: VERSION, accept }
    }

    /// The line as sent: JSON and a newline.
    pub fn to_line(&self) -> Vec<u8> {
        let mut line = serde_json::to_vec(self).unwrap_or_default();
        line.push(b'\n');
        line
    }

    /// Reads one line (without its newline): of the right size, JSON, of this protocol number,
    /// one of the three messages with nothing unknown in it.
    pub fn parse(line: &[u8]) -> Result<Wire, PairError> {
        if line.len() > MAX_LINE {
            return Err(PairError::Protocol("a line that is too long".into()));
        }
        let value: serde_json::Value = serde_json::from_slice(line)
            .map_err(|_| PairError::Protocol("a line that is not JSON".into()))?;
        match value.get("v").and_then(serde_json::Value::as_u64) {
            Some(v) if v == u64::from(VERSION) => {}
            Some(v) => {
                return Err(PairError::Incompatible(format!(
                    "protocol {v}, this side speaks {VERSION}"
                )));
            }
            None => return Err(PairError::Protocol("a line without a version".into())),
        }
        serde_json::from_value(value)
            .map_err(|e| PairError::Protocol(format!("a line that is not a message: {e}")))
    }
}

impl Offer {
    /// The offer a `Wire::Offer` carries; every field is checked for shape (hex, 32-byte nonce).
    pub fn from_wire(wire: &Wire) -> Result<Offer, PairError> {
        let Wire::Offer {
            name,
            certificate,
            host,
            nonce,
            ..
        } = wire
        else {
            return Err(PairError::Protocol("not an offer".into()));
        };
        let nonce: [u8; 32] = from_hex(nonce)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| PairError::Protocol("a nonce that is not 32 bytes in hex".into()))?;
        let certificate_der = from_hex(certificate)
            .ok_or_else(|| PairError::Protocol("a certificate that is not hex".into()))?;
        Ok(Offer {
            name: name.clone(),
            certificate_der,
            host: host.clone(),
            nonce,
        })
    }
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.is_ascii() {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// What the person is told about the other machine before they compare the codes.
#[derive(Debug, Clone)]
pub struct PeerView<'a> {
    pub name: &'a str,
    pub host: &'a str,
    /// Lower-case hex SHA-256 of its certificate.
    pub pin: &'a str,
    /// Where the connection came from.
    pub address: Option<IpAddr>,
}

/// The sentence of each grant as the person is shown it, in the order of [`ALL`]: the design's
/// words, from [`Grant::sentence`].
pub fn grant_menu() -> Vec<(Grant, &'static str)> {
    ALL.into_iter().map(|g| (g, g.sentence())).collect()
}

/// The person at one side's console.
pub trait Prompt {
    /// Shows the code and the other machine, and asks whether the codes match. `true` only for
    /// an answer of exactly `yes`.
    fn confirm_code(&mut self, code: &str, peer: &PeerView<'_>) -> io::Result<bool>;

    /// Asks which grants the OTHER machine gets, showing each with [`grant_menu`]'s sentence.
    /// The answer is stored on this side; it is not sent.
    fn choose_grants(&mut self, peer: &PeerView<'_>) -> io::Result<Vec<Grant>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The side that connects.
    Dialer,
    /// The side that accepted.
    Listener,
}

/// What this side is.
pub struct Local<'a> {
    pub identity: &'a Identity,
    pub name: &'a str,
    /// The name the other side should dial afterwards.
    pub host: &'a str,
}

/// How long each wait is.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// For each line of the exchange (commitments, offers).
    pub line: Duration,
    /// For the other side's decision: a person is answering, so it is long.
    pub decision: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Timeouts {
            line: Duration::from_secs(10),
            decision: Duration::from_secs(5 * 60),
        }
    }
}

/// What a session needs besides the connection.
pub struct Policy<'a> {
    pub store: &'a Store,
    /// Replace a peer of the same name that has another certificate (or an unreadable file).
    /// The old grants are not carried over.
    pub replace: bool,
    pub timeouts: Timeouts,
}

fn io_error(e: &io::Error) -> PairError {
    match e.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => PairError::Timeout("the other side"),
        _ => PairError::Io(e.to_string()),
    }
}

/// Reads one line from `chan`, keeping what follows it in `pending`. The whole wait is bounded
/// by `timeout`, however slowly bytes arrive.
fn read_line<C: Channel>(
    chan: &mut C,
    pending: &mut Vec<u8>,
    timeout: Duration,
    what: &'static str,
) -> Result<Vec<u8>, PairError> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(end) = pending.iter().position(|b| *b == b'\n') {
            let mut line: Vec<u8> = pending.drain(..=end).collect();
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.len() > MAX_LINE {
                return Err(PairError::Protocol("a line that is too long".into()));
            }
            return Ok(line);
        }
        if pending.len() > MAX_LINE {
            return Err(PairError::Protocol("a line that is too long".into()));
        }
        let left = deadline
            .checked_duration_since(Instant::now())
            .filter(|d| !d.is_zero())
            .ok_or(PairError::Timeout(what))?;
        chan.set_read_timeout(Some(left))
            .map_err(|e| io_error(&e))?;
        let mut chunk = [0u8; 1024];
        match chan.read(&mut chunk) {
            Ok(0) => return Err(PairError::Protocol("the connection closed".into())),
            Ok(n) => pending.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(PairError::Timeout(what));
            }
            Err(e) => return Err(io_error(&e)),
        }
    }
}

fn send<C: Channel>(chan: &mut C, wire: &Wire) -> Result<(), PairError> {
    chan.write_all(&wire.to_line())
        .and_then(|()| chan.flush())
        .map_err(|e| io_error(&e))
}

fn receive<C: Channel>(
    chan: &mut C,
    pending: &mut Vec<u8>,
    timeout: Duration,
    what: &'static str,
) -> Result<Wire, PairError> {
    Wire::parse(&read_line(chan, pending, timeout, what)?)
}

fn expect_commit(wire: Wire) -> Result<[u8; 32], PairError> {
    match wire {
        Wire::Commit { c, .. } => from_hex(&c)
            .and_then(|b| b.try_into().ok())
            .ok_or_else(|| PairError::Protocol("a commitment that is not 32 bytes in hex".into())),
        _ => Err(PairError::Protocol("a commitment was expected".into())),
    }
}

fn expect_offer(wire: &Wire) -> Result<Offer, PairError> {
    match wire {
        Wire::Offer { .. } => Offer::from_wire(wire),
        _ => Err(PairError::Protocol("an offer was expected".into())),
    }
}

/// Everything an offer must satisfy before a person is shown anything from it.
fn validate_offer(offer: &Offer, local: &Local<'_>) -> Result<(), PairError> {
    let refuse = |why: &str| PairError::InvalidOffer(why.to_string());
    if !valid_name(&offer.name) {
        return Err(refuse(
            "its name is not a valid peer name ([a-z0-9-], 1 to 32, no device name)",
        ));
    }
    if !valid_host(&offer.host) {
        return Err(refuse("its host is not a host name or address"));
    }
    let info = identity::describe(&offer.certificate_der)
        .map_err(|e| PairError::InvalidOffer(format!("its certificate cannot be read: {e}")))?;
    if !info.p256 {
        return Err(refuse("its certificate does not hold a P-256 key"));
    }
    if offer.certificate_der == local.identity.certificate_der {
        return Err(refuse("its certificate is this machine's own"));
    }
    if offer.name == local.name {
        return Err(refuse("it has this machine's own name"));
    }
    Ok(())
}

/// Refuses to go on when a peer of that name is stored with another certificate, or its file
/// cannot be read, unless `replace`. A peer with the same certificate is fine: its grants are
/// replaced by the ones chosen now.
fn check_existing(store: &Store, name: &str, pin: &str, replace: bool) -> Result<(), PairError> {
    let existing = store.exists(name).then(|| store.read(name));
    judge_existing(existing.as_ref(), name, pin, replace)
}

/// The rule of [`check_existing`] on what is stored (`None` when nothing is). The write uses it
/// again under the store's lock, so the answer cannot go stale between the look and the write.
fn judge_existing(
    existing: Option<&Entry>,
    name: &str,
    pin: &str,
    replace: bool,
) -> Result<(), PairError> {
    let Some(existing) = existing else {
        return Ok(());
    };
    if replace {
        return Ok(());
    }
    match existing {
        Entry::Readable(p) if p.pin == pin => Ok(()),
        Entry::Readable(_) => Err(PairError::Conflict(format!(
            "a peer named '{name}' is already paired with another certificate; if this really is \
             the same machine again, pair with --replace (its old grants are not kept)"
        ))),
        Entry::Unreadable { reason, .. } => Err(PairError::Conflict(format!(
            "a file for a peer named '{name}' exists and cannot be read ({reason}); pair with \
             --replace to overwrite it"
        ))),
    }
}

/// Runs one pairing on a connection. The code is shown only after both offers are in, checked
/// against their commitments and validated; a peer file is written only when both persons
/// accepted. The returned failure says whether the person had been shown the code.
pub fn run_session<C: Channel>(
    chan: &mut C,
    role: Role,
    local: &Local<'_>,
    policy: &Policy<'_>,
    prompt: &mut dyn Prompt,
) -> Result<Outcome, SessionFailure> {
    let early = |error: PairError| SessionFailure {
        code_shown: false,
        error,
    };
    let mut nonce = [0u8; 32];
    SystemRandom::new()
        .fill(&mut nonce)
        .map_err(|_| early(PairError::Io("no randomness".into())))?;
    let mine = Offer {
        name: local.name.to_string(),
        certificate_der: local.identity.certificate_der.clone(),
        host: local.host.to_string(),
        nonce,
    };
    let line = policy.timeouts.line;
    let mut pending = Vec::new();

    // Both commit before either reveals. The dialer goes first.
    let (their_commitment, theirs) = match role {
        Role::Dialer => {
            send(chan, &Wire::commit(&mine)).map_err(early)?;
            let commitment =
                expect_commit(receive(chan, &mut pending, line, "its commitment").map_err(early)?)
                    .map_err(early)?;
            send(chan, &Wire::offer(&mine)).map_err(early)?;
            let wire = receive(chan, &mut pending, line, "its offer").map_err(early)?;
            (commitment, expect_offer(&wire).map_err(early)?)
        }
        Role::Listener => {
            let commitment =
                expect_commit(receive(chan, &mut pending, line, "its commitment").map_err(early)?)
                    .map_err(early)?;
            send(chan, &Wire::commit(&mine)).map_err(early)?;
            let wire = receive(chan, &mut pending, line, "its offer").map_err(early)?;
            let theirs = expect_offer(&wire).map_err(early)?;
            // Checked before this side reveals its own offer.
            if theirs.commitment() != commitment {
                return Err(early(PairError::CommitmentMismatch));
            }
            send(chan, &Wire::offer(&mine)).map_err(early)?;
            (commitment, theirs)
        }
    };
    if role == Role::Dialer && theirs.commitment() != their_commitment {
        return Err(early(PairError::CommitmentMismatch));
    }

    validate_offer(&theirs, local).map_err(early)?;
    let pin = identity::pin(&theirs.certificate_der);
    check_existing(policy.store, &theirs.name, &pin, policy.replace).map_err(early)?;

    let code = match role {
        Role::Dialer => code(&mine, &theirs),
        Role::Listener => code(&theirs, &mine),
    };
    let address = chan.peer_ip();
    let view = PeerView {
        name: &theirs.name,
        host: &theirs.host,
        pin: &pin,
        address,
    };
    let late = |error: PairError| SessionFailure {
        code_shown: true,
        error,
    };
    let confirmed = prompt
        .confirm_code(&code, &view)
        .map_err(|e| late(io_error(&e)))?;
    let grants = if confirmed {
        prompt
            .choose_grants(&view)
            .map_err(|e| late(io_error(&e)))?
    } else {
        Vec::new()
    };

    send(chan, &Wire::decision(confirmed)).map_err(late)?;
    if !confirmed {
        // The other side's decision may already be on its way; reading it keeps the close from
        // being a reset that could swallow this decline. What it says changes nothing here.
        let _ = receive(
            chan,
            &mut pending,
            Duration::from_millis(500),
            "its decision",
        );
        return Ok(Outcome::DeclinedByMe);
    }
    let accepted = match receive(chan, &mut pending, policy.timeouts.decision, "its decision")
        .map_err(late)?
    {
        Wire::Decision { accept, .. } => accept,
        _ => {
            return Err(late(PairError::Protocol("a decision was expected".into())));
        }
    };
    if !accepted {
        return Ok(Outcome::DeclinedByPeer);
    }

    // Both accepted: the only place a peer file is written. What is stored under that name is
    // judged again and the file written under one lock of the store.
    let peer = Peer {
        name: theirs.name.clone(),
        pin,
        host: theirs.host.clone(),
        last_address: address.map(|a| a.to_string()),
        grants,
        suspended: false,
    };
    policy
        .store
        .put_if(&peer, |existing| {
            judge_existing(existing, &peer.name, &peer.pin, policy.replace)
        })
        .map_err(|e| late(PairError::Io(format!("storing the peer: {e:#}"))))?
        .map_err(late)?;
    Ok(Outcome::Paired(peer))
}

/// Whether a source address may even be talked to: private IPv4 (10/8, 172.16/12, 192.168/16)
/// and link-local (169.254/16, fe80::/10). Not loopback, not 100.64/10, not anything public. An
/// IPv4 address written as IPv6 (`::ffff:a.b.c.d`) is judged as the IPv4 address.
pub fn lan_only(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => lan_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => lan_v4(v4),
            None => lan_v6(v6),
        },
    }
}

fn lan_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 10
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 169 && b == 254)
}

fn lan_v6(ip: Ipv6Addr) -> bool {
    ip.segments()[0] & 0xFFC0 == 0xFE80
}

/// How a listening ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListenEnd {
    /// A pairing ran to its end (stored, or declined by a person).
    Done(Outcome),
    /// Nobody completed one before the deadline.
    Expired,
}

/// What `listen_on` is given besides the identity and the store.
pub struct ListenParams {
    /// How long to wait for a pairing to start and finish its exchange: fixed when listening
    /// begins, never extended.
    pub deadline: Duration,
    /// Called with a source address before any byte is read from it; `false` closes it.
    pub admit: Box<dyn Fn(IpAddr) -> bool + Send + Sync>,
}

impl ListenParams {
    /// The production parameters: five minutes, private and link-local sources only.
    pub fn production() -> ListenParams {
        ListenParams {
            deadline: LISTEN_DEADLINE,
            admit: Box::new(lan_only),
        }
    }
}

/// Accepts connections one at a time on `listener` until one pairing completes (stored, or
/// declined by a person) or the deadline passes; then the socket is closed (it is dropped). A
/// connection that fails before the code is shown (garbage, a scanner, a wrong version, a bad
/// offer) is reported to `ignored` and does not use up the pairing or move the deadline. A
/// failure after the code was shown ends the listening with that error: a person was involved.
///
/// Deviation: the original admitted loopback and 100.64/10; `params.admit` decides here.
pub fn listen_on(
    listener: TcpListener,
    params: &ListenParams,
    local: &Local<'_>,
    policy: &Policy<'_>,
    prompt: &mut dyn Prompt,
    ignored: &mut dyn FnMut(Option<IpAddr>, &PairError),
) -> Result<ListenEnd, PairError> {
    let deadline = Instant::now() + params.deadline;
    listener
        .set_nonblocking(true)
        .map_err(|e| PairError::Io(e.to_string()))?;
    loop {
        if Instant::now() >= deadline {
            return Ok(ListenEnd::Expired);
        }
        let (mut stream, from) = match listener.accept() {
            Ok(accepted) => accepted,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Err(e) => return Err(PairError::Io(e.to_string())),
        };
        if !(params.admit)(from.ip()) {
            continue;
        }
        if stream.set_nonblocking(false).is_err() {
            continue;
        }
        match run_session(&mut stream, Role::Listener, local, policy, prompt) {
            Ok(outcome) => return Ok(ListenEnd::Done(outcome)),
            Err(failure) if !failure.code_shown => ignored(Some(from.ip()), &failure.error),
            Err(failure) => return Err(failure.error),
        }
    }
}

/// Binds `addr` and runs [`listen_on`]. Returns when it is over; the socket is closed then.
pub fn listen(
    addr: SocketAddr,
    params: &ListenParams,
    local: &Local<'_>,
    policy: &Policy<'_>,
    prompt: &mut dyn Prompt,
    ignored: &mut dyn FnMut(Option<IpAddr>, &PairError),
) -> Result<ListenEnd, PairError> {
    let listener = TcpListener::bind(addr)
        .map_err(|e| PairError::Io(format!("cannot listen on {addr}: {e}")))?;
    listen_on(listener, params, local, policy, prompt, ignored)
}

/// Connects to `host:port` and pairs as the dialer. No answer within `connect_timeout` at any
/// address the name resolves to, a refused connection or a name that does not resolve, is
/// `unreachable`.
pub fn dial(
    host: &str,
    port: u16,
    connect_timeout: Duration,
    local: &Local<'_>,
    policy: &Policy<'_>,
    prompt: &mut dyn Prompt,
) -> Result<Outcome, PairError> {
    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| PairError::Unreachable(format!("{host} does not resolve: {e}")))?;
    let mut last = format!("{host} has no address");
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, connect_timeout) {
            Ok(mut stream) => {
                return run_session(&mut stream, Role::Dialer, local, policy, prompt)
                    .map_err(|f| f.error);
            }
            Err(e) => last = format!("{addr}: {e}"),
        }
    }
    Err(PairError::Unreachable(last))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::net::Shutdown;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    // ---- fixtures ----------------------------------------------------------------------

    struct Machine {
        _tmp: tempfile::TempDir,
        identity: Identity,
        name: String,
        host: String,
        store: Store,
    }

    fn machine(name: &str) -> Machine {
        let tmp = tempfile::tempdir().unwrap();
        let link = tmp.path().join("link");
        let identity = identity::load_or_create(&link, name).unwrap();
        Machine {
            store: Store::new(&link),
            identity,
            name: name.into(),
            host: format!("{name}.local"),
            _tmp: tmp,
        }
    }

    impl Machine {
        fn local(&self) -> Local<'_> {
            Local {
                identity: &self.identity,
                name: &self.name,
                host: &self.host,
            }
        }

        fn policy(&self, replace: bool) -> Policy<'_> {
            Policy {
                store: &self.store,
                replace,
                timeouts: Timeouts {
                    line: Duration::from_secs(5),
                    decision: Duration::from_secs(5),
                },
            }
        }
    }

    /// A person who answers as told and remembers what they were shown.
    #[derive(Default, Clone)]
    struct Person {
        confirm: bool,
        grants: Vec<Grant>,
        shown: Arc<Mutex<Vec<String>>>,
    }

    fn person(confirm: bool, grants: &[Grant]) -> Person {
        Person {
            confirm,
            grants: grants.to_vec(),
            shown: Arc::default(),
        }
    }

    impl Prompt for Person {
        fn confirm_code(&mut self, code: &str, peer: &PeerView<'_>) -> io::Result<bool> {
            self.shown
                .lock()
                .unwrap()
                .push(format!("{code} {} {} {}", peer.name, peer.host, peer.pin));
            Ok(self.confirm)
        }

        fn choose_grants(&mut self, _peer: &PeerView<'_>) -> io::Result<Vec<Grant>> {
            Ok(self.grants.clone())
        }
    }

    impl Person {
        fn code(&self) -> String {
            self.shown.lock().unwrap()[0]
                .split(' ')
                .next()
                .unwrap()
                .to_string()
        }
    }

    /// A connection that records every byte written to it.
    struct Tap {
        inner: TcpStream,
        sent: Arc<Mutex<Vec<u8>>>,
    }

    impl Read for Tap {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.inner.read(buf)
        }
    }

    impl Write for Tap {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.sent.lock().unwrap().extend_from_slice(buf);
            self.inner.write(buf)
        }

        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    impl Channel for Tap {
        fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
            Channel::set_read_timeout(&mut self.inner, timeout)
        }

        fn peer_ip(&self) -> Option<IpAddr> {
            self.inner.peer_ip()
        }
    }

    fn loopback() -> (TcpListener, SocketAddr) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        (listener, addr)
    }

    type Result2 = (
        Result<Outcome, SessionFailure>,
        Result<Outcome, SessionFailure>,
    );

    /// A full session on loopback between two machines, each with a person. Returns the
    /// dialer's and the listener's results.
    fn run_pair(
        dialer: &Machine,
        dialer_person: &mut Person,
        replace_dialer: bool,
        listener: &Machine,
        listener_person: &mut Person,
        replace_listener: bool,
    ) -> Result2 {
        let (socket, addr) = loopback();
        std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                let (mut stream, _) = socket.accept().unwrap();
                run_session(
                    &mut stream,
                    Role::Listener,
                    &listener.local(),
                    &listener.policy(replace_listener),
                    listener_person,
                )
            });
            let mut stream = TcpStream::connect(addr).unwrap();
            let d = run_session(
                &mut stream,
                Role::Dialer,
                &dialer.local(),
                &dialer.policy(replace_dialer),
                dialer_person,
            );
            (d, l.join().unwrap())
        })
    }

    fn stored(machine: &Machine) -> Vec<Entry> {
        machine.store.list()
    }

    // ---- the exchange ------------------------------------------------------------------

    #[test]
    fn two_machines_pair_with_the_same_code_and_each_stores_what_its_person_chose() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message, Grant::Screen]),
            person(true, &[Grant::Desktop]),
        );
        let (d, l) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        let (Outcome::Paired(on_a), Outcome::Paired(on_b)) = (d.unwrap(), l.unwrap()) else {
            panic!("not paired");
        };
        assert_eq!(pa.code(), pb.code(), "the persons see different codes");
        assert_eq!(pa.code().len(), 9);
        assert!(pa.code().bytes().all(|c| c.is_ascii_digit()));
        // A stored B, with the grants A's person chose, B's pin and the address it connected to.
        assert_eq!(on_a.name, "bob");
        assert_eq!(on_a.pin, identity::pin(&b.identity.certificate_der));
        assert_eq!(on_a.host, "bob.local");
        assert_eq!(on_a.last_address.as_deref(), Some("127.0.0.1"));
        assert_eq!(on_a.grants, vec![Grant::Message, Grant::Screen]);
        assert_eq!(on_b.name, "alice");
        assert_eq!(on_b.pin, identity::pin(&a.identity.certificate_der));
        assert_eq!(on_b.grants, vec![Grant::Desktop]);
        assert_eq!(a.store.read("bob"), Entry::Readable(on_a));
        assert_eq!(b.store.read("alice"), Entry::Readable(on_b));
        // Each side was shown the other's name, host and pin.
        assert!(pa.shown.lock().unwrap()[0].contains(&format!(
            "bob bob.local {}",
            identity::pin(&b.identity.certificate_der)
        )));
    }

    #[test]
    fn what_a_person_is_shown_for_each_grant_is_the_designs_sentence() {
        let menu = grant_menu();
        assert_eq!(menu.len(), 4);
        for ((grant, shown), expected) in menu.iter().zip(ALL) {
            assert_eq!(*grant, expected);
            assert_eq!(*shown, expected.sentence());
        }
    }

    #[test]
    fn no_private_key_crosses_the_network_in_any_encoding() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (socket, addr) = loopback();
        let (sent_a, sent_b) = (
            Arc::new(Mutex::new(Vec::new())),
            Arc::new(Mutex::new(Vec::new())),
        );
        let (mut pa, mut pb) = (person(true, &[Grant::Full]), person(true, &[Grant::Full]));
        let (d, l) = std::thread::scope(|scope| {
            let sent = sent_b.clone();
            let l = scope.spawn(|| {
                let (inner, _) = socket.accept().unwrap();
                let mut tap = Tap { inner, sent };
                run_session(
                    &mut tap,
                    Role::Listener,
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                )
            });
            let mut tap = Tap {
                inner: TcpStream::connect(addr).unwrap(),
                sent: sent_a.clone(),
            };
            let d = run_session(
                &mut tap,
                Role::Dialer,
                &a.local(),
                &a.policy(false),
                &mut pa,
            );
            (d, l.join().unwrap())
        });
        assert!(matches!(d.unwrap(), Outcome::Paired(_)));
        assert!(matches!(l.unwrap(), Outcome::Paired(_)));

        let wire: Vec<u8> = [
            sent_a.lock().unwrap().clone(),
            sent_b.lock().unwrap().clone(),
        ]
        .concat();
        assert!(wire.len() > 500, "nothing was recorded");
        for (who, identity) in [("alice", &a.identity), ("bob", &b.identity)] {
            let key = identity.private_key_pkcs8();
            // The secret scalar inside the PKCS#8 wrapper (`02 01 01 04 20 <32 bytes>`).
            let at = key
                .windows(5)
                .position(|w| w == [0x02, 0x01, 0x01, 0x04, 0x20])
                .unwrap();
            let secrets: [(&str, &[u8]); 2] =
                [("the key", key), ("its scalar", &key[at + 5..at + 37])];
            for (what, secret) in secrets {
                let mut encodings: Vec<(String, Vec<u8>)> = vec![
                    ("raw".into(), secret.to_vec()),
                    ("hex".into(), to_hex(secret).into_bytes()),
                    ("HEX".into(), to_hex(secret).to_uppercase().into_bytes()),
                ];
                // Base64 (both alphabets) as the bytes may sit at any of the three alignments of
                // a longer stream: the middle of each encoding, without its first and last group.
                for url in [false, true] {
                    for shift in 0..3 {
                        let framed = [&b"xx"[..shift], secret, b"yy"].concat();
                        let text = base64(&framed, url);
                        encodings.push((
                            format!("base64 url={url} shift={shift}"),
                            text.as_bytes()[4..text.len() - 4].to_vec(),
                        ));
                    }
                }
                for (how, needle) in encodings {
                    assert!(
                        !contains(&wire, &needle),
                        "{who}'s {what} is on the wire as {how}"
                    );
                }
            }
            // The public certificate does cross, as it must (the check is not blind).
            assert!(contains(
                &wire,
                to_hex(&identity.certificate_der).as_bytes()
            ));
        }
        // The grants a side gives are not sent.
        assert!(!contains(&wire, b"grants"));
    }

    fn contains(haystack: &[u8], needle: &[u8]) -> bool {
        !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
    }

    fn base64(bytes: &[u8], url: bool) -> String {
        let alphabet: &[u8; 64] = if url {
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        } else {
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
        };
        // Base64 without padding, in the standard or the URL-safe alphabet.
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.len();
            let v = (u32::from(chunk[0]) << 16)
                | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
                | u32::from(*chunk.get(2).unwrap_or(&0));
            for i in 0..=n {
                out.push(alphabet[((v >> (18 - 6 * i)) & 63) as usize] as char);
            }
        }
        out
    }

    // ---- declines, drops, timeouts ------------------------------------------------------

    #[test]
    fn a_decline_on_either_side_stores_nothing_on_either_side() {
        for (a_yes, b_yes) in [(false, true), (true, false), (false, false)] {
            let (a, b) = (machine("alice"), machine("bob"));
            let (mut pa, mut pb) = (person(a_yes, &[Grant::Full]), person(b_yes, &[Grant::Full]));
            let (d, l) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
            // An answer or a closed connection: never a stored peer.
            for (who, result, yes) in [("alice", d, a_yes), ("bob", l, b_yes)] {
                match result {
                    Ok(Outcome::Paired(_)) => panic!("{who} paired after a decline"),
                    Ok(Outcome::DeclinedByMe) => assert!(!yes, "{who}"),
                    Ok(Outcome::DeclinedByPeer) => assert!(yes, "{who}"),
                    Err(f) => assert!(yes, "{who}: {f:?}"),
                }
            }
            assert!(
                stored(&a).is_empty() && stored(&b).is_empty(),
                "{a_yes} {b_yes}"
            );
        }
    }

    #[test]
    fn a_side_that_accepted_and_received_a_decline_stores_nothing() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (mut pa, mut pb) = (person(true, &[Grant::Full]), person(false, &[]));
        let (d, l) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        assert_eq!(d.unwrap(), Outcome::DeclinedByPeer);
        assert_eq!(l.unwrap(), Outcome::DeclinedByMe);
        assert!(stored(&a).is_empty() && stored(&b).is_empty());
        // And the other way round.
        let (a, b) = (machine("alice"), machine("bob"));
        let (mut pa, mut pb) = (person(false, &[]), person(true, &[Grant::Full]));
        let (d, l) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        assert_eq!(d.unwrap(), Outcome::DeclinedByMe);
        assert_eq!(l.unwrap(), Outcome::DeclinedByPeer);
        assert!(stored(&a).is_empty() && stored(&b).is_empty());
    }

    /// A peer written by hand: it follows the protocol as far as `until` and then does `then`.
    fn scripted_peer(
        stream: &mut TcpStream,
        role: Role,
        offer: &Offer,
        then: impl FnOnce(&mut TcpStream),
    ) {
        let mut pending = Vec::new();
        let t = Duration::from_secs(5);
        let read = |s: &mut TcpStream, p: &mut Vec<u8>| {
            Wire::parse(&read_line(s, p, t, "x").unwrap()).unwrap()
        };
        match role {
            Role::Dialer => {
                stream.write_all(&Wire::commit(offer).to_line()).unwrap();
                read(stream, &mut pending);
                stream.write_all(&Wire::offer(offer).to_line()).unwrap();
                read(stream, &mut pending);
            }
            Role::Listener => {
                read(stream, &mut pending);
                stream.write_all(&Wire::commit(offer).to_line()).unwrap();
                read(stream, &mut pending);
                stream.write_all(&Wire::offer(offer).to_line()).unwrap();
            }
        }
        then(stream);
    }

    fn offer_of(m: &Machine) -> Offer {
        Offer {
            name: m.name.clone(),
            certificate_der: m.identity.certificate_der.clone(),
            host: m.host.clone(),
            nonce: [7; 32],
        }
    }

    /// The real side as the dialer against `peer` as the listener, in a thread.
    fn against_listener(
        real: &Machine,
        person: &mut Person,
        peer: impl FnOnce(&mut TcpStream) + Send,
    ) -> Result<Outcome, SessionFailure> {
        let (socket, addr) = loopback();
        std::thread::scope(|scope| {
            let h = scope.spawn(|| {
                let (mut stream, _) = socket.accept().unwrap();
                peer(&mut stream);
            });
            let mut stream = TcpStream::connect(addr).unwrap();
            let r = run_session(
                &mut stream,
                Role::Dialer,
                &real.local(),
                &real.policy(false),
                person,
            );
            h.join().unwrap();
            r
        })
    }

    #[test]
    fn a_connection_dropped_after_the_offers_stores_nothing() {
        let (a, m) = (machine("alice"), machine("mallory"));
        let mut pa = person(true, &[Grant::Full]);
        let offer = offer_of(&m);
        let r = against_listener(&a, &mut pa, |s| {
            scripted_peer(s, Role::Listener, &offer, |s| {
                let _ = s.shutdown(Shutdown::Both);
            });
        });
        let failure = r.unwrap_err();
        assert!(failure.code_shown, "the person had been asked");
        assert!(stored(&a).is_empty());
    }

    #[test]
    fn a_decision_that_never_comes_times_out_and_stores_nothing() {
        let (a, m) = (machine("alice"), machine("mallory"));
        let mut pa = person(true, &[Grant::Full]);
        let offer = offer_of(&m);
        let policy_timeouts = Timeouts {
            line: Duration::from_secs(5),
            decision: Duration::from_millis(200),
        };
        let (socket, addr) = loopback();
        let r = std::thread::scope(|scope| {
            let h = scope.spawn(|| {
                let (mut s, _) = socket.accept().unwrap();
                scripted_peer(&mut s, Role::Listener, &offer, |s| {
                    // Silence, longer than the decision wait.
                    std::thread::sleep(Duration::from_millis(800));
                    let _ = s.shutdown(Shutdown::Both);
                });
            });
            let mut stream = TcpStream::connect(addr).unwrap();
            let policy = Policy {
                store: &a.store,
                replace: false,
                timeouts: policy_timeouts,
            };
            let r = run_session(&mut stream, Role::Dialer, &a.local(), &policy, &mut pa);
            h.join().unwrap();
            r
        });
        let failure = r.unwrap_err();
        assert_eq!(failure.error, PairError::Timeout("its decision"));
        assert!(stored(&a).is_empty());
    }

    // ---- what is refused before a person sees a code -----------------------------------

    fn refused_offer(mutate: impl Fn(&mut Offer, &Machine, &Machine)) -> (PairError, bool, bool) {
        let (a, m) = (machine("alice"), machine("mallory"));
        let mut pa = person(true, &[Grant::Full]);
        let mut offer = offer_of(&m);
        mutate(&mut offer, &a, &m);
        let r = against_listener(&a, &mut pa, |s| {
            scripted_peer(s, Role::Listener, &offer, |_| {});
        });
        let failure = r.unwrap_err();
        let shown = !pa.shown.lock().unwrap().is_empty();
        (
            failure.error,
            failure.code_shown,
            shown && stored(&a).is_empty(),
        )
    }

    #[test]
    fn an_offer_that_cannot_be_shown_is_refused_before_any_code() {
        type Change = Box<dyn Fn(&mut Offer, &Machine, &Machine)>;
        let cases: Vec<(&str, Change)> = vec![
            ("name", Box::new(|o, _, _| o.name = "Not A Name".into())),
            ("device name", Box::new(|o, _, _| o.name = "con".into())),
            ("host", Box::new(|o, _, _| o.host = "a b/c".into())),
            (
                "garbage certificate",
                Box::new(|o, _, _| o.certificate_der = vec![1, 2, 3]),
            ),
            (
                "own certificate",
                Box::new(|o, a, _| o.certificate_der = a.identity.certificate_der.clone()),
            ),
            ("own name", Box::new(|o, a, _| o.name = a.name.clone())),
        ];
        for (what, mutate) in cases {
            let (error, code_shown, _) = refused_offer(mutate);
            assert!(
                matches!(error, PairError::InvalidOffer(_)),
                "{what}: {error:?}"
            );
            assert!(!code_shown, "{what}: the code was shown");
        }
    }

    #[test]
    fn an_offer_that_is_not_p256_is_refused() {
        // A certificate on another curve is built by changing the curve byte of a real one.
        let m = machine("mallory");
        let mut der = m.identity.certificate_der.clone();
        let at = der
            .windows(3)
            .position(|w| w == [0x03, 0x01, 0x07])
            .expect("the curve OID");
        der[at + 2] = 0x08;
        assert!(!identity::describe(&der).unwrap().p256);
        let (error, code_shown, _) = refused_offer(|o, _, _| o.certificate_der = der.clone());
        assert!(matches!(error, PairError::InvalidOffer(why) if why.contains("P-256")));
        assert!(!code_shown);
    }

    // ---- the wire ----------------------------------------------------------------------

    /// A listener that sends `bytes` to a real dialer after reading its commitment.
    fn dialer_meets(bytes: Vec<u8>) -> SessionFailure {
        let a = machine("alice");
        let mut pa = person(true, &[Grant::Full]);
        let r = against_listener(&a, &mut pa, move |s| {
            let mut pending = Vec::new();
            let _ = read_line(s, &mut pending, Duration::from_secs(5), "x");
            let _ = s.write_all(&bytes);
            std::thread::sleep(Duration::from_millis(100));
        });
        assert!(stored(&a).is_empty());
        r.unwrap_err()
    }

    #[test]
    fn oversized_malformed_unversioned_and_out_of_order_lines_abort() {
        let long = {
            let mut line = vec![b'a'; MAX_LINE + 10];
            line.push(b'\n');
            line
        };
        let failure = dialer_meets(long);
        assert!(matches!(failure.error, PairError::Protocol(why) if why.contains("too long")));

        // Longer than the cap with no newline at all: also refused, without waiting for one.
        let failure = dialer_meets(vec![b'b'; MAX_LINE + 2000]);
        assert!(
            matches!(&failure.error, PairError::Protocol(why) if why.contains("too long")),
            "{failure:?}"
        );

        for (what, line) in [
            ("not JSON", b"hello\n".to_vec()),
            ("no version", b"{\"t\":\"commit\",\"c\":\"00\"}\n".to_vec()),
            (
                "unknown field",
                b"{\"t\":\"decision\",\"v\":1,\"accept\":true,\"x\":1}\n".to_vec(),
            ),
            ("unknown type", b"{\"t\":\"hello\",\"v\":1}\n".to_vec()),
            (
                "a short commitment",
                b"{\"t\":\"commit\",\"v\":1,\"c\":\"abcd\"}\n".to_vec(),
            ),
            ("a decision first", Wire::decision(true).to_line()),
            (
                "an offer first",
                Wire::offer(&offer_of(&machine("m"))).to_line(),
            ),
        ] {
            let failure = dialer_meets(line);
            assert!(
                matches!(failure.error, PairError::Protocol(_)),
                "{what}: {failure:?}"
            );
            assert!(!failure.code_shown);
        }
    }

    #[test]
    fn another_protocol_number_is_incompatible() {
        let failure = dialer_meets(b"{\"t\":\"commit\",\"v\":2,\"c\":\"00\"}\n".to_vec());
        assert!(
            matches!(failure.error, PairError::Incompatible(_)),
            "{failure:?}"
        );
        assert_eq!(failure.error.code(), "incompatible");
    }

    #[test]
    fn a_wire_line_parses_back_and_the_encoding_cannot_blur_fields() {
        let m = machine("mallory");
        let offer = offer_of(&m);
        let line = Wire::offer(&offer).to_line();
        let parsed = Wire::parse(line.strip_suffix(b"\n").unwrap()).unwrap();
        assert_eq!(Offer::from_wire(&parsed).unwrap(), offer);
        // Moving a byte from one field to the next changes the encoding, hence the commitment.
        let mut a = offer.clone();
        a.name = "ab".into();
        a.host = "c.local".into();
        let mut b = offer.clone();
        b.name = "a".into();
        b.host = "bc.local".into();
        assert_ne!(a.encoding(), b.encoding());
        assert_ne!(a.commitment(), b.commitment());
        assert_eq!(to_hex(&[0xAB, 0x01]), "ab01");
        assert_eq!(from_hex("ab01"), Some(vec![0xAB, 0x01]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("é1"), None);
    }

    #[test]
    fn a_slow_trickle_cannot_stretch_a_read_past_its_deadline() {
        let (socket, addr) = loopback();
        let started = Instant::now();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let (mut s, _) = socket.accept().unwrap();
                // A byte every 50 ms for a second, never a newline.
                for _ in 0..20 {
                    if s.write_all(b"x").is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
            let mut stream = TcpStream::connect(addr).unwrap();
            let r = read_line(
                &mut stream,
                &mut Vec::new(),
                Duration::from_millis(300),
                "a line",
            );
            assert_eq!(r, Err(PairError::Timeout("a line")));
        });
        assert!(
            started.elapsed() < Duration::from_millis(900),
            "{:?}",
            started.elapsed()
        );
    }

    // ---- the man in the middle ---------------------------------------------------------

    /// Reads lines from `from` and writes them to `to`, each changed by `change(index, wire)`.
    fn forward(from: TcpStream, mut to: TcpStream, change: impl Fn(usize, Wire) -> Wire) {
        let mut from = from;
        let mut pending = Vec::new();
        let mut index = 0;
        while let Ok(line) = read_line(&mut from, &mut pending, Duration::from_secs(5), "relay") {
            let Ok(wire) = Wire::parse(&line) else { break };
            if to.write_all(&change(index, wire).to_line()).is_err() {
                break;
            }
            index += 1;
        }
        let _ = to.shutdown(Shutdown::Write);
    }

    /// Alice dials, Bob listens, Mallory sits between them and rewrites the lines that go in the
    /// direction named. Returns the codes the two persons were shown.
    fn through_a_relay(rewrite_toward_alice: bool) -> (String, String) {
        let (a, b, m) = (machine("alice"), machine("bob"), machine("mallory"));
        let mallory = offer_of(&m);
        let (bob_socket, bob_addr) = loopback();
        let (mallory_socket, mallory_addr) = loopback();
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        std::thread::scope(|scope| {
            // Bob.
            let hb = scope.spawn(|| {
                let (mut s, _) = bob_socket.accept().unwrap();
                let _ = run_session(
                    &mut s,
                    Role::Listener,
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                );
            });
            // Mallory: two copies of the connection, one lines-going-each-way thread each.
            let hm = scope.spawn(|| {
                let (from_alice, _) = mallory_socket.accept().unwrap();
                let to_bob = TcpStream::connect(bob_addr).unwrap();
                let (alice_r, alice_w) = (from_alice.try_clone().unwrap(), from_alice);
                let (bob_r, bob_w) = (to_bob.try_clone().unwrap(), to_bob);
                let mallory = &mallory;
                let swap = move |wire: Wire| match wire {
                    Wire::Commit { .. } => Wire::commit(mallory),
                    Wire::Offer { .. } => Wire::offer(mallory),
                    other => other,
                };
                std::thread::scope(|inner| {
                    // Alice to Bob.
                    inner.spawn(|| {
                        forward(alice_r, bob_w, |_, w| {
                            if rewrite_toward_alice { w } else { swap(w) }
                        });
                    });
                    // Bob to Alice.
                    inner.spawn(|| {
                        forward(bob_r, alice_w, |_, w| {
                            if rewrite_toward_alice { swap(w) } else { w }
                        });
                    });
                });
            });
            let mut stream = TcpStream::connect(mallory_addr).unwrap();
            let _ = run_session(
                &mut stream,
                Role::Dialer,
                &a.local(),
                &a.policy(false),
                &mut pa,
            );
            let _ = stream.shutdown(Shutdown::Both);
            hb.join().unwrap();
            hm.join().unwrap();
        });
        (pa.code(), pb.code())
    }

    #[test]
    fn a_relay_that_swaps_the_listeners_offer_cannot_make_the_codes_agree() {
        // Control: with nothing swapped the codes agree (shown by the first test); here Mallory
        // puts her own offer in place of Bob's toward Alice, and the codes differ only in the
        // listener's offer, so a code that ignored it would agree.
        let (alice, bob) = through_a_relay(true);
        assert_ne!(alice, bob);
    }

    #[test]
    fn a_relay_that_swaps_the_dialers_offer_cannot_make_the_codes_agree() {
        let (alice, bob) = through_a_relay(false);
        assert_ne!(alice, bob);
    }

    #[test]
    fn a_listener_that_picks_its_offer_after_seeing_the_dialers_is_caught() {
        let (a, m, other) = (machine("alice"), machine("mallory"), machine("mallory2"));
        let committed = offer_of(&m);
        // The offer Mallory would like to have sent: chosen after she saw Alice's.
        let chosen = Offer {
            nonce: [9; 32],
            ..offer_of(&other)
        };
        let mut pa = person(true, &[Grant::Full]);
        let r = against_listener(&a, &mut pa, |s| {
            let mut pending = Vec::new();
            let t = Duration::from_secs(5);
            read_line(s, &mut pending, t, "x").unwrap();
            s.write_all(&Wire::commit(&committed).to_line()).unwrap();
            read_line(s, &mut pending, t, "x").unwrap();
            s.write_all(&Wire::offer(&chosen).to_line()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        });
        assert_eq!(r.unwrap_err().error, PairError::CommitmentMismatch);
        assert!(stored(&a).is_empty());
        assert!(
            pa.shown.lock().unwrap().is_empty(),
            "the person was shown a code"
        );
    }

    #[test]
    fn a_dialer_that_picks_its_offer_after_seeing_the_listeners_is_caught() {
        let (b, m, other) = (machine("bob"), machine("mallory"), machine("mallory2"));
        let committed = offer_of(&m);
        let chosen = Offer {
            nonce: [9; 32],
            ..offer_of(&other)
        };
        let mut pb = person(true, &[Grant::Full]);
        let (socket, addr) = loopback();
        let r = std::thread::scope(|scope| {
            let hb = scope.spawn(|| {
                let (mut s, _) = socket.accept().unwrap();
                run_session(
                    &mut s,
                    Role::Listener,
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                )
            });
            let mut s = TcpStream::connect(addr).unwrap();
            let mut pending = Vec::new();
            let t = Duration::from_secs(5);
            s.write_all(&Wire::commit(&committed).to_line()).unwrap();
            read_line(&mut s, &mut pending, t, "x").unwrap();
            s.write_all(&Wire::offer(&chosen).to_line()).unwrap();
            let r = hb.join().unwrap();
            let _ = s.shutdown(Shutdown::Both);
            r
        });
        assert_eq!(r.unwrap_err().error, PairError::CommitmentMismatch);
        assert!(stored(&b).is_empty());
        assert!(pb.shown.lock().unwrap().is_empty());
    }

    // ---- what is stored, and replacing --------------------------------------------------

    fn stored_peer(m: &Machine, name: &str, pin_of: &Machine, grants: &[Grant]) {
        m.store
            .put(&Peer {
                name: name.into(),
                pin: identity::pin(&pin_of.identity.certificate_der),
                host: "old.local".into(),
                last_address: None,
                grants: grants.to_vec(),
                suspended: true,
            })
            .unwrap();
    }

    #[test]
    fn a_peer_of_the_same_name_with_another_certificate_needs_replace_and_loses_its_grants() {
        let (a, b, stranger) = (machine("alice"), machine("bob"), machine("bob-old"));
        stored_peer(&a, "bob", &stranger, &[Grant::Full]);
        let before = std::fs::read(a.store.dir().join("bob.toml")).unwrap();
        // Without replace: refused before any code, the file untouched.
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        let (d, _) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        let failure = d.unwrap_err();
        assert!(
            matches!(failure.error, PairError::Conflict(_)),
            "{failure:?}"
        );
        assert!(!failure.code_shown);
        assert!(pa.shown.lock().unwrap().is_empty());
        assert_eq!(
            std::fs::read(a.store.dir().join("bob.toml")).unwrap(),
            before
        );
        // With replace: stored, and only the newly chosen grants (not `full`, not `suspended`).
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        let (d, l) = run_pair(&a, &mut pa, true, &b, &mut pb, false);
        assert!(matches!(d.unwrap(), Outcome::Paired(_)));
        assert!(matches!(l.unwrap(), Outcome::Paired(_)));
        let Entry::Readable(p) = a.store.read("bob") else {
            panic!()
        };
        assert_eq!(p.pin, identity::pin(&b.identity.certificate_der));
        assert_eq!(p.grants, vec![Grant::Message]);
        assert!(!p.suspended);
    }

    #[test]
    fn the_same_name_and_certificate_again_replaces_the_grants_without_replace() {
        let (a, b) = (machine("alice"), machine("bob"));
        stored_peer(&a, "bob", &b, &[Grant::Full]);
        let (mut pa, mut pb) = (
            person(true, &[Grant::Screen]),
            person(true, &[Grant::Message]),
        );
        let (d, l) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        assert!(matches!(d.unwrap(), Outcome::Paired(_)));
        assert!(matches!(l.unwrap(), Outcome::Paired(_)));
        assert_eq!(a.store.grants_of("bob"), vec![Grant::Screen]);
    }

    #[test]
    fn an_unreadable_file_of_that_name_needs_replace_too() {
        let (a, b) = (machine("alice"), machine("bob"));
        std::fs::create_dir_all(a.store.dir()).unwrap();
        std::fs::write(a.store.dir().join("bob.toml"), "garbage = [").unwrap();
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        let (d, _) = run_pair(&a, &mut pa, false, &b, &mut pb, false);
        assert!(matches!(d.unwrap_err().error, PairError::Conflict(_)));
        assert_eq!(
            std::fs::read_to_string(a.store.dir().join("bob.toml")).unwrap(),
            "garbage = ["
        );
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        let (d, _) = run_pair(&a, &mut pa, true, &b, &mut pb, false);
        assert!(matches!(d.unwrap(), Outcome::Paired(_)));
        assert_eq!(a.store.grants_of("bob"), vec![Grant::Message]);
    }

    // ---- listening and dialing ----------------------------------------------------------

    fn open() -> ListenParams {
        ListenParams {
            deadline: Duration::from_secs(10),
            admit: Box::new(|_| true),
        }
    }

    #[test]
    fn the_production_filter_admits_private_and_link_local_only() {
        let yes = [
            "10.0.0.1",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "192.168.255.255",
            "169.254.0.1",
            "169.254.255.255",
            "fe80::1",
            "febf::1",
            "::ffff:192.168.1.1",
            "::ffff:10.1.2.3",
        ];
        let no = [
            "127.0.0.1",
            "127.255.255.255",
            "100.64.0.1",
            "100.127.255.255",
            "172.15.255.255",
            "172.32.0.1",
            "192.167.1.1",
            "192.169.1.1",
            "11.0.0.1",
            "9.255.255.255",
            "8.8.8.8",
            "1.1.1.1",
            "169.253.1.1",
            "169.255.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "::1",
            "::",
            "fec0::1",
            "fc00::1",
            "fd00::1",
            "2001:db8::1",
            "ff02::1",
            "::ffff:8.8.8.8",
            "::ffff:127.0.0.1",
            "::ffff:100.64.0.1",
        ];
        for ip in yes {
            assert!(lan_only(ip.parse().unwrap()), "{ip}");
        }
        for ip in no {
            assert!(!lan_only(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn listen_serves_one_pairing_then_closes_and_a_second_dial_is_unreachable() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (socket, addr) = loopback();
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Screen]),
        );
        let end = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                listen_on(
                    socket,
                    &open(),
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                    &mut |_, _| {},
                )
            });
            let r = dial(
                "127.0.0.1",
                addr.port(),
                Duration::from_secs(2),
                &a.local(),
                &a.policy(false),
                &mut pa,
            );
            assert!(matches!(r.unwrap(), Outcome::Paired(_)));
            l.join().unwrap()
        });
        assert!(matches!(end.unwrap(), ListenEnd::Done(Outcome::Paired(_))));
        // The listening socket is closed: the second dial is `unreachable`.
        let mut again = person(true, &[Grant::Message]);
        let err = dial(
            "127.0.0.1",
            addr.port(),
            Duration::from_secs(1),
            &a.local(),
            &a.policy(false),
            &mut again,
        )
        .unwrap_err();
        assert!(matches!(err, PairError::Unreachable(_)), "{err:?}");
        assert_eq!(err.code(), "unreachable");
    }

    #[test]
    fn a_dial_to_nowhere_is_unreachable() {
        let a = machine("alice");
        // A port held by a socket that is bound and never listens: no other program can take it
        // while the test runs, and a dial to it is refused (BUG-222).
        let held =
            socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::STREAM, None).unwrap();
        held.bind(&SocketAddr::from(([127, 0, 0, 1], 0)).into())
            .unwrap();
        let port = held
            .local_addr()
            .unwrap()
            .as_socket()
            .expect("an IPv4 address")
            .port();
        let mut p = person(true, &[]);
        let err = dial(
            "127.0.0.1",
            port,
            Duration::from_millis(500),
            &a.local(),
            &a.policy(false),
            &mut p,
        )
        .unwrap_err();
        assert_eq!(err.code(), "unreachable");
        let err = dial(
            "name.that.does.not.exist.invalid",
            47332,
            Duration::from_millis(500),
            &a.local(),
            &a.policy(false),
            &mut p,
        )
        .unwrap_err();
        assert_eq!(err.code(), "unreachable");
    }

    #[test]
    fn a_connection_that_fails_before_the_code_does_not_use_up_the_pairing() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (socket, addr) = loopback();
        let (mut pa, mut pb) = (
            person(true, &[Grant::Message]),
            person(true, &[Grant::Message]),
        );
        let mut ignored = Vec::new();
        let end = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                listen_on(
                    socket,
                    &open(),
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                    &mut |ip, e| {
                        ignored.push((ip, e.clone()));
                    },
                )
            });
            // A scanner that sends garbage, one with the wrong version, one that says nothing
            // and leaves.
            let mut garbage = TcpStream::connect(addr).unwrap();
            garbage.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
            let mut old = TcpStream::connect(addr).unwrap();
            old.write_all(b"{\"t\":\"commit\",\"v\":9,\"c\":\"00\"}\n")
                .unwrap();
            let silent = TcpStream::connect(addr).unwrap();
            drop(silent);
            // Then a real pairing.
            let r = dial(
                "127.0.0.1",
                addr.port(),
                Duration::from_secs(2),
                &a.local(),
                &a.policy(false),
                &mut pa,
            );
            assert!(matches!(r.unwrap(), Outcome::Paired(_)));
            l.join().unwrap()
        });
        assert!(matches!(end.unwrap(), ListenEnd::Done(Outcome::Paired(_))));
        assert!(ignored.len() >= 3, "{ignored:?}");
        assert!(
            ignored
                .iter()
                .any(|(_, e)| matches!(e, PairError::Incompatible(_)))
        );
    }

    #[test]
    fn listen_ends_at_its_deadline_and_a_failing_connection_does_not_move_it() {
        let b = machine("bob");
        let (socket, addr) = loopback();
        let params = ListenParams {
            deadline: Duration::from_millis(600),
            admit: Box::new(|_| true),
        };
        let mut pb = person(true, &[]);
        let started = Instant::now();
        let end = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                let mut policy = b.policy(false);
                policy.timeouts.line = Duration::from_millis(200);
                listen_on(
                    socket,
                    &params,
                    &b.local(),
                    &policy,
                    &mut pb,
                    &mut |_, _| {},
                )
            });
            // A connection that starts at 400 ms and stays silent (its read times out at 200 ms).
            std::thread::sleep(Duration::from_millis(400));
            let _quiet = TcpStream::connect(addr).unwrap();
            l.join().unwrap()
        });
        let took = started.elapsed();
        assert_eq!(end.unwrap(), ListenEnd::Expired);
        assert!(took >= Duration::from_millis(600), "{took:?}");
        assert!(
            took < Duration::from_millis(1000),
            "the deadline moved: {took:?}"
        );
    }

    #[test]
    fn an_address_the_filter_refuses_is_closed_before_a_byte_is_read() {
        let b = machine("bob");
        let (socket, addr) = loopback();
        let params = ListenParams {
            deadline: Duration::from_millis(500),
            // Loopback is not admitted, as in production.
            admit: Box::new(lan_only),
        };
        let mut pb = person(true, &[]);
        let mut ignored = 0;
        let end = std::thread::scope(|scope| {
            let l = scope.spawn(|| {
                listen_on(
                    socket,
                    &params,
                    &b.local(),
                    &b.policy(false),
                    &mut pb,
                    &mut |_, _| {
                        ignored += 1;
                    },
                )
            });
            let mut c = TcpStream::connect(addr).unwrap();
            c.write_all(b"{\"t\":\"commit\",\"v\":1,\"c\":\"00\"}\n")
                .unwrap();
            // The listener closes it: a read ends (0 bytes or a reset), it is not answered.
            let mut buf = [0u8; 16];
            c.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let n = c.read(&mut buf).unwrap_or(0);
            assert_eq!(n, 0, "the listener answered a refused address");
            l.join().unwrap()
        });
        assert_eq!(end.unwrap(), ListenEnd::Expired);
        assert_eq!(ignored, 0, "the refused connection was read");
    }

    #[test]
    fn the_ports_are_the_designs() {
        assert_eq!((PAIRING_PORT, LINK_PORT), (47332, 47331));
        assert_eq!(LABEL, "motus-pair/1");
        let _ = Path::new("");
    }

    #[test]
    fn the_code_is_nine_digits_and_depends_on_every_part_of_both_offers() {
        let (a, b) = (machine("alice"), machine("bob"));
        let (oa, ob) = (offer_of(&a), offer_of(&b));
        let base = code(&oa, &ob);
        assert_eq!(base.len(), 9);
        assert_eq!(code(&oa, &ob), base);
        assert_ne!(code(&ob, &oa), base, "dialer first");
        for change in [
            |o: &mut Offer| o.name.push('x'),
            |o: &mut Offer| o.host.push('x'),
            |o: &mut Offer| o.nonce[0] ^= 1,
            |o: &mut Offer| o.certificate_der[10] ^= 1,
        ] {
            let mut changed = oa.clone();
            change(&mut changed);
            assert_ne!(
                code(&changed, &ob),
                base,
                "the dialer's offer is ignored in part"
            );
            let mut changed = ob.clone();
            change(&mut changed);
            assert_ne!(
                code(&oa, &changed),
                base,
                "the listener's offer is ignored in part"
            );
        }
    }
}
