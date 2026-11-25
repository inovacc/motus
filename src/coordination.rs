//! Shared, task-sized reservations for every Motus transport.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use serde::Serialize;
use tokio::sync::Notify;

use crate::desktop::new_id;

const MAX_REPOSITORY_LABEL: usize = 120;

#[derive(Debug, Clone, Serialize)]
pub struct LeaseGrant {
    pub lease_id: String,
    pub repository: String,
    pub ticket: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueStatus {
    pub owns_desktop: bool,
    pub ticket: Option<u64>,
    pub position: Option<usize>,
    pub waiting: usize,
}

struct Owner {
    client_id: String,
    lease_id: String,
    repository: String,
    ticket: u64,
    last_seen: Instant,
}

struct Waiter {
    client_id: String,
    repository: String,
    ticket: u64,
}

#[derive(Default)]
struct State {
    owner: Option<Owner>,
    waiting: VecDeque<Waiter>,
    next_ticket: u64,
}

/// Serializes task reservations across all HTTP and named-pipe MCP sessions.
pub struct TaskCoordinator {
    state: Mutex<State>,
    changed: Notify,
    idle_timeout: Duration,
}

impl TaskCoordinator {
    pub fn new(idle_timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State::default()),
            changed: Notify::new(),
            idle_timeout,
        })
    }

    pub fn session(self: &Arc<Self>) -> ClientSession {
        ClientSession(Arc::new(ClientSessionInner {
            id: new_id(),
            coordinator: Arc::downgrade(self),
        }))
    }

    /// Waits in FIFO order for one task lease. Repeated calls from the owner renew its lease.
    pub async fn acquire(
        self: &Arc<Self>,
        client_id: &str,
        repository: &str,
    ) -> Result<LeaseGrant, String> {
        let repository = repository.trim();
        if repository.is_empty() || repository.chars().count() > MAX_REPOSITORY_LABEL {
            return Err(format!(
                "repository must contain 1 to {MAX_REPOSITORY_LABEL} characters"
            ));
        }

        let _ticket = {
            let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
            self.expire_owner(&mut state);
            if let Some(owner) = state.owner.as_mut()
                && owner.client_id == client_id
            {
                owner.last_seen = Instant::now();
                owner.repository = repository.to_owned();
                return Ok(LeaseGrant {
                    lease_id: owner.lease_id.clone(),
                    repository: owner.repository.clone(),
                    ticket: owner.ticket,
                });
            }
            if let Some(waiter) = state.waiting.iter_mut().find(|w| w.client_id == client_id) {
                waiter.repository = repository.to_owned();
                waiter.ticket
            } else {
                state.next_ticket = state.next_ticket.wrapping_add(1).max(1);
                let ticket = state.next_ticket;
                state.waiting.push_back(Waiter {
                    client_id: client_id.to_owned(),
                    repository: repository.to_owned(),
                    ticket,
                });
                ticket
            }
        };
        let mut waiting = WaitingGuard {
            coordinator: Arc::downgrade(self),
            client_id: client_id.to_owned(),
            active: true,
        };

        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let acquired = {
                let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
                let expired = self.expire_owner(&mut state);
                if expired {
                    self.changed.notify_waiters();
                }
                if let Some(owner) = state.owner.as_mut()
                    && owner.client_id == client_id
                {
                    owner.last_seen = Instant::now();
                    Some(LeaseGrant {
                        lease_id: owner.lease_id.clone(),
                        repository: owner.repository.clone(),
                        ticket: owner.ticket,
                    })
                } else if state.owner.is_none()
                    && state
                        .waiting
                        .front()
                        .is_some_and(|w| w.client_id == client_id)
                {
                    let waiter = state.waiting.pop_front().expect("front waiter exists");
                    let owner = Owner {
                        client_id: waiter.client_id,
                        lease_id: new_id(),
                        repository: waiter.repository,
                        ticket: waiter.ticket,
                        last_seen: Instant::now(),
                    };
                    let grant = LeaseGrant {
                        lease_id: owner.lease_id.clone(),
                        repository: owner.repository.clone(),
                        ticket: owner.ticket,
                    };
                    state.owner = Some(owner);
                    Some(grant)
                } else {
                    None
                }
            };
            if let Some(grant) = acquired {
                waiting.active = false;
                self.changed.notify_waiters();
                return Ok(grant);
            }
            tokio::select! {
                () = &mut notified => {},
                () = tokio::time::sleep(Duration::from_secs(1)) => {},
            }
        }
    }

    pub fn release(&self, client_id: &str, lease_id: &str) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
        let expired = self.expire_owner(&mut state);
        let released = state
            .owner
            .as_ref()
            .is_some_and(|owner| owner.client_id == client_id && owner.lease_id == lease_id);
        if released {
            state.owner = None;
        }
        if released || expired {
            self.changed.notify_waiters();
        }
        Ok(released)
    }

    /// Refreshes the task lease, returning false when this client does not own it.
    pub fn check_and_renew(&self, client_id: &str) -> Result<bool, String> {
        let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
        let expired = self.expire_owner(&mut state);
        if let Some(owner) = state.owner.as_mut()
            && owner.client_id == client_id
        {
            owner.last_seen = Instant::now();
            return Ok(true);
        }
        if expired {
            self.changed.notify_waiters();
        }
        Ok(false)
    }

    pub fn queue_status(&self, client_id: &str) -> Result<QueueStatus, String> {
        let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
        if self.expire_owner(&mut state) {
            self.changed.notify_waiters();
        }
        let owns_desktop = state
            .owner
            .as_ref()
            .is_some_and(|owner| owner.client_id == client_id);
        let waiting_position = state
            .waiting
            .iter()
            .position(|waiter| waiter.client_id == client_id);
        Ok(QueueStatus {
            owns_desktop,
            ticket: if owns_desktop {
                state.owner.as_ref().map(|owner| owner.ticket)
            } else {
                waiting_position.map(|i| state.waiting[i].ticket)
            },
            position: if owns_desktop {
                Some(0)
            } else {
                waiting_position.map(|i| i + 1)
            },
            waiting: state.waiting.len(),
        })
    }

    pub fn clients(&self) -> Result<Vec<QueueClient>, String> {
        let mut state = self.state.lock().map_err(|_| "queue is unavailable")?;
        if self.expire_owner(&mut state) {
            self.changed.notify_waiters();
        }
        let mut clients =
            Vec::with_capacity(state.waiting.len() + usize::from(state.owner.is_some()));
        if let Some(owner) = &state.owner {
            clients.push(QueueClient {
                session_id: owner.client_id.clone(),
                short_id: short_id(&owner.client_id),
                repository: owner.repository.clone(),
                ticket: owner.ticket,
                position: 0,
                owns_desktop: true,
            });
        }
        clients.extend(
            state
                .waiting
                .iter()
                .enumerate()
                .map(|(i, waiter)| QueueClient {
                    session_id: waiter.client_id.clone(),
                    short_id: short_id(&waiter.client_id),
                    repository: waiter.repository.clone(),
                    ticket: waiter.ticket,
                    position: i + 1,
                    owns_desktop: false,
                }),
        );
        Ok(clients)
    }

    /// Releases both a lease and a pending ticket when a transport disconnects.
    pub fn disconnect(&self, client_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            let owned = state
                .owner
                .as_ref()
                .is_some_and(|owner| owner.client_id == client_id);
            if owned {
                state.owner = None;
            }
            state.waiting.retain(|waiter| waiter.client_id != client_id);
        }
        self.changed.notify_waiters();
    }

    fn expire_owner(&self, state: &mut State) -> bool {
        let expired = state
            .owner
            .as_ref()
            .is_some_and(|owner| owner.last_seen.elapsed() >= self.idle_timeout);
        if expired {
            state.owner = None;
        }
        expired
    }

    fn remove_waiter(&self, client_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.waiting.retain(|waiter| waiter.client_id != client_id);
        }
        self.changed.notify_waiters();
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueClient {
    pub session_id: String,
    pub short_id: String,
    pub repository: String,
    pub ticket: u64,
    pub position: usize,
    pub owns_desktop: bool,
}

#[derive(Clone)]
pub struct ClientSession(Arc<ClientSessionInner>);

impl ClientSession {
    pub fn id(&self) -> &str {
        &self.0.id
    }
}

struct ClientSessionInner {
    id: String,
    coordinator: Weak<TaskCoordinator>,
}

impl Drop for ClientSessionInner {
    fn drop(&mut self) {
        if let Some(coordinator) = self.coordinator.upgrade() {
            coordinator.disconnect(&self.id);
        }
    }
}

fn short_id(id: &str) -> String {
    id.chars().take(8).collect()
}

struct WaitingGuard {
    coordinator: Weak<TaskCoordinator>,
    client_id: String,
    active: bool,
}

impl Drop for WaitingGuard {
    fn drop(&mut self) {
        if self.active
            && let Some(coordinator) = self.coordinator.upgrade()
        {
            coordinator.remove_waiter(&self.client_id);
        }
    }
}
