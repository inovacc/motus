//! Stopping one peer without touching anyone else (`Desktop::stop_caller`).
//!
//! One value, held under one mutex, says both which peer's operation is running and how many
//! times each peer has been stopped. Reading and changing both under the same lock leaves no
//! gap between "was this operation stopped while it queued" and "which operation is running
//! to be cancelled". The rules are plain functions of this value, tested without a desktop.

use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct Callers {
    /// The execution in progress when a peer's operation is running: its number and the peer.
    /// Local operations are never registered, so a stop cannot reach them.
    running: Option<(u64, String)>,
    /// How many times each peer has been stopped. An operation notes the count when its
    /// request arrives; if the count has moved by the time it gets its turn, it does not start.
    stops: HashMap<String, u64>,
}

impl Callers {
    /// The count to note when `peer`'s request arrives.
    pub(crate) fn stops_of(&self, peer: &str) -> u64 {
        self.stops.get(peer).copied().unwrap_or(0)
    }

    /// Whether `peer`'s operation, which noted `seen` when it arrived, may start now. A stop
    /// before the request does not refuse it (the count it noted already includes that stop);
    /// a stop while it waited does.
    pub(crate) fn may_start(&self, peer: &str, seen: u64) -> bool {
        self.stops_of(peer) == seen
    }

    /// Notes that `peer`'s execution number `generation` is running.
    pub(crate) fn register(&mut self, generation: u64, peer: &str) {
        self.running = Some((generation, peer.to_owned()));
    }

    /// Notes that nothing is running.
    pub(crate) fn clear(&mut self) {
        self.running = None;
    }

    /// The execution to cancel when `peer` is stopped: the running one when it is that peer's,
    /// nothing otherwise.
    pub(crate) fn generation_to_cancel(&self, peer: &str) -> Option<u64> {
        match &self.running {
            Some((generation, running_peer)) if running_peer == peer => Some(*generation),
            _ => None,
        }
    }

    /// Counts a stop of `peer` and returns the execution to cancel, if any.
    pub(crate) fn stop(&mut self, peer: &str) -> Option<u64> {
        let count = self.stops.entry(peer.to_owned()).or_insert(0);
        *count += 1;
        self.generation_to_cancel(peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_operation_queued_when_its_peer_is_stopped_does_not_start() {
        let mut callers = Callers::default();
        let seen = callers.stops_of("lab");
        assert!(callers.may_start("lab", seen));
        callers.stop("lab");
        assert!(!callers.may_start("lab", seen));
    }

    #[test]
    fn a_stop_before_the_request_does_not_refuse_a_later_request() {
        let mut callers = Callers::default();
        callers.stop("lab");
        let seen = callers.stops_of("lab");
        assert!(callers.may_start("lab", seen));
    }

    #[test]
    fn a_stop_of_one_peer_does_not_refuse_another_peers_queue() {
        let mut callers = Callers::default();
        let seen = callers.stops_of("other");
        callers.stop("lab");
        assert!(callers.may_start("other", seen));
    }

    #[test]
    fn only_the_stopped_peers_running_operation_is_cancelled() {
        let mut callers = Callers::default();
        callers.register(5, "lab");
        assert_eq!(callers.stop("other"), None, "another peer's stop");
        assert_eq!(callers.stop("lab"), Some(5));
        callers.clear();
        assert_eq!(callers.stop("lab"), None, "nothing running");
    }

    #[test]
    fn a_local_operation_is_never_registered_so_no_stop_reaches_it() {
        let mut callers = Callers::default();
        // The engine registers only a peer's operation; with none registered nothing is named.
        assert_eq!(callers.stop("lab"), None);
        assert_eq!(callers.generation_to_cancel("lab"), None);
    }
}
