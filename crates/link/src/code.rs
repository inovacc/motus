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
            other => Code::Unknown(other.to_string()),
        }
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

    /// The code a status carries in its `motus-code` trailer. A status with no trailer, or one
    /// that is not valid text, is `Unknown` with what could be read (the gRPC code's name when
    /// there is nothing): it is shown as `failed`.
    pub fn from_status(status: &Status) -> Code {
        match status.metadata().get(TRAILER).map(|v| v.to_str()) {
            Some(Ok(text)) => Code::parse(text),
            Some(Err(_)) => Code::Unknown("(unreadable)".into()),
            None => Code::Unknown(format!("grpc:{:?}", status.code())),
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
        assert_eq!(Code::parse("UNTRUSTED"), Code::Unknown("UNTRUSTED".into()));

        // A status with no trailer, or with one this version does not know.
        let bare = Status::new(tonic::Code::PermissionDenied, "x");
        assert!(
            matches!(Code::from_status(&bare), Code::Unknown(raw) if raw.contains("PermissionDenied"))
        );
        let mut new = Status::new(tonic::Code::Aborted, "x");
        new.metadata_mut()
            .insert(TRAILER, MetadataValue::from_static("brand_new"));
        assert_eq!(Code::from_status(&new), Code::Unknown("brand_new".into()));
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
