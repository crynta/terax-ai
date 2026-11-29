use std::{collections::VecDeque, ffi::c_void, mem, ptr, slice};
use terax_vt_sys as sys;

use crate::{Error, Terminal};

const REPLY_LIMIT: usize = 256 * 1024;
const EVENT_PAYLOAD_LIMIT: usize = 256 * 1024;
const EVENT_BUFFER_LIMIT: usize = 320 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum TerminalEvent {
    SemanticPrompt {
        kind: sys::GhosttySemanticPromptKind,
        prompt_kind: sys::GhosttySemanticPromptPromptKind,
        command: Vec<u8>,
        error: Vec<u8>,
        exit_code: Option<i32>,
    },
    Pwd(Vec<u8>),
    RenderHold(bool),
    Reset,
}

#[derive(Default)]
pub(super) struct Effects {
    replies: VecDeque<u8>,
    events: Vec<TerminalEvent>,
    event_bytes: usize,
    dropped_events: usize,
    held: bool,
}

impl Effects {
    fn enqueue(&mut self, bytes: usize, event: impl FnOnce() -> TerminalEvent) {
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
    pub(super) fn install_effects(&mut self) -> Result<(), Error> {
        let options: [(sys::GhosttyTerminalOption, *const c_void); 6] = [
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

    pub fn render_held(&self) -> bool {
        unsafe { (*self.effects.get()).held }
    }
}

// Each callback is registered with the stable Effects pointer above. The
// terminal is single-threaded and the callbacks never re-enter the parser.
unsafe extern "C" fn reply(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if len == 0 {
        return;
    }
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    let bytes = unsafe { slice::from_raw_parts(data, len) };
    let tail = &bytes[len.saturating_sub(REPLY_LIMIT)..];
    effects
        .replies
        .drain(..(effects.replies.len() + tail.len()).saturating_sub(REPLY_LIMIT));
    effects.replies.extend(tail);
}

unsafe fn copy_string(value: sys::GhosttyString) -> Vec<u8> {
    if value.len == 0 {
        return Vec::new();
    }
    unsafe { slice::from_raw_parts(value.ptr, value.len).to_vec() }
}

unsafe extern "C" fn prompt(
    _: sys::GhosttyTerminal,
    userdata: *mut c_void,
    event: *const sys::GhosttyTerminalSemanticPrompt,
) {
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    let event = unsafe { &*event };
    effects.enqueue(event.command.len.saturating_add(event.error.len), || {
        TerminalEvent::SemanticPrompt {
            kind: event.kind,
            prompt_kind: event.prompt_kind,
            command: unsafe { copy_string(event.command) },
            error: unsafe { copy_string(event.error) },
            exit_code: event.has_exit_code.then_some(event.exit_code),
        }
    });
}

unsafe extern "C" fn pwd(terminal: sys::GhosttyTerminal, userdata: *mut c_void) {
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    let mut value = sys::GhosttyString {
        ptr: ptr::null(),
        len: 0,
    };
    if unsafe {
        sys::ghostty_terminal_get(
            terminal,
            sys::GHOSTTY_TERMINAL_DATA_PWD,
            ptr::from_mut(&mut value).cast(),
        )
    } == sys::GHOSTTY_SUCCESS
    {
        effects.enqueue(value.len, || {
            TerminalEvent::Pwd(unsafe { copy_string(value) })
        });
    }
}

unsafe extern "C" fn render_hold(_: sys::GhosttyTerminal, userdata: *mut c_void, held: bool) {
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    effects.held = held;
    effects.enqueue(0, || TerminalEvent::RenderHold(held));
}

unsafe extern "C" fn reset(_: sys::GhosttyTerminal, userdata: *mut c_void) {
    let effects = unsafe { &mut *userdata.cast::<Effects>() };
    effects.enqueue(0, || TerminalEvent::Reset);
}
