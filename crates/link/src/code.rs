//! The two vocabularies of the link, kept as two types so they cannot be mixed (design, "Codes"):
//! [`Code`], the REFUSALS (nothing ran), carried as a gRPC status plus a `motus-code` trailer, and
//! [`Outcome`], what a call that ran or was attempted reports.

use std::fmt;
use std::str::FromStr;

use tonic::Status;
use tonic::metadata::MetadataValue;

use crate::grants::{self, Grant};
use crate::peers::{self, Refusal};

/// The name of the metadata entry that carries a refusal code.
pub const TRAILER: &str = "motus-code";

/// The most characters of a code's raw text kept in `Code::Unknown`.
pub const RAW_LIMIT: usize = 64;

/// A refusal: nothing ran. The text form is the design's table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Code {
    /// The peer does not hold this machine's certificate, or the reverse. Client side: there is
    /// no status.
    Untrusted,
    /// No answer at the peer's address. Client side: there is no status.
    Unreachable,
    /// A different protocol number.
    Incompatible,
    /// The peer lacks this grant.
    GrantMissing(Grant),
    /// The person stopped this peer from the tray.
    PeerSuspended,
    /// The tool is not on the list for peers.
    ToolNotAllowed,
    /// Desktop and capture calls from a peer need the tray up.
    NoTray,
    /// The target has no task runner configured.
    NoRunner,
    /// Rate limit, capture interval, or the task queue is full.
    Busy,
    /// A pointer call named a view this machine did not issue to this caller.
    StaleView,
    /// `build --on` in a repository with uncommitted changes. Client side: there is no status.
    DirtyTree,
    /// Unknown argument, bad key, or a file refused.
    Invalid,
    /// A code this version does not know, as it was received. Shown as `failed` with the raw
    /// text ("Versions": a code the caller does not know is shown as `failed` with the raw code).
    Unknown(String),
}

impl Code {
    /// The text of the table (`grant_missing:<grant>` with the grant). For `Unknown`, the raw
    /// text it was parsed from.
    pub fn as_text(&self) -> String {
        match self {
            Code::Untrusted => peers::UNTRUSTED.to_string(),
            Code::Unreachable => "unreachable".into(),
            Code::Incompatible => "incompatible".into(),
            Code::GrantMissing(g) => grants::missing(*g),
            Code::PeerSuspended => grants::PEER_SUSPENDED.to_string(),
            Code::ToolNotAllowed => "tool_not_allowed".into(),
            Code::NoTray => "no_tray".into(),
            Code::NoRunner => "no_runner".into(),
            Code::Busy => "busy".into(),
            Code::StaleView => "stale_view".into(),
            Code::DirtyTree => "dirty_tree".into(),
            Code::Invalid => "invalid".into(),
            Code::Unknown(raw) => raw.clone(),
        }
    }

    /// Reads a code. Anything that is not a row of the table (including `grant_missing:` with a
    /// grant this version does not have) is `Unknown(raw)`.
    pub fn parse(text: &str) -> Code {
        if let Some(grant) = text.strip_prefix("grant_missing:")
            && let Ok(g) = grant.parse::<Grant>()
        {
            return Code::GrantMissing(g);
        }
        match text {
            "untrusted" => Code::Untrusted,
            "unreachable" => Code::Unreachable,
            "incompatible" => Code::Incompatible,
            "peer_suspended" => Code::PeerSuspended,
            "tool_not_allowed" => Code::ToolNotAllowed,
            "no_tray" => Code::NoTray,
            "no_runner" => Code::NoRunner,
            "busy" => Code::Busy,
            "stale_view" => Code::StaleView,
            "dirty_tree" => Code::DirtyTree,
            "invalid" => Code::Invalid,
            other => Code::unknown(other),
        }
    }

