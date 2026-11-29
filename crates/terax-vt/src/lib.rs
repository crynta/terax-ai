mod effects;
pub mod frame;
pub mod render;
mod text;

pub use effects::TerminalEvent;
pub use render::RenderBridge;
pub use text::{Cell, TrackedCell};

use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::UnsafeCell, ffi::c_void, fmt, ptr};
use terax_vt_sys as sys;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(sys::GhosttyResult);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "libghostty-vt returned {}", self.0)
    }
}
impl std::error::Error for Error {}

fn check(result: sys::GhosttyResult) -> Result<(), Error> {
    if result == sys::GHOSTTY_SUCCESS {
        Ok(())
    } else {
        Err(Error(result))
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct Terminal {
    identity: u64,
    raw: sys::GhosttyTerminal,
    // C callbacks run synchronously on this terminal's thread. The box keeps
    // userdata stable when the Rust handle moves. No borrow spans a C call.
    effects: Box<UnsafeCell<effects::Effects>>,
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe { sys::ghostty_terminal_free(self.raw) };
    }
}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        unsafe { check(sys::ghostty_terminal_new(ptr::null(), &mut raw, cols, rows))? };
        let mut terminal = Self {
            raw,
            effects: Box::default(),
            identity: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        terminal.set_scrollback_limits(8 * 1024 * 1024, scrollback_lines)?;
        terminal.set_colors([255; 3], [0; 3], [255; 3])?;
        terminal.install_effects()?;
        Ok(terminal)
    }

    pub(crate) fn render_identity(&self) -> u64 {
        self.identity
    }

    pub(crate) fn raw(&self) -> sys::GhosttyTerminal {
        self.raw
    }

    // The caller must pair each option with its declared C input type.
    unsafe fn set(
        &mut self,
        option: sys::GhosttyTerminalOption,
        value: *const c_void,
    ) -> Result<(), Error> {
        unsafe { check(sys::ghostty_terminal_set(self.raw, option, value)) }
    }

    pub fn set_colors(
        &mut self,
        foreground: [u8; 3],
        background: [u8; 3],
        cursor: [u8; 3],
    ) -> Result<(), Error> {
        for (option, [r, g, b]) in [
            (sys::GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND, foreground),
            (sys::GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND, background),
            (sys::GHOSTTY_TERMINAL_OPT_COLOR_CURSOR, cursor),
        ] {
            let color = sys::GhosttyColorRgb { r, g, b };
            unsafe {
                self.set(option, ptr::from_ref(&color).cast())?;
            }
        }
        Ok(())
    }

    pub fn set_scrollback_limits(&mut self, bytes: usize, lines: usize) -> Result<(), Error> {
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                ptr::from_ref(&bytes).cast(),
            )?;
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                ptr::from_ref(&lines).cast(),
            )
        }
    }

    pub fn scrollback_rows(&self) -> Result<usize, Error> {
        let mut rows = 0usize;
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_SCROLLBACK_ROWS,
                ptr::from_mut(&mut rows).cast(),
            ))?;
        }
        Ok(rows)
    }

    pub fn write(&mut self, bytes: &[u8]) {
        unsafe { sys::ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) };
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), Error> {
        unsafe { check(sys::ghostty_terminal_resize(self.raw, cols, rows, 1, 1)) }
    }

    pub fn mode(&self, number: u16, ansi: bool) -> Result<bool, Error> {
        if number > 0x7fff {
            return Err(Error(sys::GHOSTTY_INVALID_VALUE));
        }
        let mut mode = sys::GhosttyTerminalModeConfig {
            mode: number | (u16::from(ansi) << 15),
            value: false,
        };
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_MODE,
                ptr::from_mut(&mut mode).cast(),
            ))?;
        }
        Ok(mode.value)
    }

    pub fn encode_key(
        &self,
        key: sys::GhosttyKey,
        action: sys::GhosttyKeyAction,
        mods: sys::GhosttyMods,
        text: &str,
    ) -> Result<Vec<u8>, Error> {
        let mut encoder = ptr::null_mut();
        let mut event = ptr::null_mut();
        unsafe {
            check(sys::ghostty_key_encoder_new(ptr::null(), &mut encoder))?;
            let result = (|| {
                check(sys::ghostty_key_event_new(ptr::null(), &mut event))?;
                check(sys::ghostty_key_encoder_set_from_terminal(
                    encoder, self.raw,
                ))?;
                check(sys::ghostty_key_event_set_key(event, key))?;
                check(sys::ghostty_key_event_set_action(event, action))?;
                check(sys::ghostty_key_event_set_mods(event, mods))?;
                check(sys::ghostty_key_event_set_utf8(
                    event,
                    byte_string(text.as_bytes()),
                ))?;
                read_buffer(|buf, cap, written| {
                    sys::ghostty_key_encoder_encode(encoder, event, buf, cap, written)
                })
            })();
            sys::ghostty_key_event_free(event);
            sys::ghostty_key_encoder_free(encoder);
            result
        }
    }
}

fn byte_string(bytes: &[u8]) -> sys::GhosttyString {
    sys::GhosttyString {
        ptr: bytes.as_ptr(),
        len: bytes.len(),
    }
}

fn read_buffer(
    mut fill: impl FnMut(*mut u8, usize, &mut usize) -> sys::GhosttyResult,
) -> Result<Vec<u8>, Error> {
    let mut len = 0;
    let result = fill(ptr::null_mut(), 0, &mut len);
    if result != sys::GHOSTTY_OUT_OF_SPACE {
        check(result)?;
    }
    if len == 0 {
        return Ok(Vec::new());
    }
    let mut bytes = vec![0; len];
    check(fill(bytes.as_mut_ptr(), bytes.len(), &mut len))?;
    bytes.truncate(len);
    Ok(bytes)
}

#[cfg(test)]
#[path = "tests/terminal.rs"]
mod tests;
