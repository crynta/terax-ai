use std::{collections::VecDeque, ffi::c_void, mem, ptr, slice};
use terax_vt_sys as sys;

use crate::{Cell, Error, Terminal, TrackedCell, controls::cursor};

const REPLY_LIMIT: usize = 256 * 1024;
const EVENT_PAYLOAD_LIMIT: usize = 256 * 1024;
const CLIPBOARD_LIMIT: usize = 1024 * 1024;
type ClipboardWriter = Box<dyn FnMut(&str) -> bool + Send>;
const EVENT_BUFFER_LIMIT: usize = 320 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    SemanticPrompt {
        marker: Option<u32>,
        block_input: bool,
        kind: sys::GhosttySemanticPromptKind,
        prompt_kind: sys::GhosttySemanticPromptPromptKind,
        command: Vec<u8>,
        error: Vec<u8>,
        exit_code: Option<i32>,
    },
    Pwd(Vec<u8>),
    Title(Vec<u8>),
    Bell,
    RenderHold(bool),
    ScreenCleared,
    Reset,
}

#[derive(Default)]
struct Markers {
    enabled: bool,
    next: u32,
    pins: VecDeque<(u32, TrackedCell)>,
}

pub(super) struct Effects {
    pub(super) size: sys::GhosttySizeReportSize,
    pub(super) footprints: crate::image_hint::Footprints,
    markers: Markers,
    clipboard_writer: Option<ClipboardWriter>,
    pub(super) light: bool,
    pub(super) direct_input: bool,
    replies: VecDeque<u8>,
    events: Vec<TerminalEvent>,
    event_bytes: usize,
    dropped_events: usize,
    held: bool,
    callback_panicked: bool,
}

impl Default for Effects {
    fn default() -> Self {
        Self {
            size: sys::GhosttySizeReportSize {
                columns: 1,
                rows: 1,
                cell_width: 1,
                cell_height: 1,
            },
            footprints: Default::default(),
            markers: Markers::default(),
            clipboard_writer: None,
            light: false,
            direct_input: false,
            replies: VecDeque::new(),
            events: Vec::new(),
            event_bytes: 0,
            dropped_events: 0,
            held: false,
            callback_panicked: false,
        }
    }
}

impl Effects {
    pub(super) fn clear_markers(&mut self) {
        self.markers.pins.clear();
    }
    fn mark(&mut self, terminal: sys::GhosttyTerminal) -> Option<u32> {
        if !self.markers.enabled {
            return None;
        }
        let (x, y) = cursor(terminal).ok()?;
        let point = sys::GhosttyPoint {
            tag: sys::GHOSTTY_POINT_TAG_ACTIVE,
            value: sys::GhosttyPointValue {
                coordinate: sys::GhosttyPointCoordinate { x, y: u32::from(y) },
            },
        };
        let mut tracked = ptr::null_mut();
        if unsafe { sys::ghostty_terminal_grid_ref_track(terminal, point, &mut tracked) }
            != sys::GHOSTTY_SUCCESS
        {
            return None;
        }
        self.markers.next = self.markers.next.wrapping_add(1).max(1);
        if self.markers.pins.len() >= 2048 {
            self.markers.pins.pop_front();
        }
        self.markers
            .pins
            .push_back((self.markers.next, TrackedCell(tracked)));
        Some(self.markers.next)
    }
    pub(super) fn markers_enabled(&self) -> bool {
        self.markers.enabled
    }
    pub(super) fn enqueue(&mut self, bytes: usize, event: impl FnOnce() -> TerminalEvent) {
        let size = bytes.saturating_add(size_of::<TerminalEvent>());
        if bytes > EVENT_PAYLOAD_LIMIT || size > EVENT_BUFFER_LIMIT - self.event_bytes {
            self.dropped_events = self.dropped_events.saturating_add(1);
        } else {
            self.events.push(event());
            self.event_bytes += size;
        }
    }
}

impl Terminal {
    pub fn set_clipboard_writer(&mut self, writer: impl FnMut(&str) -> bool + Send + 'static) {
        self.effects.get_mut().clipboard_writer = Some(Box::new(writer));
    }
    pub fn enable_markers(&mut self, enabled: bool) {
        self.shell_prefix.clear();
        let effects = self.effects.get_mut();
        effects.markers.enabled = enabled;
        if !enabled {
            effects.clear_markers();
        }
    }