    /// An unknown code with its raw text made safe to show: at most [`RAW_LIMIT`] characters, each
    /// one of `[a-z0-9_:-]`, any other replaced by `_`. The raw text comes from a peer, so a
    /// control character or a long text must not reach a terminal through it.
    pub fn unknown(raw: &str) -> Code {
        Code::Unknown(
            raw.chars()
                .take(RAW_LIMIT)
                .map(|c| {
                    if c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ':' | '-')
                    {
                        c
                    } else {
                        '_'
                    }
                })
                .collect(),
        )
    }

    /// The gRPC status of the table. `None` for the codes of the client side (`untrusted`,
    /// `unreachable`, `dirty_tree`), which are never sent, and for `Unknown`.
    pub fn grpc(&self) -> Option<tonic::Code> {
        match self {
            Code::Incompatible | Code::NoTray | Code::NoRunner | Code::StaleView => {
                Some(tonic::Code::FailedPrecondition)
            }
            Code::GrantMissing(_) | Code::PeerSuspended | Code::ToolNotAllowed => {
                Some(tonic::Code::PermissionDenied)
            }
            Code::Busy => Some(tonic::Code::ResourceExhausted),
            Code::Invalid => Some(tonic::Code::InvalidArgument),
            Code::Untrusted | Code::Unreachable | Code::DirtyTree | Code::Unknown(_) => None,
        }
    }

    /// Whether this code is made on the client and has no status.
    pub fn is_client_side(&self) -> bool {
        matches!(self, Code::Untrusted | Code::Unreachable | Code::DirtyTree)
    }

    /// The status to send: the table's gRPC status, `message`, and the code in the `motus-code`
    /// trailer.
    ///
    /// A client-side code (or an unknown one) has no status of the table; asking for one is a
    /// programming error, which is answered without a panic: the status is `INTERNAL`, its
    /// trailer says `failed` (never the code that has no row), and its message names the
    /// mistake, so the caller sees a refusal that says what went wrong in the server.
    pub fn into_status(&self, message: &str) -> Status {
        let Some(grpc) = self.grpc() else {
            let mut status = Status::new(
                tonic::Code::Internal,
                format!(
                    "the server tried to send '{}', which has no gRPC status",
                    self.as_text()
                ),
            );
            status
                .metadata_mut()
                .insert(TRAILER, MetadataValue::from_static("failed"));
            return status;
        };
        let mut status = Status::new(grpc, message);
        if let Ok(value) = MetadataValue::try_from(self.as_text()) {
            status.metadata_mut().insert(TRAILER, value);
        }
        status
    }

    /// The code a status carries in its `motus-code` trailer. The trailer is a peer's word, so it
    /// is not taken as it comes:
    /// - a code made on the client (`untrusted`, `unreachable`, `dirty_tree`) is never sent, so
    ///   arriving in a trailer it is `Unknown`, not that code;
    /// - a known code whose table status is not the status that came with it is `Unknown`;
    /// - a status with no trailer, or one that is not printable text, is `Unknown` with what
    ///   could be read (the gRPC code's name when there is nothing);
    /// - the raw text kept in `Unknown` is bounded and reduced to `[a-z0-9_:-]` ([`Code::unknown`]).
    ///
    /// An `Unknown` is shown as `failed`.
    pub fn from_status(status: &Status) -> Code {
        match status.metadata().get(TRAILER).map(|v| v.to_str()) {
            Some(Ok(text)) => {
                let code = Code::parse(text);
                let wrong_status = code.grpc().is_some_and(|g| g != status.code());
                if code.is_client_side() || wrong_status {
                    Code::unknown(text)
                } else {
                    code
                }
            }
            Some(Err(_)) => Code::unknown("unreadable"),
            None => Code::unknown(&format!("grpc:{:?}", status.code()).to_ascii_lowercase()),
        }
    }

    /// What a person is shown: the code, or `failed (<raw>)` for one this version does not know.
    pub fn shown(&self) -> String {
        match self {
            Code::Unknown(raw) => format!("failed ({raw})"),
            other => other.as_text(),
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.shown())
    }
}

impl From<&Refusal> for Code {
    fn from(refusal: &Refusal) -> Code {
        match refusal {
            Refusal::Untrusted => Code::Untrusted,
            Refusal::GrantMissing(g) => Code::GrantMissing(*g),
        }
    }
}

