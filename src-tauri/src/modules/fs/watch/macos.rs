//! FSEvents backend.
//!
//! notify's macOS watcher asks for per-file events with zero latency and
//! rebuilds its stream on a new thread for every watch or unwatch. During a
//! package install or a build that is tens of thousands of callbacks a second,
//! each one walking every watched directory and allocating a path. This backend
//! instead keeps one stream over the fewest covering roots, asks for
//! directory-level events with a short coalescing latency, excludes the heavy
//! top-level directories at the source, and filters every event with a single
//! hash lookup. Callbacks run on a private dispatch queue, so no thread exists
//! while nothing is watched and the stream is only rebuilt when the covering
//! roots or exclusions change. A rebuild resumes from the old stream's last
//! delivered event id, so changes that landed while it was being replaced are
//! replayed instead of lost.

use std::ffi::{c_char, c_void, CStr, CString};
use std::path::Path;

use fsevent_sys as fs;
use fsevent_sys::core_foundation as cf;

use super::plan::{self, WatchSet};
use super::{Backend, Sink};

/// FSEvents coalesces to this interval; the debounce downstream stays 150 ms.
const LATENCY_SECONDS: f64 = 0.1;

extern "C" {
    fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> *mut c_void;
    fn dispatch_release(object: *mut c_void);
    fn FSEventStreamSetDispatchQueue(stream: fs::FSEventStreamRef, queue: *mut c_void);
    fn FSEventsGetCurrentEventId() -> fs::FSEventStreamEventId;
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct StreamSpec {
    roots: Vec<String>,
    exclusions: Vec<String>,
}

struct CallbackContext {
    sink: Sink,
}

/// Freed by FSEvents when the stream is deallocated, which also covers any
/// callback that was already queued when the stream was stopped.
extern "C" fn release_context(info: *const c_void) {
    drop(unsafe { Box::from_raw(info as *mut CallbackContext) });
}

extern "C" fn callback(
    _stream: fs::FSEventStreamRef,
    info: *mut c_void,
    count: usize,
    paths: *mut c_void,
    event_flags: *const fs::FSEventStreamEventFlags,
    _ids: *const fs::FSEventStreamEventId,
) {
    let context = unsafe { &*(info as *const CallbackContext) };
    let paths = paths as *const *const c_char;
    // Without kFSEventStreamCreateFlagUseCFTypes the paths are plain C strings.
    let events = (0..count).map(|i| unsafe {
        (
            CStr::from_ptr(*paths.add(i)).to_bytes(),
            *event_flags.add(i),
        )
    });
    let dirs = context.sink.dirs();
    let batch = plan::reduce_directory_events(events, &dirs, &mut |path| {
        context.sink.note_path(path);
    });
    context.sink.send(batch);
}

struct Stream {
    raw: fs::FSEventStreamRef,
}

// The stream is only touched under the backend's `&mut self`.
unsafe impl Send for Stream {}

impl Stream {
    /// The id of the newest event this stream has delivered, or the id it was
    /// told to start after if it has delivered none. A stream asked to start
    /// "since now" reports a sentinel until its first event, which is why
    /// every stream is given an explicit starting id.
    fn latest_event_id(&self) -> fs::FSEventStreamEventId {
        unsafe { fs::FSEventStreamGetLatestEventId(self.raw) }
    }

    /// Delivers events with an id greater than `since`: live ones, and any
    /// the system still holds from before this stream existed (followed by a
    /// history-done marker that the reducer ignores).
    fn start(
        spec: &StreamSpec,
        queue: *mut c_void,
        context: CallbackContext,
        since: fs::FSEventStreamEventId,
    ) -> Option<Self> {
        let context = Box::into_raw(Box::new(context));
        let free_context = || release_context(context as *const c_void);
        unsafe {
            let paths = cf_string_array(&spec.roots);
            if paths.is_null() {
                free_context();
                return None;
            }
            let stream_context = fs::FSEventStreamContext {
                version: 0,
                info: context as *mut c_void,
                retain: None,
                release: Some(release_context),
                copy_description: None,
            };
            let raw = fs::FSEventStreamCreate(
                cf::kCFAllocatorDefault,
                callback,
                &stream_context,
                paths,
                since,
                LATENCY_SECONDS,
                // Directory-level events only: no FileEvents, no NoDefer.
                fs::kFSEventStreamCreateFlagNone,
            );
            cf::CFRelease(paths);
            if raw.is_null() {
                free_context();
                return None;
            }
            if !spec.exclusions.is_empty() {
                let excluded = cf_string_array(&spec.exclusions);
                if !excluded.is_null() {
                    if fs::FSEventStreamSetExclusionPaths(raw, excluded) == 0 {
                        log::debug!("fsevents: exclusion paths rejected");
                    }
                    cf::CFRelease(excluded);
                }
            }
            FSEventStreamSetDispatchQueue(raw, queue);
            if fs::FSEventStreamStart(raw) == 0 {
                fs::FSEventStreamInvalidate(raw);
                fs::FSEventStreamRelease(raw);
                return None;
            }
            Some(Self { raw })
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            fs::FSEventStreamStop(self.raw);
            fs::FSEventStreamInvalidate(self.raw);
            fs::FSEventStreamRelease(self.raw);
        }
    }
}

/// Never claim coverage for a root omitted during string conversion.
unsafe fn cf_string_array(items: &[String]) -> cf::CFMutableArrayRef {
    let array = cf::CFArrayCreateMutable(cf::kCFAllocatorDefault, 0, &cf::kCFTypeArrayCallBacks);
    if array.is_null() {
        return array;
    }
    for item in items {
        let Ok(c_string) = CString::new(item.as_str()) else {
            continue;
        };
        let string = cf::CFStringCreateWithCString(
            cf::kCFAllocatorDefault,
            c_string.as_ptr(),
            cf::kCFStringEncodingUTF8,
        );
        if !string.is_null() {
            cf::CFArrayAppendValue(array, string);
            cf::CFRelease(string);
        }
    }
    if items.is_empty() || cf::CFArrayGetCount(array) as usize != items.len() {
        cf::CFRelease(array);
        return std::ptr::null_mut();
    }
    array
}

pub struct FsEvents {
    queue: *mut c_void,
    sink: Sink,
    spec: Option<StreamSpec>,
    stream: Option<Stream>,
    /// Replay from the first failed attempt, even if the live stream has
    /// since advanced past events under a newly requested root.
    resume_from: Option<fs::FSEventStreamEventId>,
}

// `queue` is an immutable libdispatch handle owned by this backend.
unsafe impl Send for FsEvents {}

impl FsEvents {
    pub fn new(sink: Sink) -> Result<Self, String> {
        let label = CString::new("app.crynta.terax.fsevents").expect("static label");
        let queue = unsafe { dispatch_queue_create(label.as_ptr(), std::ptr::null()) };
        if queue.is_null() {
            return Err("could not create the file-event queue".into());
        }
        Ok(Self {
            queue,
            sink,
            spec: None,
            stream: None,
            resume_from: None,
        })
    }
}

impl Drop for FsEvents {
    fn drop(&mut self) {
        self.stream = None;
        unsafe { dispatch_release(self.queue) };
    }
}

fn is_dir(path: &str) -> bool {
    Path::new(path).is_dir()
}

impl Backend for FsEvents {
    fn covers(&self, dirs: &[std::path::PathBuf]) -> bool {
        let Some(spec) = &self.spec else {
            return false;
        };
        self.stream.is_some()
            && dirs.iter().all(|dir| {
                spec.roots.iter().any(|root| dir.starts_with(root))
                    && !spec
                        .exclusions
                        .iter()
                        .any(|excluded| dir.starts_with(excluded))
            })
    }

    fn sync(&mut self, set: &WatchSet) {
        let roots = set.covering_roots();
        if roots.is_empty() {
            self.stream = None;
            self.spec = None;
            self.resume_from = None;
            return;
        }
        let wanted = StreamSpec {
            exclusions: plan::exclusion_paths(&roots, set, &is_dir),
            roots,
        };
        if self.spec.as_ref() == Some(&wanted) {
            self.resume_from = None;
            return;
        }

        // Start before retiring the live stream. The shared pending batch
        // coalesces overlapping directory reports during a successful handoff.
        let previous = self
            .resume_from
            .or_else(|| self.stream.as_ref().map(Stream::latest_event_id));
        let since = plan::resume_after(previous, unsafe { FSEventsGetCurrentEventId() });
        let Some(stream) = Stream::start(
            &wanted,
            self.queue,
            CallbackContext {
                sink: self.sink.clone(),
            },
            since,
        ) else {
            // Keep the active spec for coverage checks. A later set change retries.
            self.resume_from = Some(since);
            log::warn!(
                "fsevents: could not start a stream for {} roots",
                wanted.roots.len()
            );
            return;
        };
        self.stream = Some(stream);
        self.spec = Some(wanted);
        self.resume_from = None;
    }
}

#[cfg(test)]
#[path = "tests/macos.rs"]
mod tests;
