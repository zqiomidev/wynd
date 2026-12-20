//! In-process event bus: fans protocol events out to live IPC subscribers.

use crate::types::NfsEvent;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;

#[derive(Default)]
pub struct EventBus {
    subs: Mutex<HashMap<u64, mpsc::Sender<NfsEvent>>>,
    next_id: AtomicU64,
}

/// RAII handle for one subscription. Dropping it unregisters the sender even
/// when no events ever arrive (lazy cleanup in `publish` cannot help then).
pub struct EventBusGuard<'a> {
    bus: &'a EventBus,
    id: u64,
}

impl Drop for EventBusGuard<'_> {
    fn drop(&mut self) {
        self.bus.unsubscribe(self.id);
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a subscriber. Returns `(guard, receiver)`; keep `guard` alive
    /// for as long as the connection is open so the sender is cleaned up on
    /// disconnect.
    pub fn subscribe(&self) -> (EventBusGuard<'_>, mpsc::Receiver<NfsEvent>) {
        let (tx, rx) = mpsc::channel();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.subs.lock().unwrap().insert(id, tx);
        (EventBusGuard { bus: self, id }, rx)
    }

    /// Explicitly remove a subscriber (idempotent).
    pub fn unsubscribe(&self, id: u64) {
        self.subs.lock().unwrap().remove(&id);
    }

    /// Publish to all subscribers; drop ones whose receiver is gone.
    pub fn publish(&self, ev: &NfsEvent) {
        let mut g = self.subs.lock().unwrap();
        g.retain(|_, s| s.send(ev.clone()).is_ok());
    }

    pub fn subscriber_count(&self) -> usize {
        self.subs.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev() -> NfsEvent {
        NfsEvent {
            ts: 1,
            client_ip: "10.0.0.2".into(),
            export_path: "/share".into(),
            op: "read".into(),
            result: "ok".into(),
            chmod: None,
        }
    }

    #[test]
    fn guard_removes_idle_subscriber() {
        let bus = EventBus::new();
        let (guard, rx) = bus.subscribe();
        assert_eq!(bus.subscriber_count(), 1);
        drop(guard);
        assert_eq!(bus.subscriber_count(), 0);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn publish_drops_dead_receivers() {
        let bus = EventBus::new();
        let (_guard, rx) = bus.subscribe();
        drop(rx);
        bus.publish(&ev());
        assert_eq!(bus.subscriber_count(), 0);
    }
}