impl From<Refusal> for Code {
    fn from(refusal: Refusal) -> Code {
        Code::from(&refusal)
    }
}

/// A refusal with something to say. `code` is what callers branch on; `detail` is for the
/// person and never holds a key, a certificate or message text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkError {
    pub code: Code,
    pub detail: String,
}

impl LinkError {
    pub fn new(code: Code, detail: impl Into<String>) -> LinkError {
        LinkError {
            code,
            detail: detail.into(),
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() {
            write!(f, "{}", self.code)
        } else {
            write!(f, "{}: {}", self.code, self.detail)
        }
    }
}

impl std::error::Error for LinkError {}

impl From<Status> for LinkError {
    fn from(status: Status) -> LinkError {
        LinkError {
            code: Code::from_status(&status),
            detail: status.message().to_string(),
        }
    }
}

/// What a call that ran (or was attempted) reports in its report's `code` (design, "Codes").
/// Never a refusal: those are [`Code`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    HumanPaused,
    StoppedByPerson,
    EmergencyStop,
    SessionLocked,
    Timeout,
    Cancelled,
    Failed,
}

/// Every outcome, in the design's order.
pub const OUTCOMES: [Outcome; 8] = [
    Outcome::Ok,
    Outcome::HumanPaused,
    Outcome::StoppedByPerson,
    Outcome::EmergencyStop,
    Outcome::SessionLocked,
    Outcome::Timeout,
    Outcome::Cancelled,
    Outcome::Failed,
];

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::HumanPaused => "human_paused",
            Outcome::StoppedByPerson => "stopped_by_person",
            Outcome::EmergencyStop => "emergency_stop",
            Outcome::SessionLocked => "session_locked",
            Outcome::Timeout => "timeout",
            Outcome::Cancelled => "cancelled",
            Outcome::Failed => "failed",
        }
    }
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text of something that is not an outcome (a refusal is not one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotAnOutcome(pub String);

impl fmt::Display for NotAnOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'{}' is not an outcome", self.0)
    }
}

impl std::error::Error for NotAnOutcome {}

impl FromStr for Outcome {
    type Err = NotAnOutcome;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        OUTCOMES
            .into_iter()
            .find(|o| o.as_str() == s)
            .ok_or_else(|| NotAnOutcome(s.to_string()))
    }
}

