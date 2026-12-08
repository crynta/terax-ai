//! MenuTools' Wake-me-when-done alarm on the phone. The page rings itself while
//! it is open; this watcher covers a phone that is away from the page. While a
//! phone holds a push subscription it asks MenuTools for its status every 15 s
//! (the switch is usually armed on the Mac, with the phone already locked), every
//! 5 s once the switch is armed, and, while the alarm rings, sends a push alert
//! to every paired phone that is not looking, again every 20 s (the push repeat
//! window) until MenuTools stops ringing. With no subscribed phone the thread
//! sleeps on a condition variable and checks for one every minute. While the
//! user does not share MenuTools data with phones it neither asks nor rings.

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

fn run(watch: &Watch, auth: &Mutex<Auth>, push: &Arc<Mutex<push::Push>>, hidden: &AtomicBool) {
    while !watch.stopped() {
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
                if after.alarm && !hidden.load(Ordering::Acquire) {
                    ring(auth, push);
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

fn ring(auth: &Mutex<Auth>, push: &Arc<Mutex<push::Push>>) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let devices = auth.lock().expect("mobile auth poisoned").devices(now);
    let alert = push::Alert {
        kind: "alarm".into(),
        title: "All sessions done".into(),
        body: Some("Tap to stop the alarm".into()),
        leaf: ALARM_LEAF,
        agent: None,
    };
    let delivery = push
        .lock()
        .expect("mobile push poisoned")
        .plan(&alert, &devices, now);
    if let Some(delivery) = delivery {
        tauri::async_runtime::spawn(push::deliver(push.clone(), delivery));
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
    fn an_idle_wait_ends_after_its_limit() {
        let watch = Watch::default();
        let started = std::time::Instant::now();
        assert!(watch.wait_active(Duration::from_millis(30)));
        assert!(started.elapsed() >= Duration::from_millis(30));
        assert!(!watch.is_active());
    }
}
