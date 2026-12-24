//! The turn of the desktop: one caller at a time holds it, the others wait in line in the order
//! they came (an urgent objective ahead of the rest, BUG-203), and while someone holds it every other caller's desktop tools are refused `desktop_busy`.
//!
//! The holder is a caller's identity ([`crate::Caller::rate_key`]): `local:stdio:<pid>` for a
//! `motus mcp stdio` process on the control pipe, `peer:<name>` for a peer. An HTTP request is
//! its own identity (the server is stateless), so an HTTP caller cannot hold a turn; it is
//! refused while someone else does and allowed when nobody does.
//!
//! Time is passed in ([`Now`]), so the lease, its renewal and its expiry are tested without
//! waiting. A turn ends when its holder releases it, after five minutes without a request from
//! the holder, when the holder is a `motus mcp stdio` process that ended (its place in the queue
//! too), when the person sets the emergency stop, and when the holder is a peer that was
//! stopped.

#![cfg_attr(
    not(feature = "server"),
    allow(dead_code, reason = "used by the tool dispatch of the MCP server")
)]

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::Caller;

/// A turn ends after this long without a request from its holder.
pub const IDLE_MS: u64 = 5 * 60 * 1000;
/// `desktop_acquire` answers `waiting` after this long without the turn.
pub const WAIT_LIMIT_MS: u64 = 120_000;
/// The most characters of a label.
pub const LABEL_MAX: usize = 48;

/// Whether the process behind a caller identity has ended.
pub type Gone = dyn Fn(&str) -> bool + Send + Sync;

/// The process id of a `motus mcp stdio` caller (`local:stdio:<pid>`); `None` for every other
/// identity, which no process check can end.
pub fn stdio_pid(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("local:stdio:")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// The identity of an application's job in the turn table (M-80): a turn that several objectives
/// run inside, one after another, and that ends when the application says so. `None` for a name
/// that is not one Motus gave (1 to 64 letters and digits).
pub fn job_identity(job: &str) -> Option<String> {
    let known =
        !job.is_empty() && job.len() <= 64 && job.bytes().all(|b| b.is_ascii_alphanumeric());
    known.then(|| format!("job:{job}"))
}

/// The two clocks of one moment: the monotonic tick (lease expiry) and the wall clock (what is
/// shown to people).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub tick_ms: u64,
    pub unix_ms: u64,
}

impl Now {
    pub fn real() -> Self {
        Self {
            tick_ms: win32::tick_ms(),
            unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0)),
        }
    }
}

/// A label as other callers see it: control and invisible characters removed, at most
/// [`LABEL_MAX`] characters, `unnamed` when nothing is left.
pub fn clean_label(raw: &str) -> String {
    let kept: String = raw
        .chars()
        .filter(|c| !c.is_control() && !invisible(*c))
        .take(LABEL_MAX + 64)
        .collect();
    let trimmed: String = kept.trim().chars().take(LABEL_MAX).collect();
    let trimmed = trimmed.trim().to_owned();
    if trimmed.is_empty() {
        "unnamed".into()
    } else {
        trimmed
    }
}

fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// Whether this caller can hold a turn: an HTTP session cannot (each request is a new identity).
pub fn can_hold(caller: &Caller) -> bool {
    !matches!(caller, Caller::Local { session, .. } if session.starts_with("http:"))
}

/// The tools that only read: never refused for a turn someone else holds, and not touching the
/// desktop. Every other tool counts as touching it, so a tool added later is held back by
/// default.
const READING: [&str; 8] = [
    "status",
    "actions_status",
    "actions_history",
    "desktop_queue",
    "desktop_acquire",
    "desktop_release",
    "windows_list",
    "wait",
];

/// Whether the tool touches the desktop (an action, a capture, `wait_change`, a window act).
pub fn touches_desktop(tool: &str) -> bool {
    // The motus_* tools act on Motus, not on the desktop: an objective they start waits in
    // line for the turn itself before its agent acts (BUG-159). Refused at the door, a second
    // objective failed desktop_busy at once instead of waiting (rc.22, 2026-12-14).
    !READING.contains(&tool) && !tool.starts_with("motus_")
}

/// What the gate says about one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Another caller holds the turn; its label.
    Busy {
        label: String,
    },
}