/// All the refusals that have a row in the table, with `grant_missing` once per grant, in the
/// order of the table. For tests, and for a check that no row is missing.
pub fn table() -> Vec<Code> {
    let mut codes = vec![Code::Untrusted, Code::Unreachable, Code::Incompatible];
    codes.extend(grants::ALL.into_iter().map(Code::GrantMissing));
    codes.extend([
        Code::PeerSuspended,
        Code::ToolNotAllowed,
        Code::NoTray,
        Code::NoRunner,
        Code::Busy,
        Code::StaleView,
        Code::DirtyTree,
        Code::Invalid,
    ]);
    codes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_of_the_table_round_trips_through_its_text() {
        for code in table() {
            assert_eq!(Code::parse(&code.as_text()), code, "{code:?}");
            assert!(!matches!(code, Code::Unknown(_)));
        }
        for g in grants::ALL {
            assert_eq!(
                Code::GrantMissing(g).as_text(),
                format!("grant_missing:{}", g.as_str())
            );
        }
    }

    #[test]
    fn the_grpc_status_of_each_code_is_the_tables() {
        use tonic::Code as G;
        let expected: Vec<(Code, Option<G>)> = vec![
            (Code::Untrusted, None),
            (Code::Unreachable, None),
            (Code::Incompatible, Some(G::FailedPrecondition)),
            (
                Code::GrantMissing(Grant::Message),
                Some(G::PermissionDenied),
            ),
            (Code::GrantMissing(Grant::Screen), Some(G::PermissionDenied)),
            (
                Code::GrantMissing(Grant::Desktop),
                Some(G::PermissionDenied),
            ),
            (Code::GrantMissing(Grant::Full), Some(G::PermissionDenied)),
            (Code::PeerSuspended, Some(G::PermissionDenied)),
            (Code::ToolNotAllowed, Some(G::PermissionDenied)),
            (Code::NoTray, Some(G::FailedPrecondition)),
            (Code::NoRunner, Some(G::FailedPrecondition)),
            (Code::Busy, Some(G::ResourceExhausted)),
            (Code::StaleView, Some(G::FailedPrecondition)),
            (Code::DirtyTree, None),
            (Code::Invalid, Some(G::InvalidArgument)),
        ];
        assert_eq!(
            expected.len(),
            table().len(),
            "a code of the table has no row here"
        );
        for (code, grpc) in expected {
            assert_eq!(code.grpc(), grpc, "{code:?}");
            assert_eq!(code.is_client_side(), grpc.is_none(), "{code:?}");
        }
    }

    #[test]
    fn a_status_carries_its_code_in_the_trailer_and_it_reads_back() {
        for code in table().into_iter().filter(|c| !c.is_client_side()) {
            let status = code.into_status("why");
            assert_eq!(status.code(), code.grpc().unwrap());
            assert_eq!(
                status.metadata().get(TRAILER).unwrap().to_str().unwrap(),
                code.as_text()
            );
            assert_eq!(status.message(), "why");
            assert_eq!(Code::from_status(&status), code);
        }
    }

    #[test]
    fn an_unknown_or_missing_code_is_failed_with_the_raw_text() {
        let unknown = Code::parse("something_new");
        assert_eq!(unknown, Code::Unknown("something_new".into()));
        assert_eq!(unknown.as_text(), "something_new");
        assert_eq!(unknown.shown(), "failed (something_new)");
        assert_eq!(unknown.to_string(), "failed (something_new)");
        // A grant this version does not have is unknown too, not a half-read grant.
        assert_eq!(
            Code::parse("grant_missing:admin"),
            Code::Unknown("grant_missing:admin".into())
        );
        assert_eq!(Code::parse(""), Code::Unknown(String::new()));
        // Not a row of the table; its raw text is reduced to the safe alphabet.
        assert_eq!(Code::parse("UNTRUSTED"), Code::Unknown("_________".into()));

        // A status with no trailer, or with one this version does not know.
        let bare = Status::new(tonic::Code::PermissionDenied, "x");
        assert!(
            matches!(Code::from_status(&bare), Code::Unknown(raw) if raw.contains("permissiondenied"))
        );
        let mut new = Status::new(tonic::Code::Aborted, "x");
        new.metadata_mut()
            .insert(TRAILER, MetadataValue::from_static("brand_new"));
        assert_eq!(Code::from_status(&new), Code::Unknown("brand_new".into()));
    }

    fn status_with(grpc: tonic::Code, trailer: &str) -> Status {
        let mut status = Status::new(grpc, "m");
        status
            .metadata_mut()
            .insert(TRAILER, MetadataValue::try_from(trailer).unwrap());
        status
    }

    #[test]
    fn a_client_side_code_in_a_trailer_is_not_accepted_as_that_code() {
        for text in ["untrusted", "unreachable", "dirty_tree"] {
            for grpc in [tonic::Code::PermissionDenied, tonic::Code::Internal] {
                let code = Code::from_status(&status_with(grpc, text));
                assert_eq!(code, Code::Unknown(text.into()), "{text} with {grpc:?}");
                assert_eq!(code.shown(), format!("failed ({text})"));
            }
        }
    }

    #[test]
    fn a_known_code_with_another_status_than_the_tables_is_unknown() {
        // busy is RESOURCE_EXHAUSTED in the table; a peer sending it as OK-looking or other status.
        let wrong = Code::from_status(&status_with(tonic::Code::PermissionDenied, "busy"));
        assert_eq!(wrong, Code::Unknown("busy".into()));
        let wrong = Code::from_status(&status_with(tonic::Code::Internal, "grant_missing:full"));
        assert_eq!(wrong, Code::Unknown("grant_missing:full".into()));
        // With the table's status it is read.
        assert_eq!(
            Code::from_status(&status_with(tonic::Code::ResourceExhausted, "busy")),
            Code::Busy
        );
    }

    #[test]
    fn the_raw_text_of_an_unknown_code_is_bounded_and_printable() {
        let long = "a".repeat(500);
        let Code::Unknown(raw) = Code::from_status(&status_with(tonic::Code::Aborted, &long))
        else {
            panic!("a long text is not a code");
        };
        assert_eq!(raw.len(), RAW_LIMIT);
        let Code::Unknown(raw) = Code::parse("a\u{1b}[31mb\ncé 日本\u{7f}") else {
            panic!()
        };
        assert!(
            raw.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_:-".contains(c)),
            "{raw:?}"
        );
        assert!(!raw.contains('\u{1b}') && !raw.contains('\n'));
        // A binary or non-ASCII trailer value, as it arrives off the wire, does not panic and is
        // still a bounded, safe text.
        use tonic::codegen::http::{HeaderMap, HeaderValue};
        let mut headers = HeaderMap::new();
        headers.insert("grpc-status", HeaderValue::from_static("10"));
        headers.insert(
            TRAILER,
            HeaderValue::from_bytes(&[0xff, 0xfe, b'x']).unwrap(),
        );
        let status = Status::from_header_map(&headers).expect("a status");
        let Code::Unknown(raw) = Code::from_status(&status) else {
            panic!("a binary trailer is not a code");
        };
        assert!(raw.chars().all(|c| c.is_ascii_graphic()), "{raw:?}");
    }

    #[test]
    fn a_client_side_code_has_no_status_and_asking_for_one_is_internal_not_a_panic() {
        for code in [
            Code::Untrusted,
            Code::Unreachable,
            Code::DirtyTree,
            Code::Unknown("x".into()),
        ] {
            let status = code.into_status("m");
            assert_eq!(status.code(), tonic::Code::Internal, "{code:?}");
            let carried = Code::from_status(&status);
            assert_eq!(carried, Code::Unknown("failed".into()), "{code:?}");
            assert!(status.message().contains("no gRPC status"));
        }
    }

    #[test]
    fn the_outcomes_are_their_own_vocabulary() {
        for o in OUTCOMES {
            assert_eq!(o.as_str().parse::<Outcome>().unwrap(), o);
            assert_eq!(o.to_string(), o.as_str());
        }
        assert_eq!(
            OUTCOMES.map(Outcome::as_str),
            [
                "ok",
                "human_paused",
                "stopped_by_person",
                "emergency_stop",
                "session_locked",
                "timeout",
                "cancelled",
                "failed"
            ]
        );
        // No refusal is an outcome, and no outcome is a refusal.
        for code in table() {
            assert!(code.as_text().parse::<Outcome>().is_err(), "{code:?}");
        }
        for o in OUTCOMES {
            assert!(matches!(Code::parse(o.as_str()), Code::Unknown(_)), "{o}");
        }
        assert!("Ok".parse::<Outcome>().is_err());
    }

    #[test]
    fn the_refusals_of_peers_convert() {
        assert_eq!(Code::from(Refusal::Untrusted), Code::Untrusted);
        assert_eq!(
            Code::from(&Refusal::GrantMissing(Grant::Desktop)),
            Code::GrantMissing(Grant::Desktop)
        );
        assert_eq!(Code::from(Refusal::Untrusted).as_text(), peers::UNTRUSTED);
        assert_eq!(Code::PeerSuspended.as_text(), grants::PEER_SUSPENDED);
        // The text of a refusal is the text of the code it converts to.
        for g in grants::ALL {
            assert_eq!(
                Refusal::GrantMissing(g).code(),
                Code::from(Refusal::GrantMissing(g)).as_text()
            );
        }
    }

    #[test]
    fn an_error_shows_its_code_and_a_detail() {
        let e = LinkError::new(Code::Busy, "queue full");
        assert_eq!(e.to_string(), "busy: queue full");
        assert_eq!(LinkError::new(Code::Busy, "").to_string(), "busy");
        let from: LinkError = Code::NoTray.into_status("tray is down").into();
        assert_eq!(from.code, Code::NoTray);
        assert_eq!(from.detail, "tray is down");
    }
}
