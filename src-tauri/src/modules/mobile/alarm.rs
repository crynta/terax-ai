//! MenuTools' Wake-me-when-done alarm on the phone. The page rings itself while
//! it is open; this watcher covers a phone that is away from the page. While a
//! phone holds a push subscription it asks MenuTools for its status every 15 s
//! (the switch is usually armed on the Mac, with the phone already locked), every
//! 5 s once the switch is armed, and, while the alarm rings, sends a push alert
//! to every subscribed phone at once, looking or not (a page may be unable to
//! ring: no sound before a tap, no vibration on iOS), again every 20 s until
//! MenuTools stops ringing. With no subscribed phone the thread
//! sleeps on a condition variable and checks for one every minute. While the
//! user does not share MenuTools data with phones it neither asks nor rings.
//! Each turn it also tells a subscribed phone that pairing dropped for idleness
//! why its alerts stop, whatever the sharing choice.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use super::pairing::Auth;
use super::{mac, push};

/// The alert's terminal slot; no terminal has this id, and the page opens its Mac view for it.
pub const ALARM_LEAF: u32 = u32::MAX;
/// While the switch is armed or ringing.
const POLL: Duration = Duration::from_secs(5);
/// While a phone is subscribed but nothing is armed: catches a switch armed on the Mac.
const IDLE_POLL: Duration = Duration::from_secs(15);
/// With no subscribed phone: how often to look for one.
const UNSUBSCRIBED_WAIT: Duration = Duration::from_secs(60);
/// How often a ringing alarm is pushed again.
const RING_EVERY_MS: u64 = 20_000;

/// Whether a ringing alarm is due again: at once when it starts ringing, then
/// every `RING_EVERY_MS` while it rings.
fn ring_due(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| now.saturating_sub(last) >= RING_EVERY_MS)
}

#[derive(Default)]
pub struct Watch {
    active: Mutex<bool>,
    changed: Condvar,
    stopped: AtomicBool,
}

impl Watch {
    /// Every MenuTools status that passes through phone access tells the watcher whether there
    /// is anything to watch.
    pub fn observe(&self, status: &Value) {
        self.set(mac::after_done(status).active());
    }

    fn set(&self, active: bool) {
        let mut guard = self.active.lock().expect("alarm watch poisoned");
        if *guard != active {
            *guard = active;
            self.changed.notify_all();
        }
    }

