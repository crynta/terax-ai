mod controls;
mod effects;
pub mod frame;
mod image_hint;
mod image_memory;
mod image_png;
pub mod render;
mod shell_markers;
mod text;

pub use effects::TerminalEvent;
pub use render::RenderBridge;
pub use text::{Cell, Search, SearchMatch, TrackedCell};

use std::sync::atomic::{AtomicU64, Ordering};
use std::{cell::UnsafeCell, ffi::c_void, fmt, ptr};
use terax_vt_sys as sys;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Error(sys::GhosttyResult);

impl Error {
    pub fn is_invalid_value(self) -> bool {
        self.0 == sys::GHOSTTY_INVALID_VALUE
    }
}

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

/// Only an explicit rejection leaves the previous terminal colour intact.
pub fn rejects_color(value: &[u8]) -> bool {
    let mut rgb = sys::GhosttyColorRgb { r: 0, g: 0, b: 0 };
    // SAFETY: the parser only reads this slice and writes the result during the call.
    let result = unsafe { sys::ghostty_color_parse(value.as_ptr().cast(), value.len(), &mut rgb) };
    result == sys::GHOSTTY_INVALID_VALUE
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub struct Terminal {
    hints: Option<Box<image_hint::Hints>>,
    in_apc: bool,
    saw_apc: bool,
    identity: u64,
    selection_pins: Option<[TrackedCell; 2]>,
    shell_prefix: Vec<u8>,
    escaped_keys: [bool; sys::GHOSTTY_KEY_PASTE as usize + 1],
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
        image_png::install()?;
        let mut raw = ptr::null_mut();
        unsafe {
            check(sys::ghostty_terminal_new(
                image_memory::allocator(),
                &mut raw,
                cols,
                rows,
            ))?
        };
        let mut terminal = Self {
            raw,
            hints: None,
            in_apc: false,
            saw_apc: false,
            selection_pins: None,
            shell_prefix: Vec::new(),
            escaped_keys: [false; sys::GHOSTTY_KEY_PASTE as usize + 1],
            effects: Box::default(),
            identity: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        };
        terminal.configure_images()?;
        terminal.set_scrollback_limits(8 * 1024 * 1024, scrollback_lines)?;
        terminal.set_colors([255; 3], [0; 3], [255; 3])?;
        terminal.install_effects()?;
        let terminfo = byte_string(b"xterm-ghostty");
        unsafe {
            terminal.set(
                sys::GHOSTTY_TERMINAL_OPT_TERMINFO_NAME,
                ptr::from_ref(&terminfo).cast(),
            )?;
        }
        terminal.effects.get_mut().size.columns = cols;
        terminal.effects.get_mut().size.rows = rows;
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
        let [r, g, b] = background.map(u32::from);
        self.effects.get_mut().light = r * 2126 + g * 7152 + b * 722 >= 1_275_000;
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

    pub fn write(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            bytes = &bytes[self.write_step(bytes)..];
        }
    }

    /// Consume through at most one APC end. The caller can release its
    /// terminal lock here before parsing any more images in the same read.
    pub fn write_step(&mut self, bytes: &[u8]) -> usize {
        if self.effects.get_mut().markers_enabled() {
            self.write_block_bytes(bytes)
        } else {
            self.write_raw(bytes)
        }
    }

    pub fn resize(&mut self, cols: u16, rows: u16) -> Result<(), Error> {
        let size = self.effects.get_mut().size;
        unsafe {
            check(sys::ghostty_terminal_resize(
                self.raw,
                cols,
                rows,
                size.cell_width,
                size.cell_height,
            ))?
        };
        self.effects.get_mut().size.columns = cols;
        self.effects.get_mut().size.rows = rows;
        Ok(())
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
        self.encode_key_event(key, action, mods, text, 0)
    }

    pub fn encode_key_event(
        &self,
        key: u32,
        action: u32,
        mods: u16,
        text: &str,
        base: u32,
    ) -> Result<Vec<u8>, Error> {
        if key > sys::GHOSTTY_KEY_PASTE
            || action > sys::GHOSTTY_KEY_ACTION_REPEAT
            || char::from_u32(base).is_none()
        {
            return Err(Error(sys::GHOSTTY_INVALID_VALUE));
        }
        let mut encoder = ptr::null_mut();
        let mut event = ptr::null_mut();
        unsafe {
            check(sys::ghostty_key_encoder_new(ptr::null(), &mut encoder))?;
            let result = (|| {
                check(sys::ghostty_key_event_new(ptr::null(), &mut event))?;
                // ConPTY sets mode 9001 even for apps that request raw VT input.
                // The PTY's pipes cannot report the console input mode.
                check(sys::ghostty_key_encoder_set_from_terminal(
                    encoder, self.raw,
                ))?;
                // The window already decided whether Option types a character
                // or is Alt. macOS builds drop the escape prefix without this.
                check(sys::ghostty_key_encoder_set(
                    encoder,
                    sys::GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT,
                    ptr::from_ref(&sys::GHOSTTY_OPTION_AS_ALT_TRUE).cast(),
                ))?;
                check(sys::ghostty_key_event_set_key(event, key))?;
                check(sys::ghostty_key_event_set_action(event, action))?;
                check(sys::ghostty_key_event_set_mods(event, mods))?;
                check(sys::ghostty_key_event_set_unshifted_codepoint(event, base))?;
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

#[cfg(test)]
#[path = "tests/corpus.rs"]
mod corpus;
