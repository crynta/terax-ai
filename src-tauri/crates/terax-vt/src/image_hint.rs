//! libghostty has no placement for a refused ordinary display, even with
//! q=2. Keep just a bounded display hint at its APC boundaries. Ghostty
//! alone handles payloads, validation, replies and terminal state. Unicode
//! displays need no hint: the actual cells are available after reflow.
use crate::{Cell, Terminal, TrackedCell};
use std::collections::VecDeque;

#[derive(Default)]
pub(super) struct Hints {
    origin: Option<Cell>,
    prefix: Vec<u8>,
    complete: bool,
    pending: Option<Display>,
    pub revision: u64,
}

#[derive(Default)]
struct Display {
    cursor: bool,
    id: u32,
    placement: u32,
    cols: u32,
    rows: u32,
    width: u32,
    height: u32,
}

pub(super) struct Footprint {
    generation: Option<u64>,
    pub id: u32,
    pub placement: u32,
    pub alt: bool,
    pub start: TrackedCell,
    pub cols: u32,
    pub rows: u32,
}

#[derive(Default)]
pub(super) struct Footprints(pub VecDeque<Footprint>);

impl Hints {
    pub fn start(&mut self, origin: Option<Cell>) {
        self.origin = origin;
        self.prefix.clear();
        self.complete = false;
    }

    pub fn extend(&mut self, chunk: &[u8]) {
        if self.complete {
            return;
        }
        if self.prefix.is_empty() && chunk.first().is_some_and(|&b| b != b'G') {
            self.complete = true;
            return;
        }
        let room = 512 - self.prefix.len();
        let data = &chunk[..chunk.len().min(room)];
        let end = memchr::memchr(b';', data).unwrap_or(data.len());
        self.prefix.extend_from_slice(&data[..end]);
        self.complete = end != data.len() || self.prefix.len() == 512;
    }
}

impl Terminal {
    pub(super) fn finish_hint(&mut self) {
        let Some(hints) = self.hints.as_mut() else {
            return;
        };
        let Some(fields) = hints.prefix.strip_prefix(b"G") else {
            return;
        };
        let mut action = b't';
        let mut virtual_cells = false;
        let mut relative = false;
        let mut more = false;
        let mut d = Display::default();
        for field in fields.split(|&b| b == b',') {
            let [key, b'=', value @ ..] = field else {
                continue;
            };
            let number = || {
                std::str::from_utf8(value)
                    .ok()
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or_default()
            };
            match key {
                b'a' => action = value.first().copied().unwrap_or_default(),
                b'U' => virtual_cells = value == b"1",
                b'P' => relative = number() != 0,
                b'm' => more = value == b"1",
                b'i' => d.id = number(),
                b'p' => d.placement = number(),
                b'c' => d.cols = number(),
                b'r' => d.rows = number(),
                b's' => d.width = number(),
                b'v' => d.height = number(),
                _ => {}
            }
        }
        hints.prefix.clear();
        if !matches!(action, b't' | b'T') {
            hints.pending = None;
        }
        if action == b'q' {
            return;
        }
        hints.revision = hints.revision.wrapping_add(1);
        let alt = self.alternate_screen().unwrap_or(false);
        if action == b'd' {
            self.effects.get_mut().footprints.0.retain(|p| {
                p.alt != alt
                    || (d.id != 0
                        && (p.id != d.id || (d.placement != 0 && p.placement != d.placement)))
            });
            return;
        }
        let hints = self.hints.as_mut().unwrap();
        if let Some(first) = hints.pending.take() {
            d = first;
        } else {
            d.cursor = matches!(action, b'T' | b'p') && !virtual_cells && !relative;
        }
        if more && matches!(action, b't' | b'T') {
            hints.pending = Some(d);
            return;
        }
        let origin = hints.origin;
        let generation = self.picture_generation(d.id);
        // Only a completed replacement removes the old placements. Appending
        // another placement with a=p keeps the existing ones.
        if matches!(action, b't' | b'T') && generation.is_some() {
            self.footprints()
                .retain(|p| p.alt != alt || p.id != d.id || p.generation == generation);
        }
        if !d.cursor {
            return;
        }
        let Some(origin) = origin else { return };
        let size = self.effects.get_mut().size;
        let Ok(start) = self.track(origin) else {
            return;
        };
        let extent = |cells: u32, pixels: u32, unit: u32, default: u32, max: u16| {
            let n = if cells > 0 {
                cells
            } else if pixels > 0 {
                pixels.div_ceil(unit.max(1))
            } else {
                default
            };
            n.min(u32::from(max))
        };
        let cols = extent(d.cols, d.width, size.cell_width, 24, size.columns);
        let rows = extent(d.rows, d.height, size.cell_height, 3, size.rows);
        let pins = &mut self.effects.get_mut().footprints.0;
        if pins.len() == 1024 {
            pins.pop_front();
        }
        pins.push_back(Footprint {
            generation,
            id: d.id,
            placement: d.placement,
            alt,
            start,
            cols,
            rows,
        });
    }

    fn picture_generation(&self, id: u32) -> Option<u64> {
        use terax_vt_sys::*;
        if id == 0 {
            return None;
        }
        let mut graphics: GhosttyKittyGraphics = std::ptr::null_mut();
        let mut generation = 0u64;
        // Both handles are borrowed only during this lookup, after the APC ends.
        unsafe {
            crate::check(ghostty_terminal_get(
                self.raw(),
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                std::ptr::from_mut(&mut graphics).cast(),
            ))
            .ok()?;
            let image = ghostty_kitty_graphics_image(graphics, id);
            if image.is_null() {
                return None;
            }
            crate::check(ghostty_kitty_graphics_image_get(
                image,
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION,
                std::ptr::from_mut(&mut generation).cast(),
            ))
            .ok()?;
        }
        Some(generation)
    }

    pub(super) fn erase_picture_hints(&mut self, history_only: bool) {
        if self.footprints().is_empty() {
            return;
        }
        let (Ok(alt), Ok(history)) = (self.alternate_screen(), self.scrollback_rows()) else {
            return;
        };
        self.footprints().retain(|p| {
            if p.alt != alt {
                return true;
            }
            let Ok(Some(cell)) = p.start.position() else {
                return false;
            };
            if history_only {
                cell.row as usize >= history
            } else {
                cell.row.saturating_add(p.rows) as usize <= history
            }
        });
        if let Some(hints) = &mut self.hints {
            hints.revision = hints.revision.wrapping_add(1);
        }
    }

    pub(super) fn image_metrics(&mut self) -> (u32, u32, u16) {
        let size = self.effects.get_mut().size;
        (size.cell_width.max(1), size.cell_height.max(1), size.rows)
    }
    pub(super) fn footprints(&mut self) -> &mut VecDeque<Footprint> {
        &mut self.effects.get_mut().footprints.0
    }
}
