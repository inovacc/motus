//! The operations Motus carries out for an objective, kept in a local SQLite database
//! (`operations.sqlite`) so they outlive the connection and the process.
//!
//! One row per operation and one per step. A step is written when it ends, before the next one
//! starts: that is the checkpoint. An operation found `running` when the database is opened was
//! cut by the end of the process that ran it; it becomes `interrupted` and is never continued
//! blindly. States and their transitions are held here, in code.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};

/// The version of the schema this build writes (`PRAGMA user_version`).
const SCHEMA: i64 = 15;
/// The newest schema this build opens as it is. Versions 16 to 19 came from a build that was never
/// merged (BUG-339) and only added tables of its own (`vision_*`), so the tables used here are those
/// of [`SCHEMA`]. Their version is left as it was. The next schema of this program is 20.
const OPENS_UP_TO: i64 = 19;

/// The kinds of a note about an application.
pub const APP_KINDS: [&str; 5] = ["window", "control", "success", "error", "note"];

/// The kinds of a memory record.
pub const MEMORY_KINDS: [&str; 6] = [
    "preference",
    "application",
    "procedural",
    "semantic",
    "episodic",
    "operational",
];

/// How long a request waits for the person, and how long an approval waits to be used.
pub const ASK_MS: i64 = 30 * 60 * 1000;
pub const USE_MS: i64 = 10 * 60 * 1000;

/// The states of an operation.
pub const RUNNING: &str = "running";
pub const COMPLETED: &str = "completed";
pub const FAILED: &str = "failed";
pub const INTERRUPTED: &str = "interrupted";
/// The code of a running operation waiting in line for the desktop (BUG-169).
pub const WAITING_FOR_DESKTOP: &str = "waiting_for_desktop";
pub const CANCELLED: &str = "cancelled";
/// A job whose deadline passed with runs left.
pub const EXPIRED: &str = "expired";

/// Whether an operation may go from `from` to `to`: only a running one changes, and only to an end.
pub fn may(from: &str, to: &str) -> bool {
    from == RUNNING && matches!(to, COMPLETED | FAILED | INTERRUPTED | CANCELLED)
}

/// An acquisition request as [`Store::acquisition_begin`] keys and keeps it.
pub struct AcquisitionClaim<'a> {
    pub requester: &'a str,
    pub request_id: &'a str,
    pub request_sha256: &'a str,
    pub request: &'a str,
    pub execution_id: &'a str,
}

/// What [`Store::acquisition_begin`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Claimed {
    /// No execution had the request: this one is started.
    New,
    /// The same request was sent before: its execution.
    Same(String),
    /// The request id was sent before with another body.
    Reused,
}

#[derive(Debug)]
pub enum StoreError {
    /// The database cannot be opened, read or written.
    Database(String),
    /// The file was written by a newer Motus.
    Newer { found: i64 },
    /// No operation with that id for that owner.
    Unknown,
    /// The operation is not in a state that allows the change.
    State { from: String, to: String },
}

impl StoreError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Database(_) => "operations_store_failed",
            Self::Newer { .. } => "operations_store_newer",
            Self::Unknown => "operation_unknown",
            Self::State { .. } => "operation_state",
        }
    }
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(why) => write!(f, "the operations database: {why}"),
            Self::Newer { found } => write!(
                f,
                "the operations database has schema {found}; this Motus writes {SCHEMA}"
            ),
            Self::Unknown => write!(f, "no operation with that id"),
            Self::State { from, to } => write!(f, "an operation that is {from} cannot become {to}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<rusqlite::Error> for StoreError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error.to_string())
    }
}