/// What the gate needs of the holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub id: String,
    pub label: String,
}

/// The gate as a pure decision: a call is refused only when the tool touches the desktop, a
/// holder exists, and the caller is not the holder.
pub fn gate(tool: &str, who: &str, holder: Option<&Holder>) -> Verdict {
    match holder {
        Some(h) if touches_desktop(tool) && h.id != who => Verdict::Busy {
            label: h.label.clone(),
        },
        _ => Verdict::Allow,
    }
}

/// The text of the refusal.
pub fn busy_detail(label: &str) -> String {
    format!(
        "the desktop's turn is held by '{label}'; call desktop_acquire to wait for your turn, \
         and desktop_release when you are done"
    )
}

/// What a holder was given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub lease_id: String,
    pub label: String,
    pub ticket: u64,
}

/// What `try_take` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Take {
    Granted(Grant),
    /// Queued behind others: the ticket and the place (1 is next).
    Waiting {
        ticket: u64,
        position: usize,
    },
}

struct Owner {
    id: String,
    lease_id: String,
    label: String,
    ticket: u64,
    since_unix_ms: u64,
    last_seen_ms: u64,
}

struct Waiter {
    id: String,
    label: String,
    ticket: u64,
    urgent: bool,
}

#[derive(Default)]
struct State {
    owner: Option<Owner>,
    waiting: VecDeque<Waiter>,
    next_ticket: u64,
}

impl State {
    /// Ends the turn of an owner silent for `idle_ms` or whose process is `gone`, and takes the
    /// callers whose process is gone out of the queue; whether anything changed.
    fn expire(&mut self, now: Now, idle_ms: u64, gone: &Gone) -> bool {
        let ended = self
            .owner
            .as_ref()
            .is_some_and(|o| now.tick_ms.saturating_sub(o.last_seen_ms) >= idle_ms || gone(&o.id));
        if ended {
            self.owner = None;
        }
        let before = self.waiting.len();
        self.waiting.retain(|w| !gone(&w.id));
        ended || self.waiting.len() != before
    }
}

/// The turn and its queue.
pub struct Turns {
    state: Mutex<State>,
    changed: Notify,
    idle_ms: u64,
    gone: Arc<Gone>,
}

impl Turns {
    /// A table that never ends a turn for an ended process: for tests.
    #[cfg(test)]
    pub fn new() -> Arc<Self> {
        Self::with_idle(IDLE_MS)
    }

    #[cfg(test)]
    pub fn with_idle(idle_ms: u64) -> Arc<Self> {
        Self::watching(idle_ms, Arc::new(|_: &str| false))
    }

