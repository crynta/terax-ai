use crate::{Error, Terminal, check};
use std::ptr;
use terax_vt_sys as sys;

impl Terminal {
    pub fn kitty_flags(&self) -> Result<u8, Error> {
        let mut flags = 0u8;
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_KITTY_KEYBOARD_FLAGS,
                ptr::from_mut(&mut flags).cast(),
            ))?
        };
        Ok(flags)
    }

    pub fn scroll_position(&self) -> Result<(usize, usize), Error> {
        let mut bar = sys::GhosttyTerminalScrollbar {
            total: 0,
            offset: 0,
            len: 0,
        };
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                ptr::from_mut(&mut bar).cast(),
            ))?
        };
        let history = bar.total.saturating_sub(bar.len);
        Ok((
            history.saturating_sub(bar.offset) as usize,
            history as usize,
        ))
    }

    pub fn scroll_to(&mut self, offset: usize) -> Result<(), Error> {
        let (_, history) = self.scroll_position()?;
        let behavior = sys::GhosttyTerminalScrollViewport {
            tag: sys::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
            value: sys::GhosttyTerminalScrollViewportValue {
                row: history.saturating_sub(offset),
            },
        };
        unsafe { check(sys::ghostty_terminal_scroll_viewport(self.raw, behavior)) }
    }

    pub fn scroll_by(&mut self, lines: i32) -> Result<(), Error> {
        let behavior = sys::GhosttyTerminalScrollViewport {
            tag: sys::GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
            value: sys::GhosttyTerminalScrollViewportValue {
                delta: lines as isize,
            },
        };
        unsafe { check(sys::ghostty_terminal_scroll_viewport(self.raw, behavior)) }
    }

    pub fn set_pixel_size(&mut self, width: u32, height: u32) -> Result<(), Error> {
        let size = self.effects.get_mut().size;
        self.resize_pixels(size.columns, size.rows, width, height)
    }

    pub fn resize_pixels(
        &mut self,
        cols: u16,
        rows: u16,
        width: u32,
        height: u32,
    ) -> Result<(), Error> {
        if cols == 0 || rows == 0 {
            return Err(Error(sys::GHOSTTY_INVALID_VALUE));
        }
        let cell_width = (width / u32::from(cols)).max(1);
        let cell_height = (height / u32::from(rows)).max(1);
        unsafe {
            check(sys::ghostty_terminal_resize(
                self.raw,
                cols,
                rows,
                cell_width,
                cell_height,
            ))?;
        }
        self.effects.get_mut().size = sys::GhosttySizeReportSize {
            columns: cols,
            rows,
            cell_width,
            cell_height,
        };
        Ok(())
    }

    pub fn set_cursor_options(&mut self, style: &str, blinking: bool) -> Result<(), Error> {
        let style = match style {
            "block" => sys::GHOSTTY_CURSOR_STYLE_BLOCK,
            "bar" => sys::GHOSTTY_CURSOR_STYLE_BAR,
            "underline" => sys::GHOSTTY_CURSOR_STYLE_UNDERLINE,
            _ => return Err(Error(sys::GHOSTTY_INVALID_VALUE)),
        };
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                ptr::from_ref(&style).cast(),
            )?;
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                ptr::from_ref(&blinking).cast(),
            )
        }
    }

    pub fn set_palette(&mut self, colors: &[[u8; 3]]) -> Result<(), Error> {
        if colors.len() > 256 {
            return Err(Error(sys::GHOSTTY_INVALID_VALUE));
        }
        let mut palette = [sys::GhosttyColorRgb { r: 0, g: 0, b: 0 }; 256];
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_COLOR_PALETTE_DEFAULT,
                palette.as_mut_ptr().cast(),
            ))?
        };
        for (entry, &[r, g, b]) in palette.iter_mut().zip(colors) {
            *entry = sys::GhosttyColorRgb { r, g, b };
        }
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                palette.as_ptr().cast(),
            )
        }
    }

    pub fn clear(&mut self) -> Result<(), Error> {
        let (col, row) = cursor(self.raw)?;
        self.select(None)?;
        if row != 0 {
            self.write(format!("\x1b[{row}S").as_bytes());
        }
        self.write(format!("\x1b[1;{}H\x1b[0J\x1b[3J", u32::from(col) + 1).as_bytes());
        if self.saw_apc {
            self.footprints().clear();
            self.image_limit(0)?;
            self.image_limit(crate::image_memory::SCREEN)?;
        }
        self.effects.get_mut().clear_markers();
        Ok(())
    }
}

pub(super) fn cursor(raw: sys::GhosttyTerminal) -> Result<(u16, u16), Error> {
    let (mut x, mut y) = (0u16, 0u16);
    unsafe {
        check(sys::ghostty_terminal_get(
            raw,
            sys::GHOSTTY_TERMINAL_DATA_CURSOR_X,
            ptr::from_mut(&mut x).cast(),
        ))?;
        check(sys::ghostty_terminal_get(
            raw,
            sys::GHOSTTY_TERMINAL_DATA_CURSOR_Y,
            ptr::from_mut(&mut y).cast(),
        ))?;
    }
    Ok((x, y))
}

impl Terminal {
    pub fn cursor_position(&self) -> Result<(u16, u16), Error> {
        cursor(self.raw)
    }

    pub fn alternate_screen(&self) -> Result<bool, Error> {
        let mut screen = sys::GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        unsafe {
            check(sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                ptr::from_mut(&mut screen).cast(),
            ))?;
        }
        Ok(screen == sys::GHOSTTY_TERMINAL_SCREEN_ALTERNATE)
    }

    /// Only escape-coded Kitty presses have matching releases. The decision
    /// belongs to the encoder that saw the application's modes at keydown.
    pub fn encode_input_key(
        &mut self,
        key: u32,
        action: u32,
        mods: u16,
        text: &str,
        base: u32,
    ) -> Result<Vec<u8>, Error> {
        let index = usize::try_from(key).map_err(|_| Error(sys::GHOSTTY_INVALID_VALUE))?;
        let pressed = self
            .escaped_keys
            .get_mut(index)
            .ok_or(Error(sys::GHOSTTY_INVALID_VALUE))?;
        if action == sys::GHOSTTY_KEY_ACTION_RELEASE && !std::mem::take(pressed) {
            return Ok(Vec::new());
        }
        let mut bytes = self.encode_key_event(key, action, mods, text, base)?;
        if action != sys::GHOSTTY_KEY_ACTION_RELEASE {
            self.escaped_keys[index] = bytes.first() == Some(&0x1b);
        }
        if action == sys::GHOSTTY_KEY_ACTION_PRESS && self.kitty_flags()? & 2 != 0 {
            canonical_press(&mut bytes);
        }
        Ok(bytes)
    }
}

fn canonical_press(bytes: &mut Vec<u8>) {
    let Some((&last, body)) = bytes.split_last() else {
        return;
    };
    if !(last.is_ascii_uppercase() || last == b'~') {
        return;
    }
    let Some(params) = body
        .strip_prefix(b"\x1b[")
        .and_then(|v| v.strip_suffix(b":1"))
    else {
        return;
    };
    let Some(separator) = params.iter().position(|b| *b == b';') else {
        return;
    };
    let (key, tail) = params.split_at(separator);
    let mods = &tail[1..];
    if key.is_empty() || mods.is_empty() || !key.iter().chain(mods).all(u8::is_ascii_digit) {
        return;
    }
    let end = if mods != b"1" {
        2 + params.len()
    } else if key == b"1" && last != b'~' {
        2
    } else {
        2 + key.len()
    };
    bytes.truncate(end);
    bytes.push(last);
}