    fn is_active(&self) -> bool {
        *self.active.lock().expect("alarm watch poisoned")
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let _guard = self.active.lock().expect("alarm watch poisoned");
        self.changed.notify_all();
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// Waits until the switch is armed, a stop, or `limit` passes. False once stopped.
    fn wait_active(&self, limit: Duration) -> bool {
        let guard = self.active.lock().expect("alarm watch poisoned");
        if !*guard && !self.stopped() {
            let _ = self
                .changed
                .wait_timeout_while(guard, limit, |active| !*active && !self.stopped())
                .expect("alarm watch poisoned");
        }
        !self.stopped()
    }
}

pub fn spawn(
    watch: Arc<Watch>,
    auth: Arc<Mutex<Auth>>,
    push: Arc<Mutex<push::Push>>,
    hidden: Arc<AtomicBool>,
) -> std::io::Result<()> {
    thread::Builder::new()
        .name("terax-mobile-alarm".into())
        .stack_size(128 * 1024)
        .spawn(move || run(&watch, &auth, &push, &hidden))
        .map(drop)
}

fn run(watch: &Watch, auth: &Arc<Mutex<Auth>>, push: &Arc<Mutex<push::Push>>, hidden: &AtomicBool) {
    let mut rang: Option<u64> = None;
    while !watch.stopped() {
        farewell(auth, push);
        if hidden.load(Ordering::Acquire) {
            watch.set(false);
            if !watch.wait_active(IDLE_POLL) {
                break;
            }
            continue;
        }
        let subscribed = push
            .lock()
            .expect("mobile push poisoned")
            .has_subscriptions();
        if !subscribed && !watch.wait_active(UNSUBSCRIBED_WAIT) {
            break;
        }
        if !subscribed && !watch.is_active() {
            continue;
        }
        let active = match mac::status_now() {
            Ok(status) => {
                let after = mac::after_done(&status);
                watch.set(after.active());
                let now = now_ms();
                if !after.alarm || hidden.load(Ordering::Acquire) {
                    rang = None;
                } else if ring_due(rang, now) {
                    rang = Some(now);
                    ring(auth, push, now);
                }
                after.active()
            }
            // MenuTools closed or did not answer: back to the slow check.
            Err(_) => {
                watch.set(false);
                false
            }
        };
        // Armed: a quick poll. Otherwise a slow one, which a status arming the switch cuts short.
        if !watch.wait_active(if active { POLL } else { IDLE_POLL }) {
            break;
        }
        if active {
            // wait_active returns at once while armed; the poll interval is the sleep itself.
            thread::sleep(POLL);
        }
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Sends the last alert to phones pairing dropped for idleness, so one that
/// only receives pushes is not cut off without a word.
fn farewell(auth: &Arc<Mutex<Auth>>, push: &Arc<Mutex<push::Push>>) {
    if let Some(delivery) = push::sweep_expired(auth, push, now_ms()) {
        tauri::async_runtime::spawn(push::deliver_farewell(auth.clone(), push.clone(), delivery));
    }
}

fn ring(auth: &Arc<Mutex<Auth>>, push: &Arc<Mutex<push::Push>>, now: u64) {
    let devices = auth.lock().expect("mobile auth poisoned").devices(now);
    let alert = push::Alert {
        kind: "alarm".into(),
        title: "All sessions done".into(),
        body: Some("Tap to stop the alarm".into()),
        leaf: ALARM_LEAF,
        agent: None,
        event: None,
    };
    push::prepare_client(push);
    let delivery = push::with_push(push, |push| push.plan(&alert, &devices, now));
    if let Some(delivery) = delivery {
        tauri::async_runtime::spawn(push::deliver(push.clone(), delivery, |_, _| false));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_watch_follows_statuses_and_a_stop_wakes_it() {
        let watch = Arc::new(Watch::default());
        assert!(!watch.is_active());
        watch.observe(&json!({ "power": { "afterDone": { "wake": true, "alarm": false } } }));
        assert!(watch.is_active());
        watch.observe(&json!({ "power": { "afterDone": { "wake": false, "alarm": false } } }));
        assert!(!watch.is_active());

        let waiter = Arc::clone(&watch);
        let handle = thread::spawn(move || waiter.wait_active(Duration::from_secs(30)));
        thread::sleep(Duration::from_millis(50));
        assert!(!handle.is_finished(), "an idle watch must block");
        watch.stop();
        assert!(!handle.join().unwrap(), "a stop ends the wait with false");
    }

    #[test]
    fn an_armed_watch_wakes_the_waiter() {
        let watch = Arc::new(Watch::default());
        let waiter = Arc::clone(&watch);
        let handle = thread::spawn(move || waiter.wait_active(Duration::from_secs(30)));
        thread::sleep(Duration::from_millis(20));
        watch.observe(&json!({ "power": { "afterDone": { "alarm": true } } }));
        assert!(handle.join().unwrap());
    }

    #[test]
    fn a_ringing_alarm_is_pushed_at_once_then_every_twenty_seconds() {
        assert!(ring_due(None, 5));
        assert!(!ring_due(Some(1_000), 1_000 + 5_000), "the next 5 s poll");
        assert!(!ring_due(Some(1_000), 1_000 + RING_EVERY_MS - 1));
        assert!(ring_due(Some(1_000), 1_000 + RING_EVERY_MS));
    }

    #[test]
    fn an_idle_wait_ends_after_its_limit() {
        let watch = Watch::default();
        let started = std::time::Instant::now();
        assert!(watch.wait_active(Duration::from_millis(30)));
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(!watch.is_active());
    }
}