    pub fn marker_positions(&self) -> Vec<(u32, Cell)> {
        let effects = unsafe { &*self.effects.get() };
        effects
            .markers
            .pins
            .iter()
            .filter_map(|(id, pin)| Some((*id, pin.position().ok()??)))
            .collect()
    }
    pub(super) fn install_effects(&mut self) -> Result<(), Error> {
        let options: [(sys::GhosttyTerminalOption, *const c_void); 13] = [
            (
                sys::GHOSTTY_TERMINAL_OPT_USERDATA,
                self.effects.get().cast(),
            ),
            (sys::GHOSTTY_TERMINAL_OPT_WRITE_PTY, reply as *const c_void),
            (
                sys::GHOSTTY_TERMINAL_OPT_SEMANTIC_PROMPT,
                prompt as *const c_void,
            ),
            (
                sys::GHOSTTY_TERMINAL_OPT_RENDER_HOLD,
                render_hold as *const c_void,
            ),
            (sys::GHOSTTY_TERMINAL_OPT_PWD_CHANGED, pwd as *const c_void),
            (sys::GHOSTTY_TERMINAL_OPT_RESET, reset as *const c_void),
            (sys::GHOSTTY_TERMINAL_OPT_BELL, bell as *const c_void),
            (
                sys::GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
                title as *const c_void,
            ),
            (
                sys::GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE,
                clipboard as *const c_void,
            ),
            (sys::GHOSTTY_TERMINAL_OPT_SIZE, size as *const c_void),
            (
                sys::GHOSTTY_TERMINAL_OPT_COLOR_SCHEME,
                color_scheme as *const c_void,
            ),
            (
                sys::GHOSTTY_TERMINAL_OPT_DEVICE_ATTRIBUTES,
                attributes as *const c_void,
            ),
            (
                sys::GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE_MAX_BYTES,
                ptr::from_ref(&CLIPBOARD_LIMIT).cast(),
            ),
        ];
        for (option, value) in options {
            unsafe {
                self.set(option, value)?;
            }
        }
        Ok(())
    }

    pub fn take_replies(&mut self) -> Vec<u8> {
        mem::take(&mut self.effects.get_mut().replies).into()
    }

    /// Returns events in parser order and the count dropped since the previous drain.
    pub fn take_events(&mut self) -> (Vec<TerminalEvent>, usize) {
        let effects = self.effects.get_mut();
        effects.event_bytes = 0;
        (
            mem::take(&mut effects.events),
            mem::take(&mut effects.dropped_events),
        )
    }

    pub fn callback_panicked(&mut self) -> bool {
        self.effects.get_mut().callback_panicked
    }

    pub fn render_held(&self) -> bool {
        unsafe { (*self.effects.get()).held }
    }
}

// Effects is registered as stable userdata. Callbacks run synchronously on
// the terminal thread and never re-enter the parser. Return to Ghostty before
// reporting a Rust panic so an unwind never crosses the C ABI.
unsafe fn run_callback(userdata: *mut c_void, run: impl FnOnce(&mut Effects)) {
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    if !effects.callback_panicked
        && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(effects))).is_err()
    {
        effects.callback_panicked = true;
    }
}

unsafe extern "C" fn reply(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    unsafe {
        run_callback(userdata, |effects| {
            if len == 0 {
                return;
            }
            let bytes = slice::from_raw_parts(data, len);
            let tail = &bytes[len.saturating_sub(REPLY_LIMIT)..];
            effects
                .replies
                .drain(..(effects.replies.len() + tail.len()).saturating_sub(REPLY_LIMIT));
            effects.replies.extend(tail);
        })
    };
}

unsafe fn copy_string(value: sys::GhosttyString) -> Vec<u8> {
    if value.len == 0 {
        return Vec::new();
    }
    unsafe { slice::from_raw_parts(value.ptr, value.len).to_vec() }
}

unsafe extern "C" fn prompt(
    terminal: sys::GhosttyTerminal,
    userdata: *mut c_void,
    event: *const sys::GhosttyTerminalSemanticPrompt,
) {
    unsafe {
        run_callback(userdata, |effects| {
            let event = &*event;
            let marker = if event.kind == sys::GHOSTTY_SEMANTIC_PROMPT_INPUT_START {
                None
            } else {
                effects.mark(terminal)
            };
            let block_input = !effects.direct_input;
            effects.enqueue(event.command.len.saturating_add(event.error.len), || {
                TerminalEvent::SemanticPrompt {
                    marker,
                    block_input,
                    kind: event.kind,
                    prompt_kind: event.prompt_kind,
                    command: copy_string(event.command),
                    error: copy_string(event.error),
                    exit_code: event.has_exit_code.then_some(event.exit_code),
                }
            });
        })
    };
}

unsafe extern "C" fn pwd(terminal: sys::GhosttyTerminal, userdata: *mut c_void) {
    unsafe {
        run_callback(userdata, |effects| {
            let mut value = sys::GhosttyString {
                ptr: ptr::null(),
                len: 0,
            };
            if sys::ghostty_terminal_get(
                terminal,
                sys::GHOSTTY_TERMINAL_DATA_PWD,
                ptr::from_mut(&mut value).cast(),
            ) == sys::GHOSTTY_SUCCESS
            {
                effects.enqueue(value.len, || TerminalEvent::Pwd(copy_string(value)));
            }
        })
    };
}

