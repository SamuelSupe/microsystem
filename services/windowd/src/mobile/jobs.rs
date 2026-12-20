//! Session-local push delivery and leased transfers over a virtual link.
//! IDs increase within a session. A retired task must never become runnable
//! again, even when its entry has been reused or its notification dismissed.
use alloc::vec::Vec;

const SECOND: u64 = 1_000_000_000;
const CHUNK: usize = 4096;
const LEASE: u64 = 15 * SECOND;
const DISPATCH_GAP: u64 = SECOND / 10;
pub const TOTAL_BYTES: u32 = 24 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    Waiting,
    Completed,
    Stopped,
    Expired,
    Failed,
}

impl State {
    pub fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Running | Self::Waiting)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "已排队",
            Self::Running => "传输中",
            Self::Waiting => "等待重试",
            Self::Completed => "已完成",
            Self::Stopped => "已停止",
            Self::Expired => "租期已到",
            Self::Failed => "传输失败",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub id: u32,
    pub state: State,
    pub bytes: u32,
    pub attempts: u8,
    pub expires: u64,
    pub steps: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Progress(u32),
    Retry(u32),
    Completed(u32),
    Expired(u32),
    Failed(u32),
}

impl Event {
    pub fn id(self) -> u32 {
        match self {
            Self::Progress(id)
            | Self::Retry(id)
            | Self::Completed(id)
            | Self::Expired(id)
            | Self::Failed(id) => id,
        }
    }
}

struct Transfer {
    info: Summary,
    due: u64,
    inbox: Vec<u8>,
}

impl Transfer {
    fn discard(&mut self, state: State) {
        self.info.state = state;
        self.inbox = Vec::new();
    }

    fn dispatch(&mut self, now: u64, offline: bool) -> Event {
        let id = self.info.id;
        self.info.steps += 1;
        if offline {
            self.info.attempts += 1;
            if self.info.attempts > 3 {
                self.discard(State::Failed);
                return Event::Failed(id);
            }
            self.info.state = State::Waiting;
            self.due = now.saturating_add(SECOND << (self.info.attempts - 1));
            return Event::Retry(id);
        }

        // The virtual source emits 256 samples per packet. Keep partial data
        // invisible until all six packets arrive, and never read a user file.
        if self.inbox.is_empty() && self.inbox.try_reserve_exact(TOTAL_BYTES as usize).is_err() {
            self.discard(State::Failed);
            return Event::Failed(id);
        }
        let start = self.inbox.len();
        self.inbox.resize(start + CHUNK, 0);
        for (i, sample) in self.inbox[start..].chunks_exact_mut(16).enumerate() {
            sample[..4].copy_from_slice(&id.to_le_bytes());
            sample[4..8].copy_from_slice(&((start / 16 + i) as u32).to_le_bytes());
            sample[8..].copy_from_slice(&now.to_le_bytes());
        }
        self.info.bytes = self.inbox.len() as u32;
        if self.info.bytes == TOTAL_BYTES {
            self.info.state = State::Completed;
            return Event::Completed(id);
        }
        self.info.state = State::Running;
        self.due = now.saturating_add(SECOND);
        Event::Progress(id)
    }
}

#[derive(Default)]
pub struct Jobs {
    slots: [Option<Transfer>; 4],
    last_id: u32,
    next_dispatch: u64,
    offline: bool,
}

impl Jobs {
    pub fn start(&mut self, now: u64) -> Option<u32> {
        let id = self.last_id.checked_add(1)?;
        self.deliver(id, now).then_some(id)
    }

    /// Accept one ordered push. Do not acknowledge new IDs on queue overflow.
    pub fn deliver(&mut self, id: u32, now: u64) -> bool {
        let Some(expires) = now.checked_add(LEASE) else {
            return false;
        };
        if id <= self.last_id {
            return false;
        }
        let Some(slot) = self
            .slots
            .iter_mut()
            .filter(|s| s.as_ref().is_none_or(|t| !t.info.state.active()))
            .min_by_key(|s| s.as_ref().map_or(0, |t| t.info.id))
        else {
            return false;
        };
        *slot = Some(Transfer {
            info: Summary {
                id,
                state: State::Queued,
                bytes: 0,
                attempts: 0,
                expires,
                steps: 0,
            },
            due: now + SECOND,
            inbox: Vec::new(),
        });
        self.last_id = id;
        true
    }

    pub fn stop(&mut self, id: u32) -> bool {
        let Some(job) = self
            .slots
            .iter_mut()
            .flatten()
            .find(|t| t.info.id == id && t.info.state.active())
        else {
            return false;
        };
        job.discard(State::Stopped);
        true
    }

    pub fn set_online(&mut self, online: bool) {
        self.offline = !online;
    }

    pub fn online(&self) -> bool {
        !self.offline
    }

    pub fn latest(&self) -> Option<Summary> {
        self.slots
            .iter()
            .flatten()
            .find(|t| t.info.id == self.last_id)
            .map(|t| t.info)
    }

    pub fn received(&self, id: u32) -> Option<&[u8]> {
        self.slots
            .iter()
            .flatten()
            .find(|t| t.info.id == id && t.info.state == State::Completed)
            .map(|t| t.inbox.as_slice())
    }

    pub fn next_wake(&self) -> Option<u64> {
        self.slots
            .iter()
            .flatten()
            .filter(|t| t.info.state.active())
            .map(|t| t.due.max(self.next_dispatch).min(t.info.expires))
            .min()
    }

    /// Process at most one packet. Reconnection never overrides a backoff,
    /// and resume does not replay elapsed timer ticks or extend a lease.
    pub fn tick(&mut self, now: u64) -> Option<Event> {
        let job = self
            .slots
            .iter_mut()
            .flatten()
            .filter(|t| t.info.state.active())
            .min_by_key(|t| (now < t.info.expires, t.due, t.info.id))?;
        if now >= job.info.expires {
            job.discard(State::Expired);
            return Some(Event::Expired(job.info.id));
        }
        if now < self.next_dispatch || now < job.due {
            return None;
        }
        self.next_dispatch = now.saturating_add(DISPATCH_GAP);
        Some(job.dispatch(now, self.offline))
    }
}
