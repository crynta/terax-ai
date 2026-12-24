use super::*;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use terax_orchestrator::journal::{Journal, Store};
use terax_state::Change;

#[derive(Default)]
struct Inner {
    ledger: Ledger,
    store: Option<Journal>,
    scheduled: bool,
    subscribed: bool,
    shown: usize,
}

#[derive(Default, Clone)]
pub(crate) struct Service {
    inner: Arc<Mutex<Inner>>,
    writer: Arc<Mutex<()>>,
    badge: Arc<OnceLock<Badge>>,
}

type Badge = Box<dyn Fn(usize) + Send + Sync>;
type Publish<'a> = &'a dyn Fn(&'static str, Change);

impl Service {
    /// Shows the number of Needs you lines outside the window, on the Dock for example.
    #[cfg(any(target_os = "macos", test))]
    pub fn badge(&self, show: impl Fn(usize) + Send + Sync + 'static) {
        let _ = self.badge.set(Box::new(show));
    }
    fn send(&self, inner: &mut Inner, publish: Publish) {
        let view = inner.ledger.snapshot();
        if let Some(badge) = self.badge.get().filter(|_| inner.shown != view.needs_count) {
            badge(view.needs_count);
        }
        inner.shown = view.needs_count;
        publish(TOPIC, Change::Replace(serde_json::json!(view)));
    }
    fn apply<T>(&self, publish: Publish, action: impl FnOnce(&mut Ledger) -> T) -> T {
        let mut inner = self.inner.lock().unwrap();
        let l = &mut inner.ledger;
        let seq = l.book.seq;
        let result = action(l);
        if seq != l.book.seq {
            l.prune(now());
        }
        if l.refresh {
            l.refresh = false;
            if inner.subscribed {
                self.send(&mut inner, publish);
            }
        }
        if inner.ledger.dirty && inner.store.is_some() && !inner.scheduled {
            inner.scheduled = true;
            let service = self.clone();
            tauri::async_runtime::spawn_blocking(move || {
                if let Err(e) = service.flush() {
                    log::error!("{e}");
                }
            });
        }
        result
    }
    pub fn open(&self, dir: PathBuf) {
        let fake = cfg!(debug_assertions) && std::env::var("TERAX_ORCH_FAKE").as_deref() == Ok("1");
        let store = Journal(dir.join(if fake {
            "attention-fake.json"
        } else {
            "attention.json"
        }));
        let mut inner = self.inner.lock().unwrap();
        let bytes = match store.load() {
            Ok(bytes) => bytes,
            Err(e) => {
                log::error!("Attention ledger unavailable. Original file preserved. {e}");
                return;
            }
        };
        if let Some(bytes) = bytes {
            let book = serde_json::from_slice::<Book>(&bytes).ok().filter(|book| {
                book.seq < 1 << 53
                    && book
                        .rows
                        .values()
                        .all(|r| r.seen <= r.version && r.changed <= book.seq && r.flags.len() <= 3)
            });
            if let Some(book) = book {
                inner.ledger.book = book;
                inner.ledger.prune(now());
            } else if let Err(e) =
                crate::modules::notices::set_aside("For you list", &store.0, false)
            {
                log::error!("Attention ledger unavailable. Original file preserved. {e}");
                return;
            }
        }
        inner.store = Some(store);
    }

    pub fn flush(&self) -> Result<(), String> {
        let _writer = self.writer.lock().unwrap();
        loop {
            let (store, bytes) = {
                let mut inner = self.inner.lock().unwrap();
                inner.scheduled = false;
                if !inner.ledger.dirty {
                    return Ok(());
                }
                let store = Journal(
                    inner
                        .store
                        .as_ref()
                        .ok_or("Attention storage unavailable")?
                        .0
                        .clone(),
                );
                let bytes = serde_json::to_vec(&inner.ledger.book)
                    .map_err(|_| "Invalid attention ledger")?;
                if bytes.len() > 8 * 1024 * 1024 {
                    return Err("Attention ledger too large".into());
                }
                inner.ledger.dirty = false;
                inner.scheduled = true;
                (store, bytes)
            };
            let failed = store.replace(&bytes).is_err();
            crate::modules::notices::unsaved("attention", failed);
            if failed {
                let mut inner = self.inner.lock().unwrap();
                inner.ledger.dirty = true;
                inner.scheduled = false;
                return Err("Could not save attention ledger".into());
            }
        }
    }
}

impl StateStream {
    pub(crate) fn demand_attention(&self, on: bool) {
        let mut inner = self.attention.inner.lock().unwrap();
        inner.subscribed = on;
        if on {
            self.attention.send(&mut inner, &self.publisher());
        } else {
            self.remove_topic(TOPIC);
        }
    }
    pub(crate) fn attention_update<T>(&self, action: impl FnOnce(&mut Ledger) -> T) -> T {
        let (result, unplaced) = self.attention.apply(&self.publisher(), |l| {
            let result = action(l);
            (result, std::mem::take(&mut l.unplaced))
        });
        if !unplaced.is_empty() {
            let (service, publish) = (self.attention.clone(), self.publisher());
            // Reads a few small files, so never under the ledger lock.
            tauri::async_runtime::spawn_blocking(move || {
                let found = unplaced
                    .into_iter()
                    .map(|cwd| {
                        let root = crate::modules::found::repository(&cwd);
                        (cwd, root)
                    })
                    .collect();
                service.apply(&publish, |l| l.placed(found));
            });
        }
        result
    }
}
