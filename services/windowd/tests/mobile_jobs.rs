extern crate alloc;

#[path = "../src/mobile/jobs.rs"]
mod jobs;

use jobs::{Event, Jobs, State, TOTAL_BYTES};

const S: u64 = 1_000_000_000;

#[test]
fn reconnect_preserves_progress_and_publishes_one_complete_inbox() {
    let mut jobs = Jobs::default();
    assert!(jobs.deliver(27, 0));
    assert_eq!(jobs.tick(S), Some(Event::Progress(27)));
    jobs.set_online(false);
    assert_eq!(jobs.tick(2 * S), Some(Event::Retry(27)));
    assert_eq!(jobs.tick(3 * S), Some(Event::Retry(27)));
    let paused = jobs.latest().unwrap();
    assert_eq!(paused.bytes, 4096);
    assert_eq!(paused.state, State::Waiting);
    assert!(!jobs.deliver(27, 4 * S));
    jobs.set_online(true);
    assert_eq!(jobs.next_wake(), Some(5 * S));
    assert_eq!(jobs.tick(5 * S - 1), None);
    assert_eq!(jobs.latest(), Some(paused));
    for sec in 5..9 {
        assert_eq!(jobs.tick(sec * S), Some(Event::Progress(27)));
        assert!(jobs.received(27).is_none());
    }
    assert_eq!(jobs.tick(9 * S), Some(Event::Completed(27)));
    assert!(!jobs.deliver(27, 10 * S));
    assert_eq!(jobs.tick(30 * S), None);
    let data = jobs.received(27).unwrap();
    assert_eq!(data.len(), TOTAL_BYTES as usize);
    for (index, record) in data.chunks_exact(16).enumerate() {
        let time = [1, 5, 6, 7, 8, 9][index / 256] * S;
        assert_eq!(record[..4], 27u32.to_le_bytes());
        assert_eq!(record[4..8], (index as u32).to_le_bytes());
        assert_eq!(record[8..], time.to_le_bytes());
    }
    let info = jobs.latest().unwrap();
    assert_eq!((info.attempts, info.steps), (2, 8));
    assert_eq!(jobs.next_wake(), None, "{}", info.state.label());
}

#[test]
fn retry_exhaustion_stays_terminal_after_reconnect() {
    let mut jobs = Jobs::default();
    jobs.set_online(false);
    assert!(!jobs.online());
    let id = jobs.start(0).unwrap();
    for sec in [1, 2, 4] {
        assert_eq!(jobs.next_wake(), Some(sec * S));
        assert_eq!(jobs.tick(sec * S), Some(Event::Retry(id)));
    }
    assert_eq!(jobs.tick(8 * S), Some(Event::Failed(id)));
    jobs.set_online(true);
    assert_eq!(jobs.tick(9 * S), None);
    assert_eq!(jobs.latest().unwrap().bytes, 0);
    assert!(!jobs.deliver(id, 10 * S));
    assert_eq!(jobs.next_wake(), None);
}

#[test]
fn suspend_does_not_refill_lease_or_replay_missed_work() {
    let mut jobs = Jobs::default();
    let id = jobs.start(2 * S).unwrap();
    let deadline = jobs.latest().unwrap().expires;
    assert_eq!(deadline, 17 * S);
    assert_eq!(jobs.tick(deadline - 1), Some(Event::Progress(id)));
    assert_eq!(jobs.tick(deadline - 1), None);
    assert_eq!(jobs.next_wake(), Some(deadline));
    assert_eq!(jobs.tick(deadline), Some(Event::Expired(id)));
    assert_eq!(jobs.latest().unwrap().bytes, 4096);
    assert!(jobs.received(id).is_none());
    assert!(!jobs.deliver(id, 18 * S));
    assert!(jobs.start(u64::MAX - S).is_none());
}

#[test]
fn stopping_cancels_pending_retries_without_reviving_old_ids() {
    let mut jobs = Jobs::default();
    let id = jobs.start(0).unwrap();
    assert_eq!(jobs.tick(S), Some(Event::Progress(id)));
    jobs.set_online(false);
    assert_eq!(jobs.tick(2 * S), Some(Event::Retry(id)));
    assert!(jobs.stop(id));
    assert!(!jobs.stop(id));
    jobs.set_online(true);
    assert_eq!(jobs.tick(3 * S), None);
    assert_eq!(jobs.latest().unwrap().state, State::Stopped);
    assert!(jobs.received(id).is_none());
    assert!(!jobs.deliver(id, 4 * S));
}

#[test]
fn bounded_queue_paces_reconnection_and_deduplicates_evicted_ids() {
    let mut jobs = Jobs::default();
    jobs.set_online(false);
    for id in 1..=4 {
        assert!(jobs.deliver(id, 0));
    }
    assert!(!jobs.deliver(5, 0));
    for id in 1..=4 {
        let time = S + (u64::from(id) - 1) * S / 10;
        assert_eq!(jobs.tick(time), Some(Event::Retry(id)));
    }
    jobs.set_online(true);
    // Even with all four retries overdue, admit only one per dispatch window.
    for id in 1..=4 {
        let time = 3 * S + (u64::from(id) - 1) * S / 10;
        assert_eq!(jobs.tick(time).unwrap().id(), id);
        assert_eq!(jobs.tick(time), None);
    }
    assert!(jobs.stop(1));
    assert!(jobs.deliver(5, 4 * S));
    assert!(!jobs.deliver(1, 4 * S));
    assert_eq!(jobs.latest().unwrap().id, 5);
}