pub struct Store {
    db: Mutex<Connection>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl Store {
    /// Opens (and creates or migrates) the database, and ends as `interrupted` every operation a
    /// dead process left `running`. Returns how many those were.
    pub fn open(path: &Path) -> Result<(Self, usize), StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::Database(e.to_string()))?;
        }
        Self::prepare(Connection::open(path)?)
    }

    #[cfg(test)]
    pub(crate) fn in_memory() -> Self {
        Self::prepare(Connection::open_in_memory().expect("sqlite"))
            .expect("schema")
            .0
    }

    /// Opens the database of a Motus that may be running, to read it and to decide approvals:
    /// nothing is migrated and nothing is ended. A database of another version is refused.
    pub fn open_beside(path: &Path) -> Result<Self, StoreError> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let found: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if !(SCHEMA..=OPENS_UP_TO).contains(&found) {
            return Err(StoreError::Newer { found });
        }
        Ok(Self { db: Mutex::new(db) })
    }

    /// Opens the database only to count it ([`Self::summaries`]), read-only, whichever Motus wrote
    /// it: a summary reads four columns that the first version already had, so a database of
    /// another version is read too, and one that lacks them answers with its own error.
    pub fn open_to_count(path: &Path) -> Result<Self, StoreError> {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        Ok(Self { db: Mutex::new(db) })
    }

    fn prepare(db: Connection) -> Result<(Self, usize), StoreError> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        let found: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if found > OPENS_UP_TO {
            return Err(StoreError::Newer { found });
        }
        if found < 1 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE operations (
                     id TEXT PRIMARY KEY, owner TEXT NOT NULL, objective TEXT NOT NULL,
                     state TEXT NOT NULL, code TEXT, created_ms INTEGER NOT NULL,
                     updated_ms INTEGER NOT NULL, report TEXT);
                 CREATE INDEX operations_by_owner ON operations (owner, created_ms);
                 CREATE TABLE steps (
                     operation_id TEXT NOT NULL REFERENCES operations (id), n INTEGER NOT NULL,
                     at_ms INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY (operation_id, n));
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if found < 2 {
            // Version 1 had no jobs. Nothing of it changes.
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE jobs (
                     id TEXT PRIMARY KEY, owner TEXT NOT NULL, objective TEXT NOT NULL,
                     arguments TEXT NOT NULL, next_ms INTEGER NOT NULL, every_ms INTEGER,
                     runs_left INTEGER NOT NULL, state TEXT NOT NULL, running INTEGER NOT NULL DEFAULT 0,
                     created_ms INTEGER NOT NULL, last_ms INTEGER, last_operation TEXT, last_code TEXT);
                 CREATE INDEX jobs_due ON jobs (state, next_ms);
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if found < 3 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE approvals (
                     id TEXT PRIMARY KEY, owner TEXT NOT NULL, tool TEXT NOT NULL, impact TEXT NOT NULL,
                     level INTEGER NOT NULL, state TEXT NOT NULL, created_ms INTEGER NOT NULL,
                     decided_ms INTEGER);
                 PRAGMA user_version = 3;
                 COMMIT;",
            )?;
        }
        if found < 4 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE skills (
                     name TEXT PRIMARY KEY, version INTEGER NOT NULL, hash TEXT NOT NULL,
                     state TEXT NOT NULL, uses INTEGER NOT NULL DEFAULT 0, first_ms INTEGER NOT NULL,
                     decided_ms INTEGER);
                 PRAGMA user_version = 4;
                 COMMIT;",
            )?;
        }
        if found < 5 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE memory (
                     id TEXT PRIMARY KEY, owner TEXT NOT NULL, kind TEXT NOT NULL, subject TEXT NOT NULL,
                     text TEXT NOT NULL, origin TEXT NOT NULL, evidence TEXT, version INTEGER NOT NULL,
                     replaces TEXT, created_ms INTEGER NOT NULL, revoked_ms INTEGER, uses INTEGER NOT NULL DEFAULT 0);
                 CREATE INDEX memory_by_owner ON memory (owner, revoked_ms, kind);
                 PRAGMA user_version = 5;
                 COMMIT;",
            )?;
        }
        if found < 6 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE learnings (
                     id INTEGER PRIMARY KEY, owner TEXT NOT NULL, key TEXT NOT NULL, text TEXT NOT NULL,
                     state TEXT NOT NULL, count INTEGER NOT NULL, evidence TEXT NOT NULL,
                     first_ms INTEGER NOT NULL, last_ms INTEGER NOT NULL, decided_ms INTEGER,
                     UNIQUE (owner, key));
                 PRAGMA user_version = 6;
                 COMMIT;",
            )?;
        }
        if found < 7 {
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE app_notes (
                     id TEXT PRIMARY KEY, app TEXT NOT NULL, version TEXT, publisher TEXT, kind TEXT NOT NULL,
                     text TEXT NOT NULL, owner TEXT NOT NULL, origin TEXT NOT NULL, created_ms INTEGER NOT NULL,
                     checked_ms INTEGER NOT NULL, revoked_ms INTEGER);
                 CREATE INDEX app_notes_by_app ON app_notes (app, owner, revoked_ms);
                 PRAGMA user_version = 7;
                 COMMIT;",
            )?;
        }
        if found < 8 {
            // A record of memory may stop being valid at a time (BACKLOG M-28).
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE memory ADD COLUMN expires_ms INTEGER;
                 PRAGMA user_version = 8;
                 COMMIT;",
            )?;
        }
        if found < 9 {
            // A job may have a time after which no run of it begins (BACKLOG M-20).
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE jobs ADD COLUMN deadline_ms INTEGER;
                 PRAGMA user_version = 9;
                 COMMIT;",
            )?;
        }
        if found < 10 {
            // A failed run of a job may be made again after a wait that doubles (BACKLOG M-20).
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE jobs ADD COLUMN retries_left INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE jobs ADD COLUMN retried INTEGER NOT NULL DEFAULT 0;
                 PRAGMA user_version = 10;
                 COMMIT;",
            )?;
        }
        if found < 11 {
            // An active learning is counted against the objectives it was given to (BACKLOG M-29).
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE learnings ADD COLUMN given INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE learnings ADD COLUMN given_completed INTEGER NOT NULL DEFAULT 0;
                 PRAGMA user_version = 11;
                 COMMIT;",
            )?;
        }
        if found < 12 {
            // An acquisition (contract acquisition/1): one row per request of a requester, made in
            // the same transaction as its operation, so a request sent twice starts one execution.
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE acquisitions (
                     requester TEXT NOT NULL, request_id TEXT NOT NULL,
                     request_sha256 TEXT NOT NULL, request TEXT NOT NULL,
                     execution_id TEXT NOT NULL UNIQUE REFERENCES operations (id),
                     created_ms INTEGER NOT NULL,
                     PRIMARY KEY (requester, request_id));
                 PRAGMA user_version = 12;
                 COMMIT;",
            )?;
        }
        if found < 13 {
            // The requesters the person admitted for a source by approving their first request.
            db.execute_batch(
                "BEGIN;
                 CREATE TABLE acquisition_requesters (
                     requester TEXT NOT NULL, source TEXT NOT NULL,
                     approval_id TEXT NOT NULL, admitted_ms INTEGER NOT NULL,
                     PRIMARY KEY (requester, source));
                 PRAGMA user_version = 13;
                 COMMIT;",
            )?;
        }
        if found < 14 {
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE operations ADD COLUMN contract TEXT;
                 PRAGMA user_version = 14;
                 COMMIT;",
            )?;
        }
        if found < 15 {
            db.execute_batch(
                "BEGIN;
                 ALTER TABLE approvals ADD COLUMN payload_sha256 TEXT;
                 PRAGMA user_version = 15;
                 COMMIT;",
            )?;
        }
        // No run of a job outlives its process.
        db.execute("UPDATE jobs SET running = 0 WHERE running = 1", [])?;
        let cut = db.execute(
            "UPDATE operations SET state = ?1, code = 'interrupted_by_restart', updated_ms = ?2
             WHERE state = ?3",
            params![INTERRUPTED, now_ms(), RUNNING],
        )?;
        Ok((Self { db: Mutex::new(db) }, cut))
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A new operation, `running`.
    pub fn begin(&self, id: &str, owner: &str, objective: &str) -> Result<(), StoreError> {
        self.begin_with_contract(id, owner, objective, None)
    }

    /// A new operation, `running`, with optional versioned contract metadata.
    pub fn begin_with_contract(
        &self,
        id: &str,
        owner: &str,
        objective: &str,
        contract: Option<&Value>,
    ) -> Result<(), StoreError> {
        let now = now_ms();
        self.db().execute(
            "INSERT INTO operations (id, owner, objective, state, created_ms, updated_ms, contract)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
            params![
                id,
                owner,
                objective,
                RUNNING,
                now,
                contract.map(Value::to_string)
            ],
        )?;
        Ok(())
    }

    /// Starts the execution of an acquisition request, or finds the one it already has: the
    /// request's row and its `running` operation are written in one transaction, keyed by
    /// `(requester, request_id)`.
    pub fn acquisition_begin(
        &self,
        claim: &AcquisitionClaim<'_>,
        owner: &str,
        objective: &str,
    ) -> Result<Claimed, StoreError> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found: Option<(String, String)> = tx
            .query_row(
                "SELECT execution_id, request_sha256 FROM acquisitions WHERE requester = ?1 AND request_id = ?2",
                params![claim.requester, claim.request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((execution_id, sha256)) = found {
            return Ok(if sha256 == claim.request_sha256 {
                Claimed::Same(execution_id)
            } else {
                Claimed::Reused
            });
        }
        let now = now_ms();
        tx.execute(
            "INSERT INTO operations (id, owner, objective, state, created_ms, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![claim.execution_id, owner, objective, RUNNING, now],
        )?;
        tx.execute(
            "INSERT INTO acquisitions (requester, request_id, request_sha256, request, execution_id, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![claim.requester, claim.request_id, claim.request_sha256, claim.request, claim.execution_id, now],
        )?;
        tx.commit()?;
        Ok(Claimed::New)
    }

    /// Whether the person admitted `requester` to read `source` (by approving its first request).
    pub fn requester_admitted(&self, requester: &str, source: &str) -> Result<bool, StoreError> {
        let found: Option<i64> = self
            .db()
            .query_row(
                "SELECT 1 FROM acquisition_requesters WHERE requester = ?1 AND source = ?2",
                params![requester, source],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// Admits `requester` to read `source` from now on, under the person's approval `approval_id`.
    pub fn requester_admit(
        &self,
        requester: &str,
        source: &str,
        approval_id: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        self.db().execute(
            "INSERT OR IGNORE INTO acquisition_requesters (requester, source, approval_id, admitted_ms) VALUES (?1, ?2, ?3, ?4)",
            params![requester, source, approval_id, now],
        )?;
        Ok(())
    }

    /// The acquisition an operation executes: (requester, request id), or `None`
    /// for an operation that is not one.
    pub fn acquisition_of(
        &self,
        execution_id: &str,
    ) -> Result<Option<(String, String)>, StoreError> {
        Ok(self
            .db()
            .query_row(
                "SELECT requester, request_id FROM acquisitions WHERE execution_id = ?1",
                [execution_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    /// The acquisitions that stopped running before `cutoff_ms` (any state but `running`, by the
    /// time their operation last changed), oldest first: those whose spool may expire.
    pub fn acquisitions_idle_since(&self, cutoff_ms: i64) -> Result<Vec<String>, StoreError> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT o.id FROM operations o JOIN acquisitions a ON a.execution_id = o.id
             WHERE o.state != ?1 AND o.updated_ms < ?2 ORDER BY o.updated_ms",
        )?;
        let ids = query
            .query_map(params![RUNNING, cutoff_ms], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    /// Ends every acquisition that has waited for the person to sign in (`interrupted`,
    /// `needs_person`) since before `cutoff_ms`: it becomes `failed` with `person_not_available`
    /// (`partial` in its response when it kept records). Returns how many ended now.
    pub fn acquisitions_end_person_waits(&self, cutoff_ms: i64) -> Result<usize, StoreError> {
        Ok(self.db().execute(
            "UPDATE operations SET state = ?1, code = 'person_not_available', updated_ms = ?2
             WHERE state = ?3 AND code = 'needs_person' AND updated_ms < ?4
               AND id IN (SELECT execution_id FROM acquisitions)",
            params![FAILED, now_ms(), INTERRUPTED, cutoff_ms],
        )?)
    }

    /// The request an acquisition was submitted with, as it was stored; `None` for an operation
    /// that is not an acquisition.
    pub fn acquisition_request(&self, execution_id: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .db()
            .query_row(
                "SELECT request FROM acquisitions WHERE execution_id = ?1",
                [execution_id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Takes up a paused acquisition of `owner`: an operation `interrupted` with one of `codes`
    /// becomes `running` again, in one transaction, so two resumes of one pause cannot both start
    /// it. Returns the report its pause left.
    pub fn acquisition_resume(
        &self,
        owner: &str,
        execution_id: &str,
        codes: &[&str],
    ) -> Result<Value, StoreError> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let found: Option<(String, Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT o.state, o.code, o.report FROM operations o JOIN acquisitions a ON a.execution_id = o.id
                 WHERE o.id = ?1 AND o.owner = ?2",
                params![execution_id, owner],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (state, code, report) = found.ok_or(StoreError::Unknown)?;
        let code = code.unwrap_or_default();
        if state != INTERRUPTED || !codes.contains(&code.as_str()) {
            let from = if code.is_empty() {
                state
            } else {
                format!("{state} ({code})")
            };
            return Err(StoreError::State {
                from,
                to: RUNNING.to_owned(),
            });
        }
        tx.execute(
            "UPDATE operations SET state = ?2, code = NULL, report = NULL, updated_ms = ?3 WHERE id = ?1",
            params![execution_id, RUNNING, now_ms()],
        )?;
        tx.commit()?;
        Ok(report
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or(Value::Null))
    }

    /// Whether an operation other than `id` is running: an objective or an acquisition holds the
    /// desktop (design 4.4, one at a time).
    pub fn running_besides(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self.db().query_row(
            "SELECT EXISTS (SELECT 1 FROM operations WHERE state = ?1 AND id != ?2)",
            params![RUNNING, id],
            |r| r.get(0),
        )?)
    }

    /// How many acquisitions of `requester` wait their turn (`interrupted`, `queued`).
    pub fn acquisitions_waiting(&self, requester: &str) -> Result<usize, StoreError> {
        let n: i64 = self.db().query_row(
            "SELECT COUNT(*) FROM operations o JOIN acquisitions a ON a.execution_id = o.id
             WHERE a.requester = ?1 AND o.state = ?2 AND o.code = 'queued'",
            params![requester, INTERRUPTED],
            |r| r.get(0),
        )?;
        Ok(usize::try_from(n).unwrap_or(0))
    }

    /// Takes up the acquisition that has waited longest, when nothing is running: it becomes
    /// `running`, in one transaction with that check, so two processes never start two. Returns
    /// its id and owner, or `None` when something runs or nothing waits.
    pub fn acquisition_take_next(&self) -> Result<Option<(String, String)>, StoreError> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let busy: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM operations WHERE state = ?1)",
            [RUNNING],
            |r| r.get(0),
        )?;
        if busy {
            return Ok(None);
        }
        let next: Option<(String, String)> = tx
            .query_row(
                "SELECT o.id, o.owner FROM operations o JOIN acquisitions a ON a.execution_id = o.id
                 WHERE o.state = ?1 AND o.code = 'queued' ORDER BY a.created_ms, o.id LIMIT 1",
                [INTERRUPTED],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, _)) = &next {
            tx.execute(
                "UPDATE operations SET state = ?2, code = NULL, report = NULL, updated_ms = ?3 WHERE id = ?1",
                params![id, RUNNING, now_ms()],
            )?;
        }
        tx.commit()?;
        Ok(next)
    }

    /// The checkpoint: step `n` of a running operation, as it ended.
    pub fn step(&self, id: &str, n: usize, body: &Value) -> Result<(), StoreError> {
        let db = self.db();
        let state: Option<String> = db
            .query_row("SELECT state FROM operations WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        match state.as_deref() {
            None => return Err(StoreError::Unknown),
            Some(RUNNING) => {}
            Some(other) => {
                return Err(StoreError::State {
                    from: other.to_owned(),
                    to: RUNNING.to_owned(),
                });
            }
        }
        let now = now_ms();
        db.execute(
            "INSERT INTO steps (operation_id, n, at_ms, body) VALUES (?1, ?2, ?3, ?4)",
            params![
                id,
                i64::try_from(n).unwrap_or(i64::MAX),
                now,
                body.to_string()
            ],
        )?;
        db.execute(
            "UPDATE operations SET updated_ms = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// Ends a running operation with its state, code and whole report.
    pub fn finish(&self, id: &str, to: &str, code: &str, report: &Value) -> Result<(), StoreError> {
        let db = self.db();
        let from: Option<String> = db
            .query_row("SELECT state FROM operations WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .optional()?;
        let from = from.ok_or(StoreError::Unknown)?;
        if !may(&from, to) {
            return Err(StoreError::State {
                from,
                to: to.to_owned(),
            });
        }
        db.execute(
            "UPDATE operations SET state = ?2, code = ?3, report = ?4, updated_ms = ?5 WHERE id = ?1",
            params![id, to, code, report.to_string(), now_ms()],
        )?;
        Ok(())
    }

    /// Marks a running operation as waiting in line for the desktop, or clears the mark once it
    /// holds the turn (BUG-169): its code reads `waiting_for_desktop` meanwhile. An operation
    /// that has ended is not touched.
    pub fn waiting(&self, id: &str, waiting: bool) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE operations SET code = CASE WHEN ?2 THEN ?3 ELSE NULL END, updated_ms = ?4
             WHERE id = ?1 AND state = ?5",
            params![id, waiting, WAITING_FOR_DESKTOP, now_ms(), RUNNING],
        )?;
        Ok(())
    }

    /// Adds `then` to the stored report of an operation that has ended: the report of the run
    /// that followed it (BACKLOG M-26). Its state and code are not touched.
    pub fn then(&self, id: &str, then: &Value) -> Result<(), StoreError> {
        let changed = self.db().execute(
            "UPDATE operations SET report = json_set(report, '$.then', json(?2)) WHERE id = ?1 AND report IS NOT NULL",
            params![id, then.to_string()],
        )?;
        if changed == 0 {
            Err(StoreError::Unknown)
        } else {
            Ok(())
        }
    }

    /// One operation of `owner` with its steps. Another owner's operation is unknown.
    pub fn get(&self, owner: &str, id: &str) -> Result<Value, StoreError> {
        let db = self.db();
        let found = db
            .query_row(
                "SELECT objective, state, code, created_ms, updated_ms, report, contract
                 FROM operations WHERE id = ?1 AND owner = ?2",
                params![id, owner],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, Option<String>>(5)?,
                        r.get::<_, Option<String>>(6)?,
                    ))
                },
            )
            .optional()?;
        let (objective, state, code, created, updated, report, contract) =
            found.ok_or(StoreError::Unknown)?;
        let mut read =
            db.prepare("SELECT n, at_ms, body FROM steps WHERE operation_id = ?1 ORDER BY n")?;
        let steps: Vec<Value> = read
            .query_map([id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .filter_map(Result::ok)
            .map(|(n, at, body)| {
                json!({ "n": n, "at_ms": at,
                    "step": serde_json::from_str::<Value>(&body).unwrap_or(Value::Null) })
            })
            .collect();
        Ok(json!({
            "operation_id": id,
            "objective": objective,
            "state": state,
            "code": code,
            "created_ms": created,
            "updated_ms": updated,
            "steps": steps,
            "report": report.and_then(|text| serde_json::from_str::<Value>(&text).ok()),
            "contract": contract.and_then(|text| serde_json::from_str::<Value>(&text).ok()),
        }))
    }

    /// The latest `n` operations of `owner`, newest first, without their steps.
    pub fn recent(&self, owner: &str, n: usize) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT id, objective, state, code, created_ms, updated_ms FROM operations
             WHERE owner = ?1 ORDER BY created_ms DESC, rowid DESC LIMIT ?2",
        )?;
        let rows = read
            .query_map(params![owner, i64::try_from(n).unwrap_or(20)], |r| {
                Ok(json!({
                    "operation_id": r.get::<_, String>(0)?,
                    "objective": r.get::<_, String>(1)?,
                    "state": r.get::<_, String>(2)?,
                    "code": r.get::<_, Option<String>>(3)?,
                    "created_ms": r.get::<_, i64>(4)?,
                    "updated_ms": r.get::<_, i64>(5)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    /// What a summary counts of every operation begun at or after `since_ms`, oldest first, of
    /// every owner: its state, code, start and report. No objective and no step.
    pub fn summaries(&self, since_ms: i64) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT state, code, created_ms, report FROM operations
             WHERE created_ms >= ?1 ORDER BY created_ms, rowid",
        )?;
        let rows = read
            .query_map([since_ms], |r| {
                Ok(json!({
                    "state": r.get::<_, String>(0)?,
                    "code": r.get::<_, Option<String>>(1)?,
                    "created_ms": r.get::<_, i64>(2)?,
                    "report": r.get::<_, Option<String>>(3)?
                        .and_then(|text| serde_json::from_str::<Value>(&text).ok()),
                }))
            })?
            .collect::<Result<Vec<Value>, _>>()?;
        Ok(rows)
    }
}

impl Store {
    /// The request of `owner` to call `tool` with one exact argument digest, waiting for the
    /// person: the one already waiting for that digest, or a new one named `id`. Returns its id.
    #[expect(clippy::too_many_arguments, reason = "one value per column of the row")]
    pub fn approval_ask(
        &self,
        id: &str,
        owner: &str,
        tool: &str,
        payload_sha256: Option<&str>,
        impact: &str,
        level: u8,
        now: i64,
    ) -> Result<String, StoreError> {
        let db = self.db();
        let waiting: Option<String> = db
            .query_row(
                "SELECT id FROM approvals WHERE owner = ?1 AND tool = ?2 AND payload_sha256 IS ?3 AND state = 'pending' AND created_ms >= ?4
                 ORDER BY created_ms DESC LIMIT 1",
                params![owner, tool, payload_sha256, now - ASK_MS],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(waiting) = waiting {
            return Ok(waiting);
        }
        db.execute(
            "INSERT INTO approvals (id, owner, tool, payload_sha256, impact, level, state, created_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'pending', ?7)",
            params![id, owner, tool, payload_sha256, impact, level, now],
        )?;
        Ok(id.to_owned())
    }

    /// Uses the approval the person gave `owner` for `tool` and that argument digest, if one is
    /// waiting to be used. Returns its id.
    pub fn approval_use(
        &self,
        owner: &str,
        tool: &str,
        payload_sha256: Option<&str>,
        now: i64,
    ) -> Result<Option<String>, StoreError> {
        let db = self.db();
        let id: Option<String> = db
            .query_row(
                "SELECT id FROM approvals WHERE owner = ?1 AND tool = ?2 AND payload_sha256 IS ?3 AND state = 'approved' AND decided_ms >= ?4
                 ORDER BY decided_ms LIMIT 1",
                params![owner, tool, payload_sha256, now - USE_MS],
                |r| r.get(0),
            )
            .optional()?;
        let Some(id) = id else { return Ok(None) };
        let used = db.execute(
            "UPDATE approvals SET state = 'used' WHERE id = ?1 AND state = 'approved'",
            params![id],
        )?;
        Ok((used == 1).then_some(id))
    }

    /// The person's answer to a request that still waits. Returns the request.
    pub fn approval_decide(&self, id: &str, approve: bool, now: i64) -> Result<Value, StoreError> {
        let db = self.db();
        let to = if approve { "approved" } else { "denied" };
        let found: Option<(String, i64, String, String, Option<String>)> = db
            .query_row(
                "SELECT state, created_ms, owner, tool, payload_sha256 FROM approvals WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        let Some((state, created, owner, tool, payload_sha256)) = found else {
            return Err(StoreError::Unknown);
        };
        if state != "pending" || created < now - ASK_MS {
            let from = if state == "pending" {
                "expired".to_owned()
            } else {
                state
            };
            return Err(StoreError::State {
                from,
                to: to.to_owned(),
            });
        }
        db.execute(
            "UPDATE approvals SET state = ?2, decided_ms = ?3 WHERE id = ?1",
            params![id, to, now],
        )?;
        Ok(json!({
            "approval_id": id,
            "caller": owner,
            "tool": tool,
            "payload_sha256": payload_sha256,
            "state": to
        }))
    }

    /// The last 50 requests, newest first; one that waited too long, asked or approved, says
    /// `expired`.
    pub fn approvals(&self, now: i64) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT id, owner, tool, payload_sha256, impact, level, state, created_ms, decided_ms FROM approvals
             ORDER BY created_ms DESC, rowid DESC LIMIT 50",
        )?;
        let rows = read
            .query_map([], |r| {
                let (state, created, decided): (String, i64, Option<i64>) = (r.get(6)?, r.get(7)?, r.get(8)?);
                let late = (state == "pending" && created < now - ASK_MS)
                    || (state == "approved" && decided.is_some_and(|at| at < now - USE_MS));
                Ok(json!({
                    "approval_id": r.get::<_, String>(0)?, "caller": r.get::<_, String>(1)?,
                    "tool": r.get::<_, String>(2)?, "payload_sha256": r.get::<_, Option<String>>(3)?,
                    "impact": r.get::<_, String>(4)?, "level": r.get::<_, i64>(5)?,
                    "state": if late { "expired".to_owned() } else { state },
                    "created_ms": created, "decided_ms": decided,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }
}

impl Store {
    /// A skill as it is on disk now. Returns its state: `proposed` when it is new or its content
    /// is not the one registered (the person's answer was for the other content), else the state
    /// the person gave it.
    pub fn skill_seen(
        &self,
        name: &str,
        version: u32,
        hash: &str,
        now: i64,
    ) -> Result<String, StoreError> {
        let db = self.db();
        let known: Option<(String, String)> = db
            .query_row(
                "SELECT hash, state FROM skills WHERE name = ?1",
                params![name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match known {
            Some((registered, state)) if registered == hash => Ok(state),
            Some(_) => {
                db.execute(
                    "UPDATE skills SET version = ?2, hash = ?3, state = 'proposed', decided_ms = NULL WHERE name = ?1",
                    params![name, version, hash],
                )?;
                Ok("proposed".into())
            }
            None => {
                db.execute(
                    "INSERT INTO skills (name, version, hash, state, first_ms) VALUES (?1, ?2, ?3, 'proposed', ?4)",
                    params![name, version, hash, now],
                )?;
                Ok("proposed".into())
            }
        }
    }

    /// The person's answer for the content registered: `active` or `disabled`.
    pub fn skill_decide(&self, name: &str, approve: bool, now: i64) -> Result<Value, StoreError> {
        let state = if approve { "active" } else { "disabled" };
        let changed = self.db().execute(
            "UPDATE skills SET state = ?2, decided_ms = ?3 WHERE name = ?1",
            params![name, state, now],
        )?;
        if changed == 0 {
            return Err(StoreError::Unknown);
        }
        Ok(json!({ "skill": name, "state": state }))
    }

    /// An objective was given this skill.
    pub fn skill_used(&self, name: &str) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE skills SET uses = uses + 1 WHERE name = ?1",
            params![name],
        )?;
        Ok(())
    }

    /// The register, by name.
    pub fn skills(&self) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare("SELECT name, version, hash, state, uses, first_ms, decided_ms FROM skills ORDER BY name")?;
        let rows = read
            .query_map([], |r| {
                Ok(json!({
                    "skill": r.get::<_, String>(0)?, "version": r.get::<_, i64>(1)?, "sha256": r.get::<_, String>(2)?,
                    "state": r.get::<_, String>(3)?, "uses": r.get::<_, i64>(4)?,
                    "first_seen_ms": r.get::<_, i64>(5)?, "decided_ms": r.get::<_, Option<i64>>(6)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }
}

impl Store {
    /// Something an operation of `owner` showed. The same key is one learning: a new operation
    /// adds to its count and its evidence (the last ten operations), and at `propose_at`
    /// operations an observed one becomes proposed. Returns its state.
    pub fn learning_observe(
        &self,
        owner: &str,
        key: &str,
        text: &str,
        operation: &str,
        propose_at: i64,
        now: i64,
    ) -> Result<String, StoreError> {
        let db = self.db();
        let known: Option<(i64, String, i64, String)> = db
            .query_row(
                "SELECT id, state, count, evidence FROM learnings WHERE owner = ?1 AND key = ?2",
                params![owner, key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        let Some((id, state, count, evidence)) = known else {
            let state = if propose_at <= 1 {
                "proposed"
            } else {
                "observed"
            };
            db.execute(
                "INSERT INTO learnings (owner, key, text, state, count, evidence, first_ms, last_ms) VALUES (?1, ?2, ?3, ?4, 1, ?5, ?6, ?6)",
                params![owner, key, text, state, json!([operation]).to_string(), now],
            )?;
            return Ok(state.into());
        };
        let mut operations: Vec<String> = serde_json::from_str(&evidence).unwrap_or_default();
        if operations.iter().any(|seen| seen == operation) {
            return Ok(state);
        }
        operations.push(operation.to_owned());
        let from = operations.len().saturating_sub(10);
        let count = count + 1;
        let state = if state == "observed" && count >= propose_at {
            "proposed".to_owned()
        } else {
            state
        };
        db.execute(
            "UPDATE learnings SET count = ?2, evidence = ?3, state = ?4, last_ms = ?5 WHERE id = ?1",
            params![id, count, json!(operations[from..]).to_string(), state, now],
        )?;
        Ok(state)
    }

    /// The learnings of `owner` (every owner when none is given), the latest first.
    pub fn learnings(&self, owner: Option<&str>) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT id, owner, key, text, state, count, evidence, first_ms, last_ms, decided_ms, given, given_completed FROM learnings
             WHERE (?1 IS NULL OR owner = ?1) ORDER BY last_ms DESC, id DESC LIMIT 200",
        )?;
        let rows = read
            .query_map(params![owner], |r| {
                Ok(json!({
                    "learning_id": r.get::<_, i64>(0)?, "owner": r.get::<_, String>(1)?, "key": r.get::<_, String>(2)?,
                    "text": r.get::<_, String>(3)?, "state": r.get::<_, String>(4)?, "operations": r.get::<_, i64>(5)?,
                    "evidence": serde_json::from_str::<Value>(&r.get::<_, String>(6)?).unwrap_or(Value::Null),
                    "first_ms": r.get::<_, i64>(7)?, "last_ms": r.get::<_, i64>(8)?, "decided_ms": r.get::<_, Option<i64>>(9)?,
                    "given": r.get::<_, i64>(10)?, "given_completed": r.get::<_, i64>(11)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    /// The person's act on a learning: `active` or `rejected` from proposed, `revoked` from
    /// active. Any other change is refused with the state it is in.
    pub fn learning_set(&self, id: i64, to: &str, now: i64) -> Result<Value, StoreError> {
        let db = self.db();
        let from: Option<String> = db
            .query_row(
                "SELECT state FROM learnings WHERE id = ?1",
                params![id],
                |r| r.get(0),
            )
            .optional()?;
        let from = from.ok_or(StoreError::Unknown)?;
        let allowed = matches!(
            (from.as_str(), to),
            ("proposed", "active" | "rejected") | ("active", "revoked")
        );
        if !allowed {
            return Err(StoreError::State {
                from,
                to: to.into(),
            });
        }
        db.execute(
            "UPDATE learnings SET state = ?2, decided_ms = ?3 WHERE id = ?1",
            params![id, to, now],
        )?;
        Ok(json!({ "learning_id": id, "state": to }))
    }

    /// An objective that was given these learnings ended: each counts it, and counts it as completed when it was.
    pub fn learning_given(&self, ids: &[i64], completed: bool) -> Result<(), StoreError> {
        let db = self.db();
        for id in ids {
            db.execute("UPDATE learnings SET given = given + 1, given_completed = given_completed + ?2 WHERE id = ?1", params![id, i64::from(completed)])?;
        }
        Ok(())
    }

    /// What the person validated for `owner`, the most seen first, at most `most`.
    pub fn learning_active(
        &self,
        owner: &str,
        most: usize,
    ) -> Result<Vec<(i64, String)>, StoreError> {
        let db = self.db();
        let mut read = db.prepare("SELECT id, text FROM learnings WHERE owner = ?1 AND state = 'active' ORDER BY count DESC, id LIMIT ?2")?;
        let rows = read
            .query_map(
                params![owner, i64::try_from(most).unwrap_or(i64::MAX)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }
}

impl Store {
    /// A note of `owner` about the application `app`, written for `version` of it.
    #[expect(clippy::too_many_arguments, reason = "one value per column of the row")]
    pub fn app_note_add(
        &self,
        id: &str,
        app: &str,
        version: Option<&str>,
        publisher: Option<&str>,
        kind: &str,
        text: &str,
        owner: &str,
        origin: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        self.db().execute(
            "INSERT INTO app_notes (id, app, version, publisher, kind, text, owner, origin, created_ms, checked_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
            params![id, app, version, publisher, kind, text, owner, origin, now],
        )?;
        Ok(())
    }

    /// The notes about `app` (every application when none is given) of `owner` (every owner when
    /// none is given), newest first, at most 200.
    pub fn app_notes(
        &self,
        app: Option<&str>,
        owner: Option<&str>,
        revoked_too: bool,
    ) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT id, app, version, publisher, kind, text, owner, origin, created_ms, checked_ms, revoked_ms FROM app_notes
             WHERE (?1 IS NULL OR app = ?1) AND (?2 IS NULL OR owner = ?2) AND (?3 OR revoked_ms IS NULL)
             ORDER BY created_ms DESC, rowid DESC LIMIT 200",
        )?;
        let rows = read
            .query_map(params![app, owner, revoked_too], |r| {
                Ok(json!({
                    "note_id": r.get::<_, String>(0)?, "application": r.get::<_, String>(1)?,
                    "version": r.get::<_, Option<String>>(2)?, "publisher": r.get::<_, Option<String>>(3)?,
                    "kind": r.get::<_, String>(4)?, "text": r.get::<_, String>(5)?, "owner": r.get::<_, String>(6)?,
                    "origin": r.get::<_, String>(7)?, "created_ms": r.get::<_, i64>(8)?,
                    "checked_ms": r.get::<_, i64>(9)?, "revoked_ms": r.get::<_, Option<i64>>(10)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    /// The owner saw that a valid note of theirs holds for `version`: it is a note for that
    /// version from now on.
    pub fn app_note_confirm(
        &self,
        owner: &str,
        id: &str,
        version: Option<&str>,
        now: i64,
    ) -> Result<(), StoreError> {
        let changed = self.db().execute(
            "UPDATE app_notes SET version = ?3, checked_ms = ?4 WHERE id = ?1 AND owner = ?2 AND revoked_ms IS NULL",
            params![id, owner, version, now],
        )?;
        if changed == 0 {
            Err(StoreError::Unknown)
        } else {
            Ok(())
        }
    }

    /// Revokes a valid note. With an owner only that owner's; without one, any (the person).
    pub fn app_note_revoke(
        &self,
        owner: Option<&str>,
        id: &str,
        now: i64,
    ) -> Result<(), StoreError> {
        let changed = self.db().execute(
            "UPDATE app_notes SET revoked_ms = ?3 WHERE id = ?1 AND (?2 IS NULL OR owner = ?2) AND revoked_ms IS NULL",
            params![id, owner, now],
        )?;
        if changed == 0 {
            Err(StoreError::Unknown)
        } else {
            Ok(())
        }
    }
}

fn memory_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "memory_id": r.get::<_, String>(0)?, "owner": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?,
        "subject": r.get::<_, String>(3)?, "text": r.get::<_, String>(4)?, "origin": r.get::<_, String>(5)?,
        "evidence": r.get::<_, Option<String>>(6)?, "version": r.get::<_, i64>(7)?,
        "replaces": r.get::<_, Option<String>>(8)?, "created_ms": r.get::<_, i64>(9)?,
        "revoked_ms": r.get::<_, Option<i64>>(10)?, "uses": r.get::<_, i64>(11)?,
        "expires_ms": r.get::<_, Option<i64>>(12)?,
    }))
}

const MEMORY_COLUMNS: &str = "id, owner, kind, subject, text, origin, evidence, version, replaces, created_ms, revoked_ms, uses, expires_ms";

impl Store {
    /// A new record of `owner`. With `replaces`, the record of that id (the owner's, still valid)
    /// is revoked in the same step and the new one is its next version: a correction keeps the
    /// history.
    #[expect(clippy::too_many_arguments, reason = "one value per column of the row")]
    pub fn memory_add(
        &self,
        id: &str,
        owner: &str,
        kind: &str,
        subject: &str,
        text: &str,
        origin: &str,
        evidence: Option<&str>,
        replaces: Option<&str>,
        now: i64,
    ) -> Result<i64, StoreError> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let version = match replaces {
            None => 1,
            Some(old) => {
                let found: Option<(i64, Option<i64>)> = tx
                    .query_row(
                        "SELECT version, revoked_ms FROM memory WHERE id = ?1 AND owner = ?2",
                        params![old, owner],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                match found {
                    None => return Err(StoreError::Unknown),
                    Some((_, Some(_))) => {
                        return Err(StoreError::State {
                            from: "revoked".into(),
                            to: "replaced".into(),
                        });
                    }
                    Some((version, None)) => {
                        tx.execute(
                            "UPDATE memory SET revoked_ms = ?2 WHERE id = ?1",
                            params![old, now],
                        )?;
                        version + 1
                    }
                }
            }
        };
        tx.execute(
            "INSERT INTO memory (id, owner, kind, subject, text, origin, evidence, version, replaces, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![id, owner, kind, subject, text, origin, evidence, version, replaces, now],
        )?;
        tx.commit()?;
        Ok(version)
    }

    /// Makes a record stop being valid at a time (the clock of this machine, in milliseconds).
    pub fn memory_expires(&self, id: &str, at_ms: i64) -> Result<(), StoreError> {
        match self.db().execute(
            "UPDATE memory SET expires_ms = ?2 WHERE id = ?1",
            params![id, at_ms],
        )? {
            0 => Err(StoreError::Unknown),
            _ => Ok(()),
        }
    }

    /// The records of `owner` (every owner when none is given: the person's own view), newest
    /// first, at most 200: of a kind, holding every word of `query` in their subject or text (any
    /// order, any case), with the revoked and the expired ones when asked.
    pub fn memory_list(
        &self,
        owner: Option<&str>,
        kind: Option<&str>,
        query: Option<&str>,
        revoked_too: bool,
    ) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let words: Vec<String> = query
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut read = db.prepare(&format!(
            "SELECT {MEMORY_COLUMNS} FROM memory
             WHERE (?1 IS NULL OR owner = ?1) AND (?2 IS NULL OR kind = ?2)
               AND (?3 OR (revoked_ms IS NULL
                    AND (expires_ms IS NULL OR expires_ms > CAST(strftime('%s', 'now') AS INTEGER) * 1000)))
             ORDER BY created_ms DESC, rowid DESC"
        ))?;
        let mut rows: Vec<Value> = read
            .query_map(params![owner, kind, revoked_too], memory_row)?
            .filter_map(Result::ok)
            .filter(|row| {
                let held = format!(
                    "{} {}",
                    row["subject"].as_str().unwrap_or_default(),
                    row["text"].as_str().unwrap_or_default()
                )
                .to_lowercase();
                words.iter().all(|word| held.contains(word.as_str()))
            })
            .collect();
        // A record about the thing before one that only mentions it: by the words its subject holds,
        // and among equals the newest first, as they were read.
        if !words.is_empty() {
            rows.sort_by_cached_key(|row| {
                let subject = row["subject"].as_str().unwrap_or_default().to_lowercase();
                std::cmp::Reverse(
                    words
                        .iter()
                        .filter(|word| subject.contains(word.as_str()))
                        .count(),
                )
            });
        }
        rows.truncate(200);
        Ok(rows)
    }

    /// Revokes a valid record. With an owner only that owner's; without one, any (the person).
    pub fn memory_revoke(&self, owner: Option<&str>, id: &str, now: i64) -> Result<(), StoreError> {
        let db = self.db();
        let found: Option<Option<i64>> = db
            .query_row(
                "SELECT revoked_ms FROM memory WHERE id = ?1 AND (?2 IS NULL OR owner = ?2)",
                params![id, owner],
                |r| r.get(0),
            )
            .optional()?;
        match found {
            None => Err(StoreError::Unknown),
            Some(Some(_)) => Err(StoreError::State {
                from: "revoked".into(),
                to: "revoked".into(),
            }),
            Some(None) => {
                db.execute(
                    "UPDATE memory SET revoked_ms = ?2 WHERE id = ?1",
                    params![id, now],
                )?;
                Ok(())
            }
        }
    }

    /// Removes a record for good: the person's act, not a caller's.
    pub fn memory_delete(&self, id: &str) -> Result<(), StoreError> {
        match self
            .db()
            .execute("DELETE FROM memory WHERE id = ?1", params![id])?
        {
            0 => Err(StoreError::Unknown),
            _ => Ok(()),
        }
    }

    /// The valid records of `owner` whose subject the objective names (every word of the subject
    /// is in it), the most used and newest first, at most `most`; each is counted as used.
    pub fn memory_for(
        &self,
        owner: &str,
        objective: &str,
        most: usize,
    ) -> Result<Vec<Value>, StoreError> {
        let objective = objective.to_lowercase();
        let mut found: Vec<Value> = self
            .memory_list(Some(owner), None, None, false)?
            .into_iter()
            .filter(|record| {
                let subject = record["subject"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase();
                !subject.trim().is_empty()
                    && subject
                        .split_whitespace()
                        .all(|word| objective.contains(word))
            })
            .collect();
        found.sort_by_key(|record| std::cmp::Reverse(record["uses"].as_i64().unwrap_or(0)));
        found.truncate(most);
        let db = self.db();
        for record in &found {
            db.execute(
                "UPDATE memory SET uses = uses + 1 WHERE id = ?1",
                params![record["memory_id"].as_str()],
            )?;
        }
        Ok(found)
    }
}

/// A job that is due: what the ticker needs to start it.
#[derive(Debug, Clone, PartialEq)]
pub struct Due {
    pub id: String,
    pub owner: String,
    pub objective: String,
    /// The arguments of the objective besides its text, as `motus_schedule` was given them.
    pub arguments: Value,
}

/// The states of a job.
pub const ACTIVE: &str = "active";
pub const DONE: &str = "done";

impl Store {
    /// A new job, `active`: first due at `first_ms`, then every `every_ms` when given, `runs` times
    /// in all.
    #[expect(clippy::too_many_arguments, reason = "one value per column of the row")]
    pub fn job_add(
        &self,
        id: &str,
        owner: &str,
        objective: &str,
        arguments: &Value,
        first_ms: i64,
        every_ms: Option<i64>,
        runs: u32,
        now: i64,
    ) -> Result<(), StoreError> {
        self.db().execute(
            "INSERT INTO jobs (id, owner, objective, arguments, next_ms, every_ms, runs_left, state, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![id, owner, objective, arguments.to_string(), first_ms, every_ms, runs, ACTIVE, now],
        )?;
        Ok(())
    }

    /// How many times a failed run of the job may be made again.
    pub fn job_retries(&self, id: &str, retries: u32) -> Result<(), StoreError> {
        match self.db().execute(
            "UPDATE jobs SET retries_left = ?2 WHERE id = ?1",
            params![id, retries],
        )? {
            0 => Err(StoreError::Unknown),
            _ => Ok(()),
        }
    }

    /// A run of the job failed at `now`. With a retry left, and the job neither cancelled nor
    /// expired, the run is given back and is due again after a wait that doubles with each retry
    /// of the job: 60 s, 120 s, 240 s, ... Gives the time of the retry, or `None` when there is
    /// none.
    pub fn job_retry(&self, id: &str, now: i64) -> Result<Option<i64>, StoreError> {
        let db = self.db();
        let found: Option<(i64, i64, String)> = db
            .query_row(
                "SELECT retries_left, retried, state FROM jobs WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((left, retried, state)) = found else {
            return Err(StoreError::Unknown);
        };
        if left <= 0 || !matches!(state.as_str(), ACTIVE | DONE) {
            return Ok(None);
        }
        let at = now.saturating_add(60_000i64.saturating_mul(1i64 << retried.clamp(0, 10)));
        db.execute(
            "UPDATE jobs SET retries_left = retries_left - 1, retried = retried + 1, runs_left = runs_left + 1,
                 state = ?2, next_ms = ?3 WHERE id = ?1",
            params![id, ACTIVE, at],
        )?;
        Ok(Some(at))
    }

    /// Gives a job a deadline: past it, no run of it begins and it ends `expired`.
    pub fn job_deadline(&self, id: &str, at_ms: i64) -> Result<(), StoreError> {
        match self.db().execute(
            "UPDATE jobs SET deadline_ms = ?2 WHERE id = ?1",
            params![id, at_ms],
        )? {
            0 => Err(StoreError::Unknown),
            _ => Ok(()),
        }
    }

    /// The jobs of `owner`, newest first.
    pub fn jobs(&self, owner: &str) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT id, objective, state, next_ms, every_ms, runs_left, running, created_ms, last_ms, last_operation, last_code, deadline_ms, retries_left, retried
             FROM jobs WHERE owner = ?1 ORDER BY created_ms DESC, rowid DESC LIMIT 100",
        )?;
        let rows = read
            .query_map(params![owner], |r| {
                Ok(json!({
                    "job_id": r.get::<_, String>(0)?, "objective": r.get::<_, String>(1)?,
                    "state": r.get::<_, String>(2)?, "next_ms": r.get::<_, i64>(3)?,
                    "every_ms": r.get::<_, Option<i64>>(4)?, "runs_left": r.get::<_, i64>(5)?,
                    "running": r.get::<_, i64>(6)? == 1, "created_ms": r.get::<_, i64>(7)?,
                    "last_ms": r.get::<_, Option<i64>>(8)?, "last_operation": r.get::<_, Option<String>>(9)?,
                    "last_code": r.get::<_, Option<String>>(10)?,
                    "deadline_ms": r.get::<_, Option<i64>>(11)?,
                    "retries_left": r.get::<_, i64>(12)?, "retried": r.get::<_, i64>(13)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    /// Ends an active job of `owner`. A run that already began goes on; no other begins.
    pub fn job_cancel(&self, owner: &str, id: &str) -> Result<(), StoreError> {
        let db = self.db();
        let state: Option<String> = db
            .query_row(
                "SELECT state FROM jobs WHERE id = ?1 AND owner = ?2",
                params![id, owner],
                |r| r.get(0),
            )
            .optional()?;
        match state.as_deref() {
            None => Err(StoreError::Unknown),
            Some(ACTIVE) => {
                db.execute(
                    "UPDATE jobs SET state = ?1 WHERE id = ?2",
                    params![CANCELLED, id],
                )?;
                Ok(())
            }
            Some(from) => Err(StoreError::State {
                from: from.to_owned(),
                to: CANCELLED.to_owned(),
            }),
        }
    }

    /// The oldest job that is due at `now` and not running, if no job is running at all: one run
    /// at a time, the desktop is one.
    #[cfg(test)]
    pub fn job_due(&self, now: i64) -> Result<Option<Due>, StoreError> {
        self.job_due_beside(now, 0)
    }

    /// [`Self::job_due`] where up to `programs` runs of jobs that start a program may go on at a
    /// time beside the one run of a job with an objective. With 0 it is one run of any kind.
    pub fn job_due_beside(&self, now: i64, programs: i64) -> Result<Option<Due>, StoreError> {
        let db = self.db();
        const IS_PROGRAM: &str = "json_extract(arguments, '$.program') IS NOT NULL";
        let (running_programs, running_objectives): (i64, i64) = db.query_row(
            &format!("SELECT COALESCE(SUM({IS_PROGRAM}), 0), COALESCE(SUM(NOT ({IS_PROGRAM})), 0) FROM jobs WHERE running = 1"),
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        // Which kinds have a place now: 1 when a program job may start, 1 when an objective job may.
        let (program_free, objective_free) = if programs <= 0 {
            let free = i64::from(running_programs + running_objectives == 0);
            (free, free)
        } else {
            (
                i64::from(running_programs < programs.min(8)),
                i64::from(running_objectives == 0),
            )
        };
        if program_free + objective_free == 0 {
            return Ok(None);
        }
        // A job past its deadline ends here, before any run of it could begin.
        db.execute(
            "UPDATE jobs SET state = ?1, last_code = 'deadline_passed'
             WHERE state = ?2 AND running = 0 AND deadline_ms IS NOT NULL AND deadline_ms <= ?3",
            params![EXPIRED, ACTIVE, now],
        )?;
        Ok(db
            .query_row(
                &format!(
                    "SELECT id, owner, objective, arguments FROM jobs WHERE state = ?1 AND next_ms <= ?2 AND running = 0
                       AND (({IS_PROGRAM}) AND ?3 = 1 OR NOT ({IS_PROGRAM}) AND ?4 = 1)
                     ORDER BY next_ms, rowid LIMIT 1"
                ),
                params![ACTIVE, now, program_free, objective_free],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?)),
            )
            .optional()?
            .map(|(id, owner, objective, arguments)| Due {
                id, owner, objective,
                arguments: serde_json::from_str(&arguments).unwrap_or(Value::Null),
            }))
    }

    /// The job is not run now and is looked at again at `at`: what it waits for has not happened.
    /// No run is used.
    pub fn job_wait(&self, id: &str, at: i64) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE jobs SET next_ms = ?2, last_code = 'waiting' WHERE id = ?1 AND running = 0",
            params![id, at],
        )?;
        Ok(())
    }

    /// A run of the job begins at `now`. One run is used. The next is `every_ms` after `now`, not
    /// after the time it was due: runs missed while Motus was not running are not made up. With no
    /// run left the job is `done`.
    pub fn job_began(&self, id: &str, now: i64) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE jobs SET running = 1, last_ms = ?2, last_operation = NULL, last_code = NULL,
                 runs_left = runs_left - 1,
                 next_ms = CASE WHEN every_ms IS NULL THEN next_ms ELSE ?2 + every_ms END,
                 state = CASE WHEN runs_left - 1 <= 0 OR every_ms IS NULL THEN ?3 ELSE state END
             WHERE id = ?1",
            params![id, now, DONE],
        )?;
        Ok(())
    }

    /// The run ended (or was refused before it began): which operation it was, if one began, and
    /// the code it ended with.
    pub fn job_ended(
        &self,
        id: &str,
        operation: Option<&str>,
        code: &str,
    ) -> Result<(), StoreError> {
        self.db().execute(
            "UPDATE jobs SET running = 0, last_operation = ?2, last_code = ?3 WHERE id = ?1",
            params![id, operation, code],
        )?;
        Ok(())
    }
}

impl Store {
    /// What the ended operations of `owner` created at or after `since_ms` used, from their
    /// reports. An operation that is still running or was interrupted has no report and counts
    /// as an operation with no tokens.
    /// What each route was asked for since a time, every owner together: operations, model calls
    /// and tokens, and which models served them. An operation whose report names no route (made
    /// before reports said it, or never ended) is under `not recorded`.
    pub fn usage_by_route(&self, since_ms: i64) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(
            "SELECT COALESCE(json_extract(report, '$.agent.route'), 'not recorded'), COUNT(*),
                    COALESCE(SUM(json_extract(report, '$.usage.model_calls')), 0),
                    COALESCE(SUM(json_extract(report, '$.usage.input_tokens')), 0),
                    COALESCE(SUM(json_extract(report, '$.usage.output_tokens')), 0),
                    COALESCE(GROUP_CONCAT(DISTINCT json_extract(report, '$.usage.served_by')), '')
             FROM operations WHERE created_ms >= ?1 GROUP BY 1 ORDER BY 1",
        )?;
        let rows = read
            .query_map([since_ms], |r| {
                Ok(json!({
                    "route": r.get::<_, String>(0)?, "operations": r.get::<_, i64>(1)?,
                    "model_calls": r.get::<_, i64>(2)?, "input_tokens": r.get::<_, i64>(3)?,
                    "output_tokens": r.get::<_, i64>(4)?, "served_by": r.get::<_, String>(5)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    /// The pictures an operation's model read (its `screen_ask` steps), from its report.
    const PICTURES_READ: &'static str =
        "(SELECT COUNT(*) FROM json_each(CASE WHEN json_type(report, '$.steps') = 'array'
        THEN json_extract(report, '$.steps') ELSE '[]' END)
        WHERE json_extract(value, '$.tool') = 'screen_ask')";

    /// Keeps the person's verdict on how an ended operation's pictures were read: `right` or
    /// `wrong`, in its report as `vision_judged`, beside `usage.vision_route` (M-55). Refused for
    /// an operation that is unknown, has not ended, or read no picture. Judging again replaces the
    /// verdict.
    pub fn judge_vision(&self, id: &str, right: bool) -> Result<String, StoreError> {
        let db = self.db();
        let found: Option<(String, Option<String>, i64)> = db
            .query_row(
                &format!(
                    "SELECT CASE WHEN report IS NULL THEN 'not ended' ELSE state END,
                            json_extract(report, '$.usage.vision_route'), {}
                     FROM operations WHERE id = ?1",
                    Self::PICTURES_READ
                ),
                [id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    ))
                },
            )
            .optional()?;
        let (state, route, pictures) = found.ok_or(StoreError::Unknown)?;
        let refused = |from: String| StoreError::State {
            from,
            to: "judged".into(),
        };
        // No report yet: the operation has not ended.
        if state == "not ended" {
            return Err(refused(state));
        }
        let route = route.ok_or_else(|| refused("without a route for pictures".into()))?;
        if pictures == 0 {
            return Err(refused("without a picture read".into()));
        }
        db.execute(
            "UPDATE operations SET report = json_set(report, '$.vision_judged', ?2) WHERE id = ?1",
            params![id, if right { "right" } else { "wrong" }],
        )?;
        Ok(route)
    }

    /// Per route for pictures: the operations since `since_ms` that read at least one picture,
    /// the pictures read, and how many operations the person judged right and wrong (M-55).
    pub fn vision_by_route(&self, since_ms: i64) -> Result<Vec<Value>, StoreError> {
        let db = self.db();
        let mut read = db.prepare(&format!(
            "SELECT json_extract(report, '$.usage.vision_route'), COUNT(*), SUM({0}),
                    COALESCE(SUM(json_extract(report, '$.vision_judged') = 'right'), 0),
                    COALESCE(SUM(json_extract(report, '$.vision_judged') = 'wrong'), 0)
             FROM operations
             WHERE created_ms >= ?1 AND json_extract(report, '$.usage.vision_route') IS NOT NULL
                   AND {0} > 0
             GROUP BY 1 ORDER BY 1",
            Self::PICTURES_READ
        ))?;
        let rows = read
            .query_map([since_ms], |r| {
                Ok(json!({
                    "route": r.get::<_, String>(0)?, "operations": r.get::<_, i64>(1)?,
                    "pictures": r.get::<_, i64>(2)?, "right": r.get::<_, i64>(3)?,
                    "wrong": r.get::<_, i64>(4)?,
                }))
            })?
            .filter_map(Result::ok)
            .collect();
        Ok(rows)
    }

    pub fn usage(&self, owner: &str, since_ms: i64) -> Result<Value, StoreError> {
        let db = self.db();
        let sum =
            |field: &str| format!("COALESCE(SUM(json_extract(report, '$.usage.{field}')), 0)");
        let row = db.query_row(
            &format!(
                "SELECT COUNT(*), {}, {}, {},
                     COALESCE(SUM(json_extract(report, '$.numbers.tool_calls')), 0),
                     COALESCE(SUM(json_extract(report, '$.numbers.recovered')), 0),
                     COALESCE(SUM(json_extract(report, '$.usage.model_ms')), 0),
                     COALESCE(SUM(json_extract(report, '$.elapsed_ms')), 0),
                     COALESCE(SUM(state = 'completed'), 0),
                     COALESCE(SUM(json_extract(report, '$.usage.cost.micros')), 0),
                     COUNT(json_extract(report, '$.usage.cost.micros'))
                 FROM operations WHERE owner = ?1 AND created_ms >= ?2",
                sum("model_calls"),
                sum("input_tokens"),
                sum("output_tokens")
            ),
            params![owner, since_ms],
            |r| {
                (0..11)
                    .map(|at| r.get::<_, i64>(at))
                    .collect::<Result<Vec<i64>, _>>()
            },
        )?;
        // An operation recorded before the numbers existed counts 0 tool calls.
        let mut usage = json!({
            "operations": row[0], "model_calls": row[1], "input_tokens": row[2], "output_tokens": row[3],
            "tool_calls": row[4], "recovered": row[5], "model_ms": row[6], "elapsed_ms": row[7],
            "completed": row[8],
        });
        // Money only where a price was written when the operation ran; the count says how many the sum covers.
        if row[10] > 0 {
            usage["cost_micros"] = json!(row[9]);
            usage["priced_operations"] = json!(row[10]);
        }
        Ok(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_sqlite_contains_the_wal_page_size_fix() {
        let db = Connection::open_in_memory().expect("in-memory SQLite");
        let version: String = db
            .query_row("SELECT sqlite_version()", [], |row| row.get(0))
            .expect("SQLite version");
        let parts: Vec<u32> = version
            .split('.')
            .map_while(|part| part.parse::<u32>().ok())
            .collect();
        let patched = match parts.as_slice() {
            [major, minor, patch, ..] => (*major, *minor, *patch) >= (3, 54, 0),
            _ => false,
        };

        assert!(
            patched,
            "bundled SQLite {version} predates the WAL page-size fix in 3.54.0"
        );
    }

    /// M-55: the person's verdict on how an objective's pictures were read is kept with its
    /// route, and counted per route; only an ended operation that read a picture is judged.
    /// BUG-169: an operation in line for the desktop reads waiting_for_desktop, then plain running;
    /// an ended one keeps its code.
    #[test]
    fn an_operation_in_line_for_the_desktop_says_so() {
        let store = Store::in_memory();
        store.begin("a", "local", "act").unwrap();
        store.waiting("a", true).unwrap();
        let read = store.get("local", "a").unwrap();
        assert_eq!(read["state"], RUNNING, "{read}");
        assert_eq!(read["code"], WAITING_FOR_DESKTOP, "{read}");
        store.waiting("a", false).unwrap();
        assert!(store.get("local", "a").unwrap()["code"].is_null());
        store.finish("a", COMPLETED, "ok", &json!({})).unwrap();
        store.waiting("a", true).unwrap();
        assert_eq!(store.get("local", "a").unwrap()["code"], "ok");
    }

    #[test]
    fn a_verdict_on_the_pictures_is_kept_and_counted_per_route() {
        let store = Store::in_memory();
        let ended = |id: &str, route: Option<&str>, steps: Value| {
            store.begin(id, "local", "read it").unwrap();
            let mut report = json!({ "status": "completed", "steps": steps, "usage": {} });
            if let Some(route) = route {
                report["usage"]["vision_route"] = json!(route);
            }
            store.finish(id, COMPLETED, "ok", &report).unwrap();
        };
        let asked = json!([{ "tool": "windows_inspect" }, { "tool": "screen_ask" }, { "tool": "screen_ask" }]);
        ended("a", Some("anthropic/smart"), asked.clone());
        ended("b", Some("anthropic/smart"), asked.clone());
        ended("c", Some("anthropic/fast"), asked);
        ended(
            "no-picture",
            Some("anthropic/fast"),
            json!([{ "tool": "windows_inspect" }]),
        );
        ended("old", None, json!([{ "tool": "screen_ask" }]));
        // Steps that are not a list read as no picture, not as an error (Codex).
        ended(
            "odd",
            Some("anthropic/fast"),
            json!({ "tool": "screen_ask" }),
        );
        store.begin("running", "local", "read it").unwrap();

        assert_eq!(store.judge_vision("a", true).unwrap(), "anthropic/smart");
        assert_eq!(store.judge_vision("b", false).unwrap(), "anthropic/smart");
        // Judged again: the later verdict replaces the first.
        store.judge_vision("c", false).unwrap();
        store.judge_vision("c", true).unwrap();
        assert!(matches!(
            store.judge_vision("nothing", true),
            Err(StoreError::Unknown)
        ));
        for refused in ["running", "no-picture", "old", "odd"] {
            assert!(
                matches!(
                    store.judge_vision(refused, true),
                    Err(StoreError::State { .. })
                ),
                "{refused} was judged"
            );
        }
        assert_eq!(
            store.vision_by_route(0).unwrap(),
            vec![
                json!({ "route": "anthropic/fast", "operations": 1, "pictures": 2, "right": 1, "wrong": 0 }),
                json!({ "route": "anthropic/smart", "operations": 2, "pictures": 4, "right": 1, "wrong": 1 }),
            ]
        );
    }

    #[test]
    fn a_versioned_mission_contract_is_stored_and_returned_with_its_operation() {
        let store = Store::in_memory();
        let contract = json!({
            "version": "mission/1",
            "execution_mode": "autonomous",
            "platform_ai_authorized": true,
            "allow_mutations": false,
        });
        store
            .begin_with_contract("mission-1", "local", "read a window", Some(&contract))
            .unwrap();
        assert_eq!(
            store.get("local", "mission-1").unwrap()["contract"],
            contract
        );
        assert!(matches!(
            store.get("other", "mission-1"),
            Err(StoreError::Unknown)
        ));
    }

    #[test]
    fn a_request_sent_twice_starts_one_execution_and_a_changed_body_is_refused() {
        let store = Store::in_memory();
        let claim = |requester, request_id, sha, execution_id| AcquisitionClaim {
            requester,
            request_id,
            request_sha256: sha,
            request: "{}",
            execution_id,
        };
        let begin = |c: AcquisitionClaim<'_>| {
            store
                .acquisition_begin(&c, "local", "acquisition r1 gmail")
                .unwrap()
        };
        assert_eq!(begin(claim("sounding", "r1", "aa", "e1")), Claimed::New);
        assert_eq!(
            begin(claim("sounding", "r1", "aa", "e2")),
            Claimed::Same("e1".into())
        );
        assert_eq!(begin(claim("sounding", "r1", "bb", "e3")), Claimed::Reused);
        // The key is the requester's: another requester may use the same id.
        assert_eq!(begin(claim("lumi", "r1", "bb", "e4")), Claimed::New);
        assert_eq!(store.get("local", "e1").unwrap()["state"], RUNNING);
        assert_eq!(
            store.get("local", "e2").unwrap_err().code(),
            "operation_unknown",
            "no second operation"
        );
        assert_eq!(
            store.get("local", "e3").unwrap_err().code(),
            "operation_unknown"
        );
        assert_eq!(
            store.acquisition_of("e1").unwrap(),
            Some(("sounding".into(), "r1".into()))
        );
        assert_eq!(
            store.acquisition_of("e4").unwrap().map(|a| a.0),
            Some("lumi".into())
        );
        assert_eq!(store.acquisition_of("nope").unwrap(), None);
    }

    /// A pause is taken up once: the operation runs again under its own id, and a second resume
    /// of the same pause, a pause whose cause is not given, another owner's acquisition and an
    /// operation that is not an acquisition are refused.
    #[test]
    fn a_paused_acquisition_is_taken_up_once_and_only_for_the_causes_given() {
        let store = Store::in_memory();
        let claim = AcquisitionClaim {
            requester: "sounding",
            request_id: "r1",
            request_sha256: "aa",
            request: "{\"x\":1}",
            execution_id: "e1",
        };
        store
            .acquisition_begin(&claim, "local", "acquisition r1 gmail")
            .unwrap();
        assert_eq!(
            store.acquisition_request("e1").unwrap().as_deref(),
            Some("{\"x\":1}")
        );
        store
            .finish(
                "e1",
                INTERRUPTED,
                "human_paused",
                &serde_json::json!({ "executed_ms": 1200 }),
            )
            .unwrap();
        let person = ["paused", "human_paused", "session_locked", "emergency_stop"];
        assert_eq!(
            store
                .acquisition_resume("local", "e1", &["paused"])
                .unwrap_err()
                .code(),
            "operation_state",
            "the requester's own pause only"
        );
        assert_eq!(
            store
                .acquisition_resume("peer:x", "e1", &person)
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        assert_eq!(
            store.acquisition_resume("local", "e1", &person).unwrap()["executed_ms"],
            1200
        );
        assert_eq!(store.get("local", "e1").unwrap()["state"], RUNNING);
        assert_eq!(
            store
                .acquisition_resume("local", "e1", &person)
                .unwrap_err()
                .code(),
            "operation_state",
            "one resume per pause"
        );
        store.begin("o1", "local", "an objective").unwrap();
        store
            .finish("o1", INTERRUPTED, "human_paused", &Value::Null)
            .unwrap();
        assert_eq!(
            store
                .acquisition_resume("local", "o1", &person)
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        assert_eq!(store.acquisition_request("o1").unwrap(), None);
    }

    /// Only acquisitions that stopped running before the cut are offered to the sweep, oldest first;
    /// one that changed exactly at the cut is not.
    #[test]
    fn only_acquisitions_that_stopped_before_the_cut_may_expire() {
        let store = Store::in_memory();
        for (n, id) in ["e1", "e2", "e3"].into_iter().enumerate() {
            let claim = AcquisitionClaim {
                requester: "sounding",
                request_id: &format!("r{n}"),
                request_sha256: "aa",
                request: "{}",
                execution_id: id,
            };
            store
                .acquisition_begin(&claim, "local", "acquisition")
                .unwrap();
        }
        store.finish("e2", "completed", "ok", &Value::Null).unwrap();
        store
            .finish("e3", INTERRUPTED, "human_paused", &Value::Null)
            .unwrap();
        store.begin("o1", "local", "an objective").unwrap();
        store.finish("o1", "completed", "ok", &Value::Null).unwrap();
        let at = |id: &str, ms: i64| {
            store
                .db()
                .execute(
                    "UPDATE operations SET updated_ms = ?2 WHERE id = ?1",
                    params![id, ms],
                )
                .unwrap()
        };
        at("e1", 100);
        at("e2", 300);
        at("e3", 200);
        at("o1", 100);
        assert_eq!(
            store.acquisitions_idle_since(1_000).unwrap(),
            ["e3", "e2"],
            "running e1 and the objective o1 are never offered"
        );
        assert_eq!(
            store.acquisitions_idle_since(300).unwrap(),
            ["e3"],
            "changed at the cut: kept"
        );
        assert_eq!(store.acquisitions_idle_since(301).unwrap(), ["e3", "e2"]);
        assert!(store.acquisitions_idle_since(0).unwrap().is_empty());
    }

    /// A sign-in nobody answered ends `person_not_available` once its wait is past the cut, and
    /// only that: another pause, an objective waiting the same way, and a newer wait stay.
    #[test]
    fn a_sign_in_nobody_answered_ends_and_other_pauses_stay() {
        let store = Store::in_memory();
        for (n, id) in ["old", "new", "paused"].into_iter().enumerate() {
            let claim = AcquisitionClaim {
                requester: "sounding",
                request_id: &format!("r{n}"),
                request_sha256: "aa",
                request: "{}",
                execution_id: id,
            };
            store
                .acquisition_begin(&claim, "local", "acquisition")
                .unwrap();
        }
        store
            .finish("old", INTERRUPTED, "needs_person", &Value::Null)
            .unwrap();
        store
            .finish("new", INTERRUPTED, "needs_person", &Value::Null)
            .unwrap();
        store
            .finish("paused", INTERRUPTED, "human_paused", &Value::Null)
            .unwrap();
        store.begin("o1", "local", "an objective").unwrap();
        store
            .finish("o1", INTERRUPTED, "needs_person", &Value::Null)
            .unwrap();
        let at = |id: &str, ms: i64| {
            store
                .db()
                .execute(
                    "UPDATE operations SET updated_ms = ?2 WHERE id = ?1",
                    params![id, ms],
                )
                .unwrap()
        };
        for id in ["old", "paused", "o1"] {
            at(id, 100);
        }
        at("new", 500);
        assert_eq!(
            store.acquisitions_end_person_waits(100).unwrap(),
            0,
            "a wait changed exactly at the cut stays"
        );
        assert_eq!(store.acquisitions_end_person_waits(101).unwrap(), 1);
        let state = |id: &str| {
            let op = store.get("local", id).unwrap();
            (
                op["state"].as_str().unwrap().to_owned(),
                op["code"].as_str().unwrap_or("").to_owned(),
            )
        };
        assert_eq!(
            state("old"),
            (FAILED.to_owned(), "person_not_available".to_owned())
        );
        assert_eq!(
            state("new"),
            (INTERRUPTED.to_owned(), "needs_person".to_owned())
        );
        assert_eq!(
            state("paused"),
            (INTERRUPTED.to_owned(), "human_paused".to_owned())
        );
        assert_eq!(
            state("o1"),
            (INTERRUPTED.to_owned(), "needs_person".to_owned()),
            "an objective is not an acquisition"
        );
        assert_eq!(store.acquisitions_end_person_waits(101).unwrap(), 0, "once");
    }

    /// One at a time: while anything runs nothing is taken up; then the acquisition that waited
    /// longest starts, once, and the count of a requester's waiting ones goes down with it.
    #[test]
    fn the_acquisition_that_waited_longest_starts_when_nothing_runs() {
        let store = Store::in_memory();
        for (n, (id, requester)) in [
            ("late", "sounding"),
            ("early", "sounding"),
            ("other", "casement"),
        ]
        .into_iter()
        .enumerate()
        {
            let claim = AcquisitionClaim {
                requester,
                request_id: &format!("r{n}"),
                request_sha256: "aa",
                request: "{}",
                execution_id: id,
            };
            store
                .acquisition_begin(&claim, "local", "acquisition")
                .unwrap();
            store
                .finish(id, INTERRUPTED, "queued", &Value::Null)
                .unwrap();
        }
        let born = |id: &str, ms: i64| {
            store
                .db()
                .execute(
                    "UPDATE acquisitions SET created_ms = ?2 WHERE execution_id = ?1",
                    params![id, ms],
                )
                .unwrap()
        };
        born("late", 300);
        born("early", 100);
        born("other", 200);
        assert_eq!(store.acquisitions_waiting("sounding").unwrap(), 2);
        assert_eq!(store.acquisitions_waiting("casement").unwrap(), 1);
        assert_eq!(store.acquisitions_waiting("nobody").unwrap(), 0);
        // An objective runs: nothing starts.
        store.begin("o1", "local", "an objective").unwrap();
        assert!(store.running_besides("x").unwrap());
        assert!(
            !store.running_besides("o1").unwrap(),
            "itself is not another"
        );
        assert_eq!(store.acquisition_take_next().unwrap(), None);
        store.finish("o1", "completed", "ok", &Value::Null).unwrap();
        assert!(!store.running_besides("x").unwrap());
        // In the order they were submitted, one at a time.
        assert_eq!(
            store.acquisition_take_next().unwrap(),
            Some(("early".to_owned(), "local".to_owned()))
        );
        assert_eq!(store.get("local", "early").unwrap()["state"], RUNNING);
        assert_eq!(
            store.acquisition_take_next().unwrap(),
            None,
            "early runs now"
        );
        assert_eq!(store.acquisitions_waiting("sounding").unwrap(), 1);
        store
            .finish("early", "completed", "ok", &Value::Null)
            .unwrap();
        assert_eq!(
            store.acquisition_take_next().unwrap(),
            Some(("other".to_owned(), "local".to_owned()))
        );
        store
            .finish("other", INTERRUPTED, "human_paused", &Value::Null)
            .unwrap();
        // A pause of the person is not a place in the queue.
        assert_eq!(
            store.acquisition_take_next().unwrap(),
            Some(("late".to_owned(), "local".to_owned()))
        );
        store
            .finish("late", "completed", "ok", &Value::Null)
            .unwrap();
        assert_eq!(store.acquisition_take_next().unwrap(), None, "none waits");
    }

    #[test]
    fn a_failed_run_is_made_again_after_a_wait_that_doubles_until_the_retries_are_used() {
        let store = Store::in_memory();
        store
            .job_add("j1", "local", "once", &Value::Null, 1_000, None, 1, 0)
            .unwrap();
        store.job_retries("j1", 2).unwrap();
        let state = || {
            let jobs = store.jobs("local").unwrap();
            let job = jobs
                .iter()
                .find(|job| job["job_id"] == "j1")
                .unwrap()
                .clone();
            (
                job["state"].as_str().unwrap().to_owned(),
                job["runs_left"].as_i64().unwrap(),
                job["retries_left"].as_i64().unwrap(),
                job["next_ms"].as_i64().unwrap(),
            )
        };
        store.job_began("j1", 1_000).unwrap();
        store
            .job_ended("j1", Some("op-1"), "model_unavailable")
            .unwrap();
        assert_eq!(
            state().0,
            "done",
            "a job of one run is done once the run began"
        );
        assert_eq!(
            store.job_retry("j1", 10_000).unwrap(),
            Some(70_000),
            "the first retry is 60 s after the failure"
        );
        assert_eq!(state(), ("active".to_owned(), 1, 1, 70_000));
        assert_eq!(store.job_due(69_999).unwrap().map(|due| due.id), None);
        assert_eq!(
            store.job_due(70_000).unwrap().map(|due| due.id).as_deref(),
            Some("j1")
        );
        store.job_began("j1", 70_000).unwrap();
        store
            .job_ended("j1", Some("op-2"), "model_unavailable")
            .unwrap();
        assert_eq!(
            store.job_retry("j1", 80_000).unwrap(),
            Some(200_000),
            "the second is 120 s after"
        );
        store.job_began("j1", 200_000).unwrap();
        store
            .job_ended("j1", Some("op-3"), "model_unavailable")
            .unwrap();
        assert_eq!(
            store.job_retry("j1", 210_000).unwrap(),
            None,
            "no retry is left"
        );
        assert_eq!(state().0, "done");
        // A cancelled job is not brought back by a retry.
        store
            .job_add(
                "j2",
                "local",
                "often",
                &Value::Null,
                1_000,
                Some(60_000),
                3,
                0,
            )
            .unwrap();
        store.job_retries("j2", 1).unwrap();
        store.job_began("j2", 1_000).unwrap();
        store.job_cancel("local", "j2").unwrap();
        store
            .job_ended("j2", Some("op-4"), "model_unavailable")
            .unwrap();
        assert_eq!(store.job_retry("j2", 2_000).unwrap(), None);
        assert_eq!(
            store.job_retry("nope", 1).unwrap_err().code(),
            "operation_unknown"
        );
    }

    #[test]
    fn a_job_past_its_deadline_ends_expired_and_no_run_of_it_begins() {
        let store = Store::in_memory();
        store
            .job_add(
                "j1",
                "local",
                "look",
                &Value::Null,
                1_000,
                Some(60_000),
                5,
                0,
            )
            .unwrap();
        store.job_deadline("j1", 100_000).unwrap();
        store
            .job_add("j2", "local", "other", &Value::Null, 150_000, None, 1, 0)
            .unwrap();
        assert_eq!(
            store.job_deadline("nope", 1).unwrap_err().code(),
            "operation_unknown"
        );
        let due = store
            .job_due(5_000)
            .unwrap()
            .expect("due before the deadline");
        assert_eq!(due.id, "j1");
        store.job_began("j1", 5_000).unwrap();
        store.job_ended("j1", Some("op-1"), "done").unwrap();
        assert_eq!(
            store.job_due(120_000).unwrap().map(|due| due.id),
            None,
            "j1 is past its deadline, j2 not yet due"
        );
        let jobs = store.jobs("local").unwrap();
        let j1 = jobs.iter().find(|job| job["job_id"] == "j1").unwrap();
        assert_eq!(
            (
                j1["state"].as_str(),
                j1["last_code"].as_str(),
                j1["deadline_ms"].as_i64()
            ),
            (Some("expired"), Some("deadline_passed"), Some(100_000))
        );
        assert_eq!(j1["runs_left"], 4, "the runs it did not make are not made");
        assert_eq!(
            store.job_due(150_000).unwrap().map(|due| due.id).as_deref(),
            Some("j2"),
            "a job without a deadline is as before"
        );
        assert_eq!(
            store.job_cancel("local", "j1").unwrap_err().code(),
            "operation_state",
            "an expired job is ended"
        );
    }

    #[test]
    fn a_job_runs_when_due_one_at_a_time_and_ends_after_its_last_run_without_making_up_missed_ones()
    {
        let store = Store::in_memory();
        store
            .job_add(
                "j1",
                "local",
                "look",
                &json!({"max_steps": 3}),
                1_000,
                Some(60_000),
                2,
                0,
            )
            .unwrap();
        store
            .job_add("j2", "local", "once", &Value::Null, 2_000, None, 1, 0)
            .unwrap();
        assert_eq!(store.job_due(999).unwrap(), None, "nothing is due yet");
        let due = store.job_due(5_000).unwrap().expect("the oldest due job");
        assert_eq!(
            (due.id.as_str(), due.owner.as_str(), &due.arguments),
            ("j1", "local", &json!({"max_steps": 3}))
        );
        store.job_began("j1", 5_000).unwrap();
        assert_eq!(
            store.job_due(5_000).unwrap(),
            None,
            "j2 is due, but a job is running"
        );
        store.job_ended("j1", Some("op-1"), "done").unwrap();
        assert_eq!(store.job_due(5_000).unwrap().unwrap().id, "j2");
        store.job_began("j2", 5_000).unwrap();
        store.job_ended("j2", None, "ai_key_missing").unwrap();
        // j1 was due at 1000 and began at 5000: its next run is 60 s after 5000, and it is its last.
        assert_eq!(store.job_due(64_999).unwrap(), None);
        // Motus was away for a long time: one run, not the many that were missed.
        assert_eq!(store.job_due(10_000_000).unwrap().unwrap().id, "j1");
        store.job_began("j1", 10_000_000).unwrap();
        store.job_ended("j1", Some("op-2"), "step_limit").unwrap();
        assert_eq!(store.job_due(i64::MAX).unwrap(), None, "every job is done");
        let jobs = store.jobs("local").unwrap();
        assert_eq!(jobs.len(), 2);
        let j1 = jobs.iter().find(|j| j["job_id"] == "j1").unwrap();
        assert_eq!(
            (
                &j1["state"],
                &j1["runs_left"],
                &j1["last_operation"],
                &j1["last_code"]
            ),
            (
                &json!("done"),
                &json!(0),
                &json!("op-2"),
                &json!("step_limit")
            )
        );
        let j2 = jobs.iter().find(|j| j["job_id"] == "j2").unwrap();
        assert_eq!(
            (&j2["state"], &j2["last_operation"], &j2["last_code"]),
            (&json!("done"), &Value::Null, &json!("ai_key_missing"))
        );
        assert!(
            store.jobs("peer:x").unwrap().is_empty(),
            "another owner sees none"
        );
    }

    #[test]
    fn only_the_owner_cancels_a_job_and_only_while_it_is_active() {
        let store = Store::in_memory();
        store
            .job_add("j", "local", "look", &Value::Null, 0, Some(60_000), 5, 0)
            .unwrap();
        assert_eq!(
            store.job_cancel("peer:x", "j").unwrap_err().code(),
            "operation_unknown"
        );
        store.job_cancel("local", "j").unwrap();
        assert_eq!(
            store.job_due(i64::MAX).unwrap(),
            None,
            "a cancelled job is never due"
        );
        assert_eq!(
            store.job_cancel("local", "j").unwrap_err().code(),
            "operation_state"
        );
        assert_eq!(
            store.job_cancel("local", "nope").unwrap_err().code(),
            "operation_unknown"
        );
    }

    #[test]
    fn a_database_of_version_1_gains_the_jobs_and_keeps_its_operations() {
        let db = Connection::open_in_memory().expect("sqlite");
        db.execute_batch(
            "CREATE TABLE operations (id TEXT PRIMARY KEY, owner TEXT NOT NULL, objective TEXT NOT NULL,
                 state TEXT NOT NULL, code TEXT, created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL, report TEXT);
             CREATE INDEX operations_by_owner ON operations (owner, created_ms);
             CREATE TABLE steps (operation_id TEXT NOT NULL REFERENCES operations (id), n INTEGER NOT NULL,
                 at_ms INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY (operation_id, n));
             INSERT INTO operations VALUES ('old', 'local', 'kept', 'completed', 'done', 1, 2, NULL);
             PRAGMA user_version = 1;",
        )
        .expect("a version 1 database");
        let (store, cut) = Store::prepare(db).expect("migrated");
        assert_eq!(cut, 0);
        assert_eq!(store.get("local", "old").unwrap()["objective"], "kept");
        store
            .job_add("j", "local", "look", &Value::Null, 0, None, 1, 0)
            .unwrap();
        let version: i64 = store
            .db()
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA);
    }

    #[test]
    fn a_learning_is_one_per_owner_and_key_is_proposed_at_two_operations_and_only_the_person_moves_it_on()
     {
        let store = Store::in_memory();
        let see = |owner: &str, operation: &str, now: i64| {
            store
                .learning_observe(
                    owner,
                    "recovered:act:inspect_first",
                    "Inspect first.",
                    operation,
                    2,
                    now,
                )
                .unwrap()
        };
        assert_eq!(see("local", "op-1", 1), "observed");
        assert_eq!(
            see("local", "op-1", 2),
            "observed",
            "the same operation is not seen twice"
        );
        assert_eq!(
            see("peer:x", "op-9", 3),
            "observed",
            "another owner has its own"
        );
        assert!(store.learning_active("local", 5).unwrap().is_empty());
        assert_eq!(
            store.learning_set(1, "active", 4).unwrap_err().code(),
            "operation_state",
            "an observed one is not validated"
        );
        assert_eq!(see("local", "op-2", 5), "proposed");
        let mine = store.learnings(Some("local")).unwrap();
        assert_eq!(
            (mine.len(), &mine[0]["operations"], &mine[0]["evidence"]),
            (1, &json!(2), &json!(["op-1", "op-2"]))
        );
        assert_eq!(store.learnings(None).unwrap().len(), 2);
        assert_eq!(
            store.learning_set(1, "active", 6).unwrap()["state"],
            "active"
        );
        assert_eq!(
            store.learning_active("local", 5).unwrap(),
            [(1, "Inspect first.".to_owned())]
        );
        assert!(store.learning_active("peer:x", 5).unwrap().is_empty());
        assert_eq!(
            see("local", "op-3", 7),
            "active",
            "seen again: it stays what the person made it"
        );
        assert_eq!(
            store.learning_set(1, "rejected", 8).unwrap_err().code(),
            "operation_state"
        );
        assert_eq!(
            store.learning_set(1, "revoked", 9).unwrap()["state"],
            "revoked"
        );
        assert!(store.learning_active("local", 5).unwrap().is_empty());
        assert_eq!(
            see("local", "op-4", 10),
            "revoked",
            "a revoked one is not proposed again"
        );
        assert_eq!(
            store.learning_set(77, "active", 11).unwrap_err().code(),
            "operation_unknown"
        );
    }

    #[test]
    fn a_note_about_an_application_keeps_the_version_it_was_written_for_until_its_owner_confirms_another()
     {
        let store = Store::in_memory();
        let add = |id: &str, owner: &str, now: i64| {
            store.app_note_add(
                id,
                "notepad.exe",
                Some("10.0.1"),
                Some("Microsoft"),
                "window",
                "The window's class is Notepad.",
                owner,
                "caller: x",
                now,
            )
        };
        add("n1", "local", 1).unwrap();
        add("n2", "peer:x", 2).unwrap();
        let mine = store
            .app_notes(Some("notepad.exe"), Some("local"), false)
            .unwrap();
        assert_eq!(
            (mine.len(), &mine[0]["version"], &mine[0]["checked_ms"]),
            (1, &json!("10.0.1"), &json!(1))
        );
        assert_eq!(store.app_notes(None, None, false).unwrap().len(), 2);
        assert!(
            store
                .app_notes(Some("calc.exe"), None, true)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .app_note_confirm("peer:x", "n1", Some("10.0.2"), 3)
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        store
            .app_note_confirm("local", "n1", Some("10.0.2"), 3)
            .unwrap();
        let mine = store
            .app_notes(Some("notepad.exe"), Some("local"), false)
            .unwrap();
        assert_eq!(
            (&mine[0]["version"], &mine[0]["checked_ms"]),
            (&json!("10.0.2"), &json!(3))
        );
        assert_eq!(
            store
                .app_note_revoke(Some("local"), "n2", 4)
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        store.app_note_revoke(None, "n2", 4).unwrap();
        assert_eq!(
            store.app_note_revoke(None, "n2", 5).unwrap_err().code(),
            "operation_unknown",
            "revoked once"
        );
        assert_eq!(store.app_notes(None, None, false).unwrap().len(), 1);
        assert_eq!(store.app_notes(None, None, true).unwrap().len(), 2);
    }

    #[test]
    fn an_expired_record_is_not_valid_nor_given_to_an_objective_and_stays_in_the_history() {
        let store = Store::in_memory();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        for id in ["m1", "m2", "m3"] {
            store
                .memory_add(
                    id,
                    "local",
                    "operational",
                    "Notepad",
                    id,
                    "caller: t",
                    None,
                    None,
                    now,
                )
                .unwrap();
        }
        store.memory_expires("m2", now - 60_000).unwrap();
        store.memory_expires("m3", now + 3_600_000).unwrap();
        assert_eq!(
            store.memory_expires("nope", now).unwrap_err().code(),
            "operation_unknown"
        );
        let ids = |rows: Vec<Value>| {
            let mut ids: Vec<String> = rows
                .iter()
                .map(|r| r["memory_id"].as_str().unwrap().to_owned())
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(
            ids(store.memory_list(Some("local"), None, None, false).unwrap()),
            ["m1", "m3"]
        );
        assert_eq!(
            ids(store.memory_for("local", "open notepad", 5).unwrap()),
            ["m1", "m3"]
        );
        let all = store.memory_list(Some("local"), None, None, true).unwrap();
        assert_eq!(ids(all.clone()), ["m1", "m2", "m3"]);
        let m2 = all.iter().find(|r| r["memory_id"] == "m2").unwrap();
        assert_eq!(m2["expires_ms"], now - 60_000);
        assert!(all.iter().find(|r| r["memory_id"] == "m1").unwrap()["expires_ms"].is_null());
    }

    #[test]
    fn memory_is_searched_by_words_in_any_order_and_case_in_the_subject_or_the_text() {
        let store = Store::in_memory();
        let add = |id: &str, subject: &str, text: &str| {
            store
                .memory_add(
                    id,
                    "local",
                    "operational",
                    subject,
                    text,
                    "caller: t",
                    None,
                    None,
                    1,
                )
                .unwrap()
        };
        add("m1", "Printer", "The printer on floor 2 is out of order.");
        add("m2", "Scanner", "On floor 3; 100% of the trays work.");
        let found = |query: &str| {
            let mut ids: Vec<String> = store
                .memory_list(Some("local"), None, Some(query), false)
                .unwrap()
                .iter()
                .map(|r| r["memory_id"].as_str().unwrap().to_owned())
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(
            found("floor PRINTER"),
            ["m1"],
            "words in another order and case"
        );
        assert_eq!(found("floor"), ["m1", "m2"]);
        assert_eq!(
            found("scanner trays"),
            ["m2"],
            "one word in the subject, one in the text"
        );
        assert_eq!(
            found("printer trays"),
            Vec::<String>::new(),
            "every word must be there"
        );
        assert_eq!(
            found("100%"),
            ["m2"],
            "a percent sign is a character, not a wildcard"
        );
        assert_eq!(found("  "), ["m1", "m2"], "no word: everything");
    }

    #[test]
    fn memory_keeps_its_owner_its_origin_and_its_history_and_gives_an_objective_what_it_names() {
        let store = Store::in_memory();
        let add =
            |id: &str, owner: &str, subject: &str, text: &str, replaces: Option<&str>, now: i64| {
                store.memory_add(
                    id,
                    owner,
                    "application",
                    subject,
                    text,
                    "caller: editor",
                    Some("operation op-1"),
                    replaces,
                    now,
                )
            };
        assert_eq!(
            add(
                "m1",
                "local",
                "Notepad",
                "The save dialog opens with Ctrl+S.",
                None,
                10
            )
            .unwrap(),
            1
        );
        add(
            "m2",
            "local",
            "Calculator",
            "Standard mode is the first of the menu.",
            None,
            20,
        )
        .unwrap();
        add("m3", "peer:x", "Notepad", "Another owner's.", None, 30).unwrap();
        // A correction: the old record is revoked and the new one is version 2.
        assert_eq!(
            add(
                "m4",
                "local",
                "Notepad",
                "The save dialog opens with Ctrl+S; Save As with Ctrl+Shift+S.",
                Some("m1"),
                40
            )
            .unwrap(),
            2
        );
        assert_eq!(
            add("m5", "local", "Notepad", "x", Some("m1"), 50)
                .unwrap_err()
                .code(),
            "operation_state",
            "a revoked record is not corrected again"
        );
        assert_eq!(
            add("m6", "local", "Notepad", "x", Some("m3"), 50)
                .unwrap_err()
                .code(),
            "operation_unknown",
            "nor another owner's"
        );
        let ids = |rows: Vec<Value>| {
            rows.iter()
                .map(|r| r["memory_id"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            ids(store.memory_list(Some("local"), None, None, false).unwrap()),
            ["m4", "m2"]
        );
        assert_eq!(
            ids(store.memory_list(Some("local"), None, None, true).unwrap()),
            ["m4", "m2", "m1"]
        );
        assert_eq!(
            ids(store
                .memory_list(Some("local"), None, Some("ctrl+shift"), false)
                .unwrap()),
            ["m4"]
        );
        assert_eq!(
            ids(store
                .memory_list(Some("local"), Some("preference"), None, false)
                .unwrap()),
            Vec::<String>::new()
        );
        assert_eq!(
            ids(store.memory_list(None, None, Some("100%"), true).unwrap()),
            Vec::<String>::new(),
            "a % is a character, not a wildcard"
        );
        assert_eq!(
            store.memory_list(None, None, None, true).unwrap().len(),
            4,
            "the person sees every owner's"
        );
        let given = store
            .memory_for("local", "In Notepad, save the file as report.txt", 5)
            .unwrap();
        assert_eq!(ids(given.clone()), ["m4"]);
        assert_eq!(
            (
                &given[0]["version"],
                &given[0]["origin"],
                &given[0]["evidence"]
            ),
            (
                &json!(2),
                &json!("caller: editor"),
                &json!("operation op-1")
            )
        );
        assert_eq!(
            store
                .memory_list(Some("local"), None, Some("Ctrl+Shift"), false)
                .unwrap()[0]["uses"],
            1
        );
        assert!(
            store
                .memory_for("local", "Close the window", 5)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            store
                .memory_revoke(Some("peer:x"), "m2", 60)
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        store.memory_revoke(Some("local"), "m2", 60).unwrap();
        assert_eq!(
            store.memory_revoke(None, "m2", 61).unwrap_err().code(),
            "operation_state"
        );
        assert!(
            store
                .memory_for("local", "Open Calculator", 5)
                .unwrap()
                .is_empty(),
            "a revoked record is not given"
        );
        store.memory_delete("m3").unwrap();
        assert_eq!(
            store.memory_delete("m3").unwrap_err().code(),
            "operation_unknown"
        );
    }

    #[test]
    fn an_approval_is_asked_once_decided_by_the_person_and_admits_one_call_within_its_time() {
        let store = Store::in_memory();
        assert_eq!(
            store.approval_use("local", "mouse_click", None, 0).unwrap(),
            None,
            "nothing was approved"
        );
        let id = store
            .approval_ask("a1", "local", "mouse_click", None, "privileged", 1, 1_000)
            .unwrap();
        assert_eq!(id, "a1");
        assert_eq!(
            store
                .approval_ask("a2", "local", "mouse_click", None, "privileged", 1, 2_000)
                .unwrap(),
            "a1",
            "the same request waits"
        );
        assert_eq!(
            store
                .approval_ask("a3", "peer:x", "mouse_click", None, "privileged", 1, 2_000)
                .unwrap(),
            "a3",
            "another caller asks for itself"
        );
        assert_eq!(
            store
                .approval_use("local", "mouse_click", None, 3_000)
                .unwrap(),
            None,
            "asked is not approved"
        );
        assert_eq!(
            store.approval_decide("a1", true, 4_000).unwrap()["state"],
            "approved"
        );
        assert_eq!(
            store
                .approval_decide("a1", false, 5_000)
                .unwrap_err()
                .code(),
            "operation_state"
        );
        assert_eq!(
            store
                .approval_use("peer:x", "mouse_click", None, 5_000)
                .unwrap(),
            None,
            "it is the caller's own"
        );
        assert_eq!(
            store
                .approval_use("local", "windows_close", None, 5_000)
                .unwrap(),
            None,
            "and for that tool only"
        );
        assert_eq!(
            store
                .approval_use("local", "mouse_click", None, 5_000)
                .unwrap()
                .as_deref(),
            Some("a1")
        );
        assert_eq!(
            store
                .approval_use("local", "mouse_click", None, 5_001)
                .unwrap(),
            None,
            "one approval, one call"
        );
        assert_eq!(
            store.approval_decide("a3", false, 6_000).unwrap()["state"],
            "denied"
        );
        assert_eq!(
            store
                .approval_use("peer:x", "mouse_click", None, 6_001)
                .unwrap(),
            None
        );
        assert_eq!(
            store.approval_decide("nope", true, 0).unwrap_err().code(),
            "operation_unknown"
        );
        // An approval not used in time, and a request not answered in time.
        store
            .approval_ask(
                "b1",
                "local",
                "windows_close",
                None,
                "irreversible",
                3,
                10_000,
            )
            .unwrap();
        store.approval_decide("b1", true, 11_000).unwrap();
        assert_eq!(
            store
                .approval_use("local", "windows_close", None, 11_000 + USE_MS + 1)
                .unwrap(),
            None
        );
        store
            .approval_ask(
                "c1",
                "local",
                "clipboard_read",
                None,
                "privileged",
                1,
                20_000,
            )
            .unwrap();
        assert_eq!(
            store
                .approval_decide("c1", true, 20_000 + ASK_MS + 1)
                .unwrap_err()
                .to_string(),
            "an operation that is expired cannot become approved"
        );
        let states: Vec<String> = store
            .approvals(20_000 + ASK_MS + 1)
            .unwrap()
            .iter()
            .map(|a| {
                format!(
                    "{}:{}",
                    a["approval_id"].as_str().unwrap(),
                    a["state"].as_str().unwrap()
                )
            })
            .collect();
        assert_eq!(states, ["c1:expired", "b1:expired", "a3:denied", "a1:used"]);
    }

    #[test]
    fn an_approval_is_bound_to_the_exact_payload_digest_without_storing_the_payload() {
        let store = Store::in_memory();
        store
            .approval_ask(
                "payload1",
                "local",
                "keyboard_type_text",
                Some("sha256-original"),
                "privileged",
                1,
                1_000,
            )
            .unwrap();
        assert_eq!(
            store
                .approval_ask(
                    "payload2",
                    "local",
                    "keyboard_type_text",
                    Some("sha256-changed"),
                    "privileged",
                    1,
                    1_001,
                )
                .unwrap(),
            "payload2",
            "a different payload has a separate approval request"
        );
        store.approval_decide("payload1", true, 2_000).unwrap();
        assert_eq!(
            store
                .approval_use("local", "keyboard_type_text", Some("sha256-changed"), 3_000,)
                .unwrap(),
            None,
            "an approved payload cannot admit changed text"
        );
        assert_eq!(
            store
                .approval_use(
                    "local",
                    "keyboard_type_text",
                    Some("sha256-original"),
                    3_001,
                )
                .unwrap()
                .as_deref(),
            Some("payload1")
        );
        let rows = store.approvals(3_001).unwrap();
        assert_eq!(rows[1]["payload_sha256"], "sha256-original");
        assert!(rows[1].get("text").is_none());
    }

    #[test]
    fn usage_adds_the_reports_of_one_owner_since_a_time_and_counts_an_unended_operation_as_zero() {
        let store = Store::in_memory();
        let report = |calls: u32, read: u32, written: u32| json!({"usage": {"model_calls": calls, "input_tokens": read, "output_tokens": written, "model_ms": 30}, "numbers": {"tool_calls": 4, "recovered": 1}, "elapsed_ms": 40});
        for (id, owner, used) in [
            ("a", "local", Some((2, 100, 10))),
            ("b", "local", Some((1, 50, 5))),
            ("c", "peer:x", Some((9, 900, 90))),
            ("d", "local", None),
        ] {
            store.begin(id, owner, "an objective").unwrap();
            if let Some((calls, read, written)) = used {
                store
                    .finish(id, "completed", "done", &report(calls, read, written))
                    .unwrap();
            }
        }
        assert_eq!(
            store.usage("local", 0).unwrap(),
            json!({"operations": 3, "model_calls": 3, "input_tokens": 150, "output_tokens": 15, "tool_calls": 8, "recovered": 2, "model_ms": 60, "elapsed_ms": 80, "completed": 2})
        );
        assert_eq!(store.usage("peer:x", 0).unwrap()["input_tokens"], 900);
        assert_eq!(store.usage("local", i64::MAX).unwrap()["operations"], 0);
        assert_eq!(store.usage("local", i64::MAX).unwrap()["tool_calls"], 0);
    }

    #[test]
    fn usage_sums_the_cost_of_the_operations_that_recorded_one() {
        let store = Store::in_memory();
        for (id, cost) in [("a", Some(700)), ("b", None), ("c", Some(5))] {
            store.begin(id, "local", "an objective").unwrap();
            let mut report = json!({ "usage": { "model_calls": 1 } });
            if let Some(micros) = cost {
                report["usage"]["cost"] = json!({ "micros": micros, "currency": "USD" });
            }
            store.finish(id, "completed", "done", &report).unwrap();
        }
        let usage = store.usage("local", 0).unwrap();
        assert_eq!(
            (
                &usage["operations"],
                &usage["cost_micros"],
                &usage["priced_operations"]
            ),
            (&json!(3), &json!(705), &json!(2))
        );
        assert!(
            store
                .usage("other", 0)
                .unwrap()
                .get("cost_micros")
                .is_none()
        );
    }

    #[test]
    fn an_active_learning_counts_the_objectives_it_was_given_to_and_those_that_completed() {
        let store = Store::in_memory();
        store
            .learning_observe(
                "local",
                "k",
                "press Save, then check the title",
                "op1",
                2,
                1,
            )
            .unwrap();
        store
            .learning_observe(
                "local",
                "k",
                "press Save, then check the title",
                "op2",
                2,
                2,
            )
            .unwrap();
        let id = store.learnings(Some("local")).unwrap()[0]["learning_id"]
            .as_i64()
            .unwrap();
        store.learning_set(id, "active", 3).unwrap();
        store.learning_given(&[id], true).unwrap();
        store.learning_given(&[id], false).unwrap();
        store.learning_given(&[id, 999], true).unwrap();
        let row = &store.learnings(Some("local")).unwrap()[0];
        assert_eq!(
            (&row["given"], &row["given_completed"], &row["state"]),
            (&json!(3), &json!(2), &json!("active"))
        );
    }

    #[test]
    fn a_job_that_waits_is_looked_at_again_later_and_uses_no_run() {
        let store = Store::in_memory();
        store
            .job_add(
                "w1",
                "local",
                "x",
                &json!({ "when_file": "C:/nowhere/ready.txt" }),
                1_000,
                None,
                1,
                0,
            )
            .unwrap();
        store
            .job_add("j2", "local", "y", &json!({}), 2_000, None, 1, 0)
            .unwrap();
        assert_eq!(store.job_due(5_000).unwrap().unwrap().id, "w1");
        store.job_wait("w1", 10_000).unwrap();
        // The job that waits lets the next one through, and is due again at its new time with its run.
        assert_eq!(store.job_due(5_000).unwrap().unwrap().id, "j2");
        store.job_began("j2", 5_000).unwrap();
        store.job_ended("j2", None, "done").unwrap();
        assert_eq!(store.job_due(9_999).unwrap(), None);
        let again = store.job_due(10_000).unwrap().unwrap();
        assert_eq!(
            (again.id.as_str(), &again.arguments["when_file"]),
            ("w1", &json!("C:/nowhere/ready.txt"))
        );
    }

    #[test]
    fn program_jobs_run_beside_one_objective_job_up_to_the_limit() {
        let store = Store::in_memory();
        let add = |id: &str, program: bool, at: i64| {
            let arguments = if program {
                json!({ "program": "tool.exe" })
            } else {
                json!({})
            };
            store
                .job_add(id, "local", "x", &arguments, at, None, 1, 0)
                .unwrap();
        };
        add("o1", false, 1);
        add("p1", true, 2);
        add("p2", true, 3);
        add("p3", true, 4);
        add("o2", false, 5);
        let next = |programs: i64| {
            store
                .job_due_beside(100, programs)
                .unwrap()
                .map(|due| due.id)
        };
        // As before: one run of any kind.
        assert_eq!(next(0).as_deref(), Some("o1"));
        store.job_began("o1", 100).unwrap();
        assert_eq!(next(0), None);
        // Two programs beside the objective that runs; the second objective waits for the first.
        assert_eq!(next(2).as_deref(), Some("p1"));
        store.job_began("p1", 100).unwrap();
        assert_eq!(next(2).as_deref(), Some("p2"));
        store.job_began("p2", 100).unwrap();
        assert_eq!(next(2), None, "p3 has no place and o2 waits for o1");
        store.job_ended("o1", None, "done").unwrap();
        assert_eq!(next(2).as_deref(), Some("o2"));
        store.job_ended("p1", None, "ok").unwrap();
        assert_eq!(next(2).as_deref(), Some("p3"));
        // A limit past 8 is 8, and a running job is never due again.
        assert_eq!(next(99).as_deref(), Some("p3"));
    }

    #[test]
    fn a_memory_search_puts_first_the_records_whose_subject_holds_the_words() {
        let store = Store::in_memory();
        let add = |id: &str, subject: &str, text: &str| {
            store
                .memory_add(
                    id, "local", "semantic", subject, text, "test", None, None, 1,
                )
                .unwrap()
        };
        add(
            "m1",
            "notepad",
            "the save dialog of the editor opens with ctrl+s",
        );
        add("m2", "save dialog", "it has a file name field");
        add("m3", "editor save dialog", "the default button is Save");
        let ids = |query: &str| -> Vec<String> {
            store
                .memory_list(Some("local"), None, Some(query), false)
                .unwrap()
                .iter()
                .map(|r| r["memory_id"].as_str().unwrap().to_owned())
                .collect()
        };
        // Three words in the subject, then two, then none (it only mentions them).
        assert_eq!(ids("save dialog"), ["m3", "m2", "m1"]);
        assert_eq!(ids("editor save dialog"), ["m3", "m1"]);
        assert_eq!(ids("notepad"), ["m1"]);
    }

    #[test]
    fn the_run_that_followed_is_kept_in_the_first_operations_report() {
        let store = Store::in_memory();
        store.begin("first", "local", "an objective").unwrap();
        // An operation that has not ended has no report to add to.
        assert!(
            store
                .then("first", &json!({ "status": "completed" }))
                .is_err()
        );
        store
            .finish(
                "first",
                "completed",
                "done",
                &json!({ "summary": "{}", "usage": { "model_calls": 1 } }),
            )
            .unwrap();
        store
            .then(
                "first",
                &json!({ "status": "failed", "code": "input_contract", "operation_id": "second" }),
            )
            .unwrap();
        let read = store.get("local", "first").unwrap();
        assert_eq!(
            (&read["state"], &read["code"]),
            (&json!("completed"), &json!("done"))
        );
        assert_eq!(
            read["report"]["then"],
            json!({ "status": "failed", "code": "input_contract", "operation_id": "second" })
        );
        assert_eq!(read["report"]["usage"]["model_calls"], 1);
        assert!(store.then("no such", &json!({})).is_err());
    }

    #[test]
    fn an_operation_keeps_its_steps_in_order_and_its_report() {
        let store = Store::in_memory();
        store.begin("op1", "local", "write Motus").expect("begin");
        store
            .step(
                "op1",
                0,
                &json!({ "tool": "windows_inspect", "code": "ok" }),
            )
            .expect("step");
        store
            .step("op1", 1, &json!({ "tool": "finish", "code": "done" }))
            .expect("step");
        store
            .finish("op1", COMPLETED, "done", &json!({ "status": "completed" }))
            .expect("finish");
        let read = store.get("local", "op1").expect("get");
        assert_eq!(read["state"], "completed");
        assert_eq!(read["code"], "done");
        assert_eq!(read["steps"].as_array().expect("steps").len(), 2);
        assert_eq!(read["steps"][1]["step"]["tool"], "finish");
        assert_eq!(read["report"]["status"], "completed");
        assert_eq!(store.recent("local", 5).expect("recent").len(), 1);
    }

    #[test]
    fn a_summary_reads_every_owner_from_a_start_and_no_objective() {
        let store = Store::in_memory();
        store
            .begin("op1", "local", "open the notes")
            .expect("begin");
        store
            .finish("op1", COMPLETED, "done", &json!({ "elapsed_ms": 1200 }))
            .expect("finish");
        store
            .begin("op2", "peer:abc", "read the page")
            .expect("begin");
        let all = store.summaries(0).expect("summaries");
        assert_eq!(all.len(), 2);
        assert_eq!(all[0]["state"], "completed");
        assert_eq!(all[0]["code"], "done");
        assert_eq!(all[0]["report"]["elapsed_ms"], 1200);
        assert_eq!(all[1]["state"], "running");
        assert!(all[1]["code"].is_null() && all[1]["report"].is_null());
        // Numbers and codes only: no objective, no owner, no id.
        for one in &all {
            let keys: Vec<&String> = one.as_object().expect("object").keys().collect();
            assert_eq!(keys, ["code", "created_ms", "report", "state"], "{one}");
        }
        // A start after both began leaves none; the instant itself is counted.
        let begun = all[1]["created_ms"].as_i64().expect("created");
        assert!(!store.summaries(begun).expect("summaries").is_empty());
        assert!(store.summaries(begun + 1).expect("summaries").is_empty());
    }

    #[test]
    fn a_database_of_another_version_is_still_counted_and_not_changed() {
        let dir = std::env::temp_dir().join(format!("motus-count-{}", crate::desktop::new_id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("operations.sqlite");
        {
            let (store, _) = Store::open(&path).expect("open");
            store
                .begin("op1", "local", "open the notes")
                .expect("begin");
            // As a later Motus would leave it.
            store
                .db()
                .execute_batch("PRAGMA user_version = 99")
                .expect("version");
        }
        assert!(matches!(
            Store::open_beside(&path),
            Err(StoreError::Newer { found: 99 })
        ));
        let store = Store::open_to_count(&path).expect("read-only");
        assert_eq!(store.summaries(0).expect("summaries").len(), 1);
        // Read-only: nothing can be begun through it.
        assert!(store.begin("op2", "local", "x").is_err());
    }

    #[test]
    fn only_a_running_operation_changes_and_only_to_an_end() {
        assert!(may(RUNNING, COMPLETED) && may(RUNNING, FAILED) && may(RUNNING, INTERRUPTED));
        assert!(!may(COMPLETED, FAILED) && !may(RUNNING, RUNNING) && !may(FAILED, RUNNING));
        let store = Store::in_memory();
        store.begin("op1", "local", "x").expect("begin");
        store
            .finish("op1", FAILED, "step_limit", &json!({}))
            .expect("finish");
        let again = store
            .finish("op1", COMPLETED, "done", &json!({}))
            .unwrap_err();
        assert_eq!(again.code(), "operation_state");
        assert_eq!(
            store.step("op1", 0, &json!({})).unwrap_err().code(),
            "operation_state"
        );
        assert_eq!(
            store.step("nope", 0, &json!({})).unwrap_err().code(),
            "operation_unknown"
        );
        assert_eq!(
            store
                .finish("nope", FAILED, "x", &json!({}))
                .unwrap_err()
                .code(),
            "operation_unknown"
        );
        // The same id twice is refused by the database.
        assert_eq!(
            store.begin("op1", "local", "x").unwrap_err().code(),
            "operations_store_failed"
        );
    }

    #[test]
    fn one_owner_does_not_see_the_operations_of_another() {
        let store = Store::in_memory();
        store.begin("op1", "local", "x").expect("begin");
        assert_eq!(
            store.get("peer:abc", "op1").unwrap_err().code(),
            "operation_unknown"
        );
        assert!(store.recent("peer:abc", 5).expect("recent").is_empty());
    }

    #[test]
    fn an_operation_left_running_by_a_dead_process_is_interrupted_with_its_steps_kept() {
        let dir = std::env::temp_dir().join(format!("motus-ops-{}", crate::desktop::new_id()));
        let path = dir.join("operations.sqlite");
        {
            let (store, cut) = Store::open(&path).expect("open");
            assert_eq!(cut, 0);
            store.begin("op1", "local", "x").expect("begin");
            store
                .step("op1", 0, &json!({ "tool": "windows_inspect" }))
                .expect("step");
            // The process ends here: no finish.
        }
        let (store, cut) = Store::open(&path).expect("open again");
        assert_eq!(cut, 1);
        let read = store.get("local", "op1").expect("get");
        assert_eq!(read["state"], "interrupted");
        assert_eq!(read["code"], "interrupted_by_restart");
        assert_eq!(read["steps"].as_array().expect("steps").len(), 1);
        // Opening a third time changes nothing more.
        drop(store);
        assert_eq!(Store::open(&path).expect("third").1, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// BUG-339: a build that was never merged moved the real store to 19; no operation was kept or
    /// read after that.
    #[test]
    fn a_store_of_schemas_16_to_19_keeps_and_reads_operations_and_stays_at_its_version() {
        for version in 16..=19 {
            let dir = std::env::temp_dir().join(format!("motus-ops-{}", crate::desktop::new_id()));
            let path = dir.join("operations.sqlite");
            {
                let (store, _) = Store::open(&path).expect("open");
                store.begin("old", "local", "x").expect("begin");
                store
                    .db()
                    .execute_batch(&format!(
                        "CREATE TABLE vision_evaluations (id TEXT PRIMARY KEY);
                         PRAGMA user_version = {version};"
                    ))
                    .expect("as that build left it");
            }
            let (store, _) = Store::open(&path).expect("opened as it is");
            store.begin("new", "local", "y").expect("kept again");
            drop(store);
            let beside = Store::open_beside(&path).expect("read beside");
            assert_eq!(beside.recent("local", 5).expect("recent").len(), 2);
            let found: i64 = beside
                .db()
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .expect("version");
            assert_eq!(found, version);
            drop(beside);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_database_of_a_newer_motus_is_refused_and_not_touched() {
        let db = Connection::open_in_memory().expect("sqlite");
        db.execute_batch("PRAGMA user_version = 20")
            .expect("pragma");
        let refused = Store::prepare(db).err().expect("refused");
        assert_eq!(refused.code(), "operations_store_newer");
    }
}