unsafe extern "C" fn render_hold(_: sys::GhosttyTerminal, userdata: *mut c_void, held: bool) {
    unsafe {
        run_callback(userdata, |effects| {
            effects.held = held;
            effects.enqueue(0, || TerminalEvent::RenderHold(held));
        })
    };
}

unsafe extern "C" fn reset(_: sys::GhosttyTerminal, userdata: *mut c_void) {
    unsafe {
        run_callback(userdata, |effects| {
            effects.clear_markers();
            effects.footprints.0.clear();
            effects.enqueue(0, || TerminalEvent::Reset);
        })
    };
}

unsafe extern "C" fn bell(_: sys::GhosttyTerminal, userdata: *mut c_void) {
    unsafe {
        run_callback(userdata, |effects| {
            effects.enqueue(0, || TerminalEvent::Bell);
        })
    };
}

unsafe extern "C" fn title(terminal: sys::GhosttyTerminal, userdata: *mut c_void) {
    unsafe {
        run_callback(userdata, |effects| {
            let mut value = sys::GhosttyString {
                ptr: ptr::null(),
                len: 0,
            };
            if sys::ghostty_terminal_get(
                terminal,
                sys::GHOSTTY_TERMINAL_DATA_TITLE,
                ptr::from_mut(&mut value).cast(),
            ) == sys::GHOSTTY_SUCCESS
            {
                effects.enqueue(value.len, || TerminalEvent::Title(copy_string(value)));
            }
        })
    };
}

unsafe extern "C" fn size(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    out: *mut sys::GhosttySizeReportSize,
) -> bool {
    unsafe {
        *out = (*userdata.cast::<Effects>()).size;
    }
    true
}

unsafe extern "C" fn color_scheme(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    out: *mut sys::GhosttyColorScheme,
) -> bool {
    unsafe {
        *out = if (*userdata.cast::<Effects>()).light {
            sys::GHOSTTY_COLOR_SCHEME_LIGHT
        } else {
            sys::GHOSTTY_COLOR_SCHEME_DARK
        };
    }
    true
}

unsafe extern "C" fn attributes(
    _: sys::GhosttyTerminal,
    _: *mut c_void,
    out: *mut sys::GhosttyDeviceAttributes,
) -> bool {
    let mut attrs: sys::GhosttyDeviceAttributes = unsafe { std::mem::zeroed() };
    attrs.primary.conformance_level = 62;
    attrs.primary.features[..2].copy_from_slice(&[22, 52]);
    attrs.primary.num_features = 2;
    attrs.secondary.device_type = 1;
    attrs.secondary.firmware_version = 10;
    unsafe {
        out.write(attrs);
    }
    true
}

unsafe extern "C" fn clipboard(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    write: *const sys::GhosttyClipboardWrite,
) {
    unsafe {
        run_callback(userdata, |effects| {
            let write = &*write;
            // Reply within the callback, after the native clipboard accepted the complete write.
            let result = if write.location != sys::GHOSTTY_CLIPBOARD_LOCATION_STANDARD
                || write.contents_len != 1
            {
                sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_UNSUPPORTED
            } else {
                let content = &*write.contents;
                let mime = if content.mime.len == 0 {
                    &[]
                } else {
                    slice::from_raw_parts(content.mime.ptr, content.mime.len)
                };
                if mime != b"text/plain" && mime != b"text/plain;charset=utf-8" {
                    sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_UNSUPPORTED
                } else if content.data.len == 0 || content.data.len > CLIPBOARD_LIMIT {
                    sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_INVALID_DATA
                } else {
                    let data = slice::from_raw_parts(content.data.ptr, content.data.len);
                    let writer = effects.clipboard_writer.as_mut();
                    match (writer, std::str::from_utf8(data)) {
                        (None, _) => sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_DENIED,
                        (_, Err(_)) => sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_INVALID_DATA,
                        (Some(writer), Ok(text)) => {
                            let accepted =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    writer(text)
                                }));
                            if accepted.is_err() {
                                effects.callback_panicked = true;
                            }
                            if accepted.unwrap_or(false) {
                                sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_SUCCESS
                            } else {
                                sys::GHOSTTY_CLIPBOARD_WRITE_RESULT_IO_ERROR
                            }
                        }
                    }
                }
            };
            if let Some(reply) = write.reply {
                let response = sys::GhosttyClipboardWriteReply {
                    size: size_of::<sys::GhosttyClipboardWriteReply>(),
                    result,
                    remember: false,
                };
                reply(write, &response);
            }
        })
    };
}