    /// A turn table that asks `gone` whether a caller's process ended: such a holder's turn and
    /// such a waiter's place end at the next look, not after `idle_ms` (BUG-047).
    pub fn watching(idle_ms: u64, gone: Arc<Gone>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            changed: Notify::new(),
            idle_ms,
            gone,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        // A poisoned lock only means a panic elsewhere; the queue itself is plain data.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Joins the queue (or renews the turn when `id` holds it) and takes the turn when nobody
    /// holds it and `id` is first. Repeated calls keep one place.
    #[cfg(test)]
    pub fn try_take(&self, id: &str, label: &str, now: Now) -> Take {
        self.try_take_as(id, label, false, now)
    }

    /// `try_take`, said urgent or not. An urgent caller joins behind the urgent ones already in
    /// line and ahead of every other; it never ends the turn in progress (BUG-203).
    pub fn try_take_as(&self, id: &str, label: &str, urgent: bool, now: Now) -> Take {
        let label = clean_label(label);
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let take = if let Some(owner) = state.owner.as_mut().filter(|o| o.id == id) {
            owner.last_seen_ms = now.tick_ms;
            owner.label = label;
            Take::Granted(Grant {
                lease_id: owner.lease_id.clone(),
                label: owner.label.clone(),
                ticket: owner.ticket,
            })
        } else {
            if let Some(waiter) = state.waiting.iter_mut().find(|w| w.id == id) {
                waiter.label = label.clone();
            } else {
                state.next_ticket = state.next_ticket.wrapping_add(1).max(1);
                let ticket = state.next_ticket;
                let at = if urgent {
                    state.waiting.iter().take_while(|w| w.urgent).count()
                } else {
                    state.waiting.len()
                };
                state.waiting.insert(
                    at,
                    Waiter {
                        id: id.to_owned(),
                        label: label.clone(),
                        ticket,
                        urgent,
                    },
                );
            }
            let at_front = state.waiting.front().is_some_and(|w| w.id == id);
            if state.owner.is_none() && at_front {
                let waiter = state.waiting.pop_front();
                match waiter {
                    Some(w) => {
                        let owner = Owner {
                            id: w.id,
                            lease_id: crate::desktop::new_id(),
                            label: w.label,
                            ticket: w.ticket,
                            since_unix_ms: now.unix_ms,
                            last_seen_ms: now.tick_ms,
                        };
                        let grant = Grant {
                            lease_id: owner.lease_id.clone(),
                            label: owner.label.clone(),
                            ticket: owner.ticket,
                        };
                        state.owner = Some(owner);
                        Take::Granted(grant)
                    }
                    None => Take::Waiting {
                        ticket: 0,
                        position: 0,
                    },
                }
            } else {
                let at = state.waiting.iter().position(|w| w.id == id);
                Take::Waiting {
                    ticket: at.map_or(0, |i| state.waiting[i].ticket),
                    position: at.map_or(0, |i| i + 1),
                }
            }
        };
        drop(state);
        if expired || matches!(take, Take::Granted(_)) {
            self.changed.notify_waiters();
        }
        take
    }

    /// Takes `id` out of the queue (a wait that was cancelled or timed out).
    pub fn leave(&self, id: &str) {
        self.lock().waiting.retain(|w| w.id != id);
        self.changed.notify_waiters();
    }

    /// Ends `id`'s turn when `lease_id` is the one it holds; a wrong id changes nothing.
    pub fn release(&self, id: &str, lease_id: &str, now: Now) -> bool {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let mine = state
            .owner
            .as_ref()
            .is_some_and(|o| o.id == id && o.lease_id == lease_id);
        if mine {
            state.owner = None;
        }
        drop(state);
        if mine || expired {
            self.changed.notify_waiters();
        }
        mine
    }

    /// The gate for one call, under one lock: the holder's call renews the turn; another
    /// caller's desktop tool is refused.
    pub fn check(&self, tool: &str, who: &str, now: Now) -> Verdict {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let holder = state.owner.as_ref().map(|o| Holder {
            id: o.id.clone(),
            label: o.label.clone(),
        });
        let verdict = gate(tool, who, holder.as_ref());
        if let Some(owner) = state.owner.as_mut().filter(|o| o.id == who) {
            owner.last_seen_ms = now.tick_ms;
        }
        drop(state);
        if expired {
            self.changed.notify_waiters();
        }
        verdict
    }

    /// Renews `id`'s turn when `id` holds it, and says whether it does. Never joins the line and
    /// never takes a turn: for an objective inside a job, which runs only while its job holds the
    /// desktop (M-80; Codex on #405).
    pub fn renew(&self, id: &str, now: Now) -> bool {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let mine = match state.owner.as_mut().filter(|o| o.id == id) {
            Some(owner) => {
                owner.last_seen_ms = now.tick_ms;
                true
            }
            None => false,
        };
        drop(state);
        if expired {
            self.changed.notify_waiters();
        }
        mine
    }

    /// Who holds the turn now.
    pub fn holder(&self, now: Now) -> Option<Holder> {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let holder = state.owner.as_ref().map(|o| Holder {
            id: o.id.clone(),
            label: o.label.clone(),
        });
        drop(state);
        if expired {
            self.changed.notify_waiters();
        }
        holder
    }

    /// The person set the emergency stop: the turn in progress ends. Callers waiting stay in
    /// line.
    pub fn end_turn(&self) {
        self.lock().owner = None;
        self.changed.notify_waiters();
    }

    /// A peer was stopped: its turn and its place in the queue end.
    pub fn end_identity(&self, id: &str) {
        let mut state = self.lock();
        if state.owner.as_ref().is_some_and(|o| o.id == id) {
            state.owner = None;
        }
        state.waiting.retain(|w| w.id != id);
        drop(state);
        self.changed.notify_waiters();
    }

    /// The turn as `desktop_queue` and `status` show it, for the caller `who`.
    pub fn view(&self, who: &str, now: Now) -> Value {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let owns = state.owner.as_ref().is_some_and(|o| o.id == who);
        let place = state.waiting.iter().position(|w| w.id == who);
        let view = json!({
            "owns_desktop": owns,
            "ticket": if owns {
                state.owner.as_ref().map(|o| o.ticket)
            } else {
                place.map(|i| state.waiting[i].ticket)
            },
            "position": if owns { Some(0) } else { place.map(|i| i + 1) },
            "waiting": state.waiting.len(),
            "held_by": state.owner.as_ref().map(|o| json!({
                "label": o.label,
                "since_unix_ms": o.since_unix_ms,
            })),
            "queue": line(&state),
            "operator_comments": [],
        });
        drop(state);
        if expired {
            self.changed.notify_waiters();
        }
        view
    }

    /// `desktop_turn` of `status`: the holder's label and since how long, when there is one, and
    /// who waits, in order.
    pub fn summary(&self, now: Now) -> Value {
        let mut state = self.lock();
        let expired = state.expire(now, self.idle_ms, &*self.gone);
        let summary = match &state.owner {
            Some(o) => json!({
                "held_by_label": o.label,
                "held_for_ms": now.unix_ms.saturating_sub(o.since_unix_ms),
                "waiting": state.waiting.len(),
                "queue": line(&state),
            }),
            None => json!({ "waiting": state.waiting.len(), "queue": line(&state) }),
        };
        drop(state);
        if expired {
            self.changed.notify_waiters();
        }
        summary
    }
}

/// Who waits, in order: the place, the label and whether it is urgent.
fn line(state: &State) -> Vec<Value> {
    state
        .waiting
        .iter()
        .enumerate()
        .map(|(i, w)| json!({ "position": i + 1, "label": w.label, "urgent": w.urgent }))
        .collect()
}

/// How `acquire` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Acquired {
    Granted(Grant),
    /// The wait limit passed; the caller left the queue.
    TimedOut,
}

/// Takes `id` out of the queue when the wait ends without the turn, however it ends.
struct Leave<'a> {
    turns: &'a Turns,
    id: &'a str,
    armed: bool,
}

impl Drop for Leave<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.turns.leave(self.id);
        }
    }
}

/// Waits in line until `id` holds the turn, up to `limit_ms`. A call that is dropped (a client
/// that went away) leaves the queue.
pub async fn acquire(
    turns: &Turns,
    id: &str,
    label: &str,
    urgent: bool,
    limit_ms: u64,
    clock: impl Fn() -> Now,
) -> Acquired {
    let started = clock().tick_ms;
    let mut leave = Leave {
        turns,
        id,
        armed: true,
    };
    loop {
        let notified = turns.changed.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let now = clock();
        if let Take::Granted(grant) = turns.try_take_as(id, label, urgent, now) {
            leave.armed = false;
            return Acquired::Granted(grant);
        }
        if now.tick_ms.saturating_sub(started) >= limit_ms {
            return Acquired::TimedOut;
        }
        tokio::select! {
            () = &mut notified => {}
            // Never past the deadline: a short limit ends on time, not up to a second late
            // (Codex on #297).
            () = tokio::time::sleep(Duration::from_millis(
                limit_ms
                    .saturating_sub(now.tick_ms.saturating_sub(started))
                    .clamp(1, 1000),
            )) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(ms: u64) -> Now {
        Now {
            tick_ms: ms,
            unix_ms: 1_000_000 + ms,
        }
    }

    fn granted(take: Take) -> Grant {
        match take {
            Take::Granted(g) => g,
            other => panic!("expected the turn, got {other:?}"),
        }
    }

    fn holder_of(turns: &Turns, ms: u64) -> Option<String> {
        turns.holder(at(ms)).map(|h| h.id)
    }

    /// M-80: a job holds the turn across two objectives; another application waits the whole
    /// time and has the turn the moment the job is ended.
    #[test]
    fn a_job_keeps_the_turn_between_its_objectives_and_the_next_starts_when_it_leaves() {
        let turns = Turns::new();
        let job = job_identity("0a1b2c").expect("a job");
        assert_eq!(job, "job:0a1b2c");
        for wrong in ["", "a b", "a:b", "../x", &"a".repeat(65)] {
            assert_eq!(job_identity(wrong), None, "{wrong}");
        }
        // The application joins: the turn is its job's.
        let first = granted(turns.try_take(&job, "legein", at(0)));
        // Its first objective runs under the job and gives nothing back at its end; the second
        // finds the same turn.
        assert_eq!(granted(turns.try_take(&job, "legein", at(1_000))), first);
        // Another application asks meanwhile, and between the two objectives: it waits.
        assert!(matches!(
            turns.try_take("job:9z", "specs", at(2_000)),
            Take::Waiting { position: 1, .. }
        ));
        assert_eq!(granted(turns.try_take(&job, "legein", at(3_000))), first);
        assert_eq!(holder_of(&turns, 3_500).as_deref(), Some(job.as_str()));
        // The first leaves: the second has the turn at its next look.
        turns.end_identity(&job);
        let second = granted(turns.try_take("job:9z", "specs", at(4_000)));
        assert_ne!(second.lease_id, first.lease_id);
        assert_eq!(holder_of(&turns, 4_000).as_deref(), Some("job:9z"));
        // An objective of the ended job renews nothing and takes nothing; the holder's does.
        assert!(!turns.renew(&job, at(4_000)));
        assert!(turns.renew("job:9z", at(4_000)));
        assert_eq!(holder_of(&turns, 4_000).as_deref(), Some("job:9z"));
        // A job nobody uses for the idle limit ends by itself.
        assert_eq!(holder_of(&turns, 4_000 + IDLE_MS), None);
    }

    #[test]
    fn the_first_caller_takes_the_turn_and_the_next_ones_wait_in_order() {
        let turns = Turns::new();
        let a = granted(turns.try_take("a", "agent a", at(0)));
        assert_eq!(a.label, "agent a");
        assert_eq!(
            turns.try_take("b", "agent b", at(1)),
            Take::Waiting {
                ticket: 2,
                position: 1
            }
        );
        assert_eq!(
            turns.try_take("c", "agent c", at(2)),
            Take::Waiting {
                ticket: 3,
                position: 2
            }
        );
        // Asking again keeps the place; it does not queue twice.
        assert_eq!(
            turns.try_take("c", "agent c", at(3)),
            Take::Waiting {
                ticket: 3,
                position: 2
            }
        );
        assert!(turns.release("a", &a.lease_id, at(4)));
        // Only the front of the line may take it: c asking first does not jump the queue.
        assert!(matches!(
            turns.try_take("c", "agent c", at(5)),
            Take::Waiting { position: 2, .. }
        ));
        let b = granted(turns.try_take("b", "agent b", at(6)));
        assert_eq!(b.ticket, 2);
        assert_eq!(holder_of(&turns, 7).as_deref(), Some("b"));
        assert!(turns.release("b", &b.lease_id, at(8)));
        assert_eq!(granted(turns.try_take("c", "agent c", at(9))).ticket, 3);
    }

    #[test]
    fn acquiring_again_while_holding_renews_the_same_lease() {
        let turns = Turns::new();
        let first = granted(turns.try_take("a", "one", at(0)));
        let again = granted(turns.try_take("a", "two", at(200_000)));
        assert_eq!(again.lease_id, first.lease_id);
        assert_eq!(again.label, "two");
        // The renewal at 200 s pushed expiry to 500 s.
        assert_eq!(holder_of(&turns, 499_999).as_deref(), Some("a"));
        assert_eq!(holder_of(&turns, 500_000), None);
    }

    #[test]
    fn five_minutes_of_silence_end_the_turn_and_any_call_of_the_holder_counts_as_a_request() {
        let turns = Turns::new();
        granted(turns.try_take("a", "a", at(0)));
        assert_eq!(holder_of(&turns, IDLE_MS - 1).as_deref(), Some("a"));
        assert_eq!(holder_of(&turns, IDLE_MS), None);
        let turns = Turns::new();
        granted(turns.try_take("a", "a", at(0)));
        // A reading tool of the holder renews it too.
        assert_eq!(turns.check("status", "a", at(IDLE_MS - 1)), Verdict::Allow);
        assert_eq!(holder_of(&turns, 2 * IDLE_MS - 2).as_deref(), Some("a"));
        assert_eq!(holder_of(&turns, 2 * IDLE_MS - 1), None);
    }

    #[test]
    fn a_call_of_another_caller_does_not_renew_the_holders_turn() {
        let turns = Turns::new();
        granted(turns.try_take("a", "a", at(0)));
        assert!(matches!(
            turns.check("mouse_click", "b", at(IDLE_MS - 1)),
            Verdict::Busy { .. }
        ));
        assert_eq!(holder_of(&turns, IDLE_MS), None);
        // Once expired, the other caller may act.
        assert_eq!(turns.check("mouse_click", "b", at(IDLE_MS)), Verdict::Allow);
    }

    /// A table whose callers in `ended` have a process that ended.
    fn watching(ended: &'static [&'static str]) -> Arc<Turns> {
        Turns::watching(IDLE_MS, Arc::new(move |id: &str| ended.contains(&id)))
    }

    #[test]
    fn an_ended_holder_is_replaced_well_before_the_idle_limit() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let ended = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&ended);
        let turns = Turns::watching(
            IDLE_MS,
            Arc::new(move |id: &str| id == "local:stdio:10" && seen.load(Ordering::SeqCst)),
        );
        granted(turns.try_take("local:stdio:10", "specs", at(0)));
        assert!(matches!(
            turns.try_take("local:stdio:11", "specs", at(1)),
            Take::Waiting { position: 1, .. }
        ));
        // A call from the second process is refused while the first lives.
        assert!(matches!(
            turns.check("mouse_click", "local:stdio:11", at(2)),
            Verdict::Busy { .. }
        ));
        ended.store(true, Ordering::SeqCst);
        // One second later, not five minutes: the first process ended, the second is next.
        assert_eq!(holder_of(&turns, 1_000), None);
        granted(turns.try_take("local:stdio:11", "specs", at(1_001)));
        assert_eq!(holder_of(&turns, 1_002).as_deref(), Some("local:stdio:11"));
    }

    #[test]
    fn a_waiter_whose_process_ended_leaves_the_queue_and_is_never_granted() {
        let turns = watching(&["local:stdio:20"]);
        granted(turns.try_take("local:stdio:10", "a", at(0)));
        // The ended waiter joins and is taken out at the next look.
        let _ = turns.try_take("local:stdio:20", "b", at(1));
        assert!(matches!(
            turns.try_take("local:stdio:30", "c", at(2)),
            Take::Waiting { position: 1, .. }
        ));
        assert_eq!(turns.view("local:stdio:30", at(3))["waiting"], 1);
        let a = granted(turns.try_take("local:stdio:10", "a", at(4)));
        assert!(turns.release("local:stdio:10", &a.lease_id, at(5)));
        granted(turns.try_take("local:stdio:30", "c", at(6)));
    }

    #[test]
    fn only_a_stdio_identity_names_a_process() {
        assert_eq!(stdio_pid("local:stdio:4242"), Some(4242));
        assert_eq!(stdio_pid("local:stdio:4294967295"), Some(u32::MAX));
        assert_eq!(stdio_pid("local:stdio:4294967296"), None, "one past u32");
        assert_eq!(stdio_pid("local:stdio:"), None);
        assert_eq!(stdio_pid("local:stdio:+5"), None);
        assert_eq!(stdio_pid("local:stdio:-5"), None);
        assert_eq!(stdio_pid("local:stdio: 5"), None);
        assert_eq!(stdio_pid("local:http:5"), None);
        assert_eq!(stdio_pid("peer:stdio:5"), None);
        assert_eq!(stdio_pid(""), None);
    }

    #[test]
    fn a_wrong_lease_id_is_refused_and_changes_nothing() {
        let turns = Turns::new();
        let a = granted(turns.try_take("a", "a", at(0)));
        assert!(!turns.release("a", "not-the-lease", at(1)));
        assert!(
            !turns.release("b", &a.lease_id, at(1)),
            "another caller's id"
        );
        assert_eq!(holder_of(&turns, 2).as_deref(), Some("a"));
        assert!(turns.release("a", &a.lease_id, at(3)));
        assert_eq!(holder_of(&turns, 4), None);
        assert!(!turns.release("a", &a.lease_id, at(5)), "twice");
    }

    #[test]
    fn the_emergency_stop_ends_the_turn_and_a_stopped_peer_loses_its_turn_and_its_place() {
        let turns = Turns::new();
        granted(turns.try_take("a", "a", at(0)));
        turns.try_take("b", "b", at(1));
        turns.end_turn();
        assert_eq!(holder_of(&turns, 2), None);
        // b kept its place and takes the turn next.
        granted(turns.try_take("b", "b", at(3)));
        let turns = Turns::new();
        granted(turns.try_take("peer:lab", "lab", at(0)));
        turns.try_take("peer:other", "o", at(1));
        turns.end_identity("peer:lab");
        turns.end_identity("peer:other");
        assert_eq!(holder_of(&turns, 2), None);
        assert_eq!(turns.view("x", at(3))["waiting"], 0);
    }

    #[test]
    fn a_label_loses_control_and_invisible_characters_and_is_cut_to_48() {
        assert_eq!(
            clean_label("  repo\u{202E}\u{200B}-a\n\t\u{0007}b  "),
            "repo-ab"
        );
        assert_eq!(clean_label("\u{200B}\n"), "unnamed");
        assert_eq!(clean_label("").as_str(), "unnamed");
        assert_eq!(clean_label(&"x".repeat(100)).chars().count(), LABEL_MAX);
    }

    /// BUG-203: an urgent caller goes ahead of the ones waiting, behind an urgent one that came
    /// first, and the holder keeps its turn.
    #[test]
    fn an_urgent_caller_goes_ahead_of_the_others_and_never_ends_the_turn() {
        let turns = Turns::new();
        let a = granted(turns.try_take("a", "a", at(0)));
        turns.try_take("b", "b", at(1));
        turns.try_take("c", "c", at(2));
        for (id, position) in [("u1", 1), ("u2", 2)] {
            assert!(matches!(
                turns.try_take_as(id, id, true, at(3)),
                Take::Waiting { position: p, .. } if p == position
            ));
        }
        // Asking again keeps the place.
        assert!(matches!(
            turns.try_take_as("u2", "u2", true, at(4)),
            Take::Waiting { position: 2, .. }
        ));
        assert_eq!(holder_of(&turns, 5).as_deref(), Some("a"));
        assert!(turns.release("a", &a.lease_id, at(6)));
        let mut lease: Option<(&str, String)> = None;
        for id in ["u1", "u2", "b", "c"] {
            if let Some((holder, held)) = lease.take() {
                assert!(turns.release(holder, &held, at(7)));
            }
            lease = Some((id, granted(turns.try_take(id, id, at(8))).lease_id));
        }
        // With nobody waiting, an urgent caller is simply next.
        let free = Turns::new();
        granted(free.try_take_as("u", "u", true, at(0)));
    }

    #[test]
    fn the_queue_names_who_holds_and_who_waits_in_order() {
        let turns = Turns::new();
        granted(turns.try_take("a", "holder", at(10)));
        turns.try_take("b", "first", at(11));
        turns.try_take("c", "second", at(12));
        let view = turns.view("b", at(13));
        assert_eq!(view["owns_desktop"], false);
        assert_eq!(view["position"], 1);
        assert_eq!(view["waiting"], 2);
        assert_eq!(view["held_by"]["label"], "holder");
        assert_eq!(view["held_by"]["since_unix_ms"], 1_000_010);
        assert_eq!(
            view["queue"],
            json!([
                { "position": 1, "label": "first", "urgent": false },
                { "position": 2, "label": "second", "urgent": false },
            ])
        );
        assert_eq!(view["operator_comments"], json!([]));
        assert_eq!(turns.view("a", at(14))["position"], 0);
        assert_eq!(
            turns.summary(at(15)),
            json!({
                "held_by_label": "holder",
                "held_for_ms": 5,
                "waiting": 2,
                "queue": view["queue"],
            })
        );
        assert_eq!(
            Turns::new().summary(at(0)),
            json!({ "waiting": 0, "queue": [] })
        );
    }

    // --- the gate as a pure decision ---

    fn holder(id: &str, label: &str) -> Holder {
        Holder {
            id: id.into(),
            label: label.into(),
        }
    }

    #[test]
    fn the_holder_is_allowed_and_another_caller_is_refused_on_a_desktop_tool() {
        let h = holder("a", "the agent");
        for tool in [
            "mouse_click",
            "keyboard_type_text",
            "screen_capture",
            "wait_change",
            "windows_activate",
            "windows_minimize",
            "windows_set_state",
            "windows_move",
            "windows_close",
            "windows_set_topmost",
            "keyboard_hold_keys",
        ] {
            assert_eq!(gate(tool, "a", Some(&h)), Verdict::Allow, "{tool}");
            assert_eq!(
                gate(tool, "b", Some(&h)),
                Verdict::Busy {
                    label: "the agent".into()
                },
                "{tool}"
            );
        }
    }

    #[test]
    fn a_reading_tool_is_never_refused_and_nobody_holding_allows_everyone() {
        let h = holder("a", "the agent");
        for tool in READING {
            assert_eq!(gate(tool, "b", Some(&h)), Verdict::Allow, "{tool}");
        }
        assert_eq!(gate("mouse_click", "b", None), Verdict::Allow);
        assert!(busy_detail("the agent").contains("desktop_acquire"));
        assert!(busy_detail("the agent").contains("the agent"));
    }

    #[test]
    fn a_tool_nobody_listed_as_reading_is_held_back_by_default() {
        assert!(touches_desktop("some_future_tool"));
        assert!(!touches_desktop("windows_list"));
    }

    /// BUG-159 on rc.22: an objective given while another operation held the turn was refused
    /// desktop_busy at the door instead of waiting in line inside.
    #[test]
    fn an_objective_passes_the_door_and_waits_inside() {
        let h = holder("operation:a", "motus operation a");
        for tool in [
            "motus_execute",
            "motus_submit",
            "motus_cancel",
            "motus_operation",
        ] {
            assert_eq!(gate(tool, "b", Some(&h)), Verdict::Allow, "{tool}");
        }
        assert_ne!(gate("mouse_click", "b", Some(&h)), Verdict::Allow);
    }

    #[test]
    fn the_four_clipboard_tools_touch_the_desktop_and_are_held_back_for_another_turn() {
        let h = holder("a", "the agent");
        for tool in [
            "clipboard_read",
            "clipboard_copy",
            "clipboard_history",
            "clipboard_paste",
        ] {
            assert!(touches_desktop(tool), "{tool}");
            assert_eq!(
                gate(tool, "b", Some(&h)),
                Verdict::Busy {
                    label: "the agent".into()
                },
                "{tool}"
            );
            assert_eq!(gate(tool, "a", Some(&h)), Verdict::Allow, "{tool}");
        }
    }

    #[test]
    fn an_http_session_cannot_hold_a_turn_but_stdio_and_peers_can() {
        let local = |s: &str| Caller::local(s, None);
        assert!(!can_hold(&local("http:ab12cd34")));
        assert!(can_hold(&local("stdio:4242")));
        assert!(can_hold(&local("stdio")));
        assert!(can_hold(&Caller::Peer { name: "lab".into() }));
    }

    #[tokio::test]
    async fn a_wait_that_ends_without_the_turn_leaves_the_queue() {
        let turns = Turns::new();
        granted(turns.try_take("a", "a", at(0)));
        // A clock that moves 60 s every time it is read: the limit passes on the second read.
        let ticks = std::sync::atomic::AtomicU64::new(0);
        let clock = || {
            let t = ticks.fetch_add(60_000, std::sync::atomic::Ordering::SeqCst);
            at(t)
        };
        let ended = acquire(&turns, "b", "b", false, 30_000, clock).await;
        assert_eq!(ended, Acquired::TimedOut);
        assert_eq!(turns.view("b", at(60_001))["waiting"], 0);
    }

    #[tokio::test]
    async fn a_wait_that_finds_the_turn_free_takes_it() {
        let turns = Turns::new();
        let ended = acquire(&turns, "b", "b", false, 1_000, || at(0)).await;
        assert!(matches!(ended, Acquired::Granted(_)));
        assert_eq!(holder_of(&turns, 1).as_deref(), Some("b"));
    }
}
