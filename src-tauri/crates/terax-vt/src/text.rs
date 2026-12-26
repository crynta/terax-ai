use std::{mem::MaybeUninit, ptr};
use terax_vt_sys as sys;

use crate::{Error, Terminal, byte_string, check, read_buffer};

/// Zero-based column and row in the active screen's full buffer (including history).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Cell {
    pub col: u16,
    pub row: u32,
}

impl Cell {
    fn point(self) -> sys::GhosttyPoint {
        sys::GhosttyPoint {
            tag: sys::GHOSTTY_POINT_TAG_SCREEN,
            value: sys::GhosttyPointValue {
                coordinate: sys::GhosttyPointCoordinate {
                    x: self.col,
                    y: self.row,
                },
            },
        }
    }
}

pub struct TrackedCell(pub(super) sys::GhosttyTrackedGridRef);
impl Drop for TrackedCell {
    fn drop(&mut self) {
        unsafe { sys::ghostty_tracked_grid_ref_free(self.0) };
    }
}

impl TrackedCell {
    fn has_value(&self) -> bool {
        unsafe { sys::ghostty_tracked_grid_ref_has_value(self.0) }
    }

    pub fn position(&self) -> Result<Option<Cell>, Error> {
        let mut out = MaybeUninit::uninit();
        unsafe {
            let result = sys::ghostty_tracked_grid_ref_point(
                self.0,
                sys::GHOSTTY_POINT_TAG_SCREEN,
                out.as_mut_ptr(),
            );
            if result == sys::GHOSTTY_NO_VALUE {
                return Ok(None);
            }
            check(result)?;
            let p = out.assume_init();
            Ok(Some(Cell { col: p.x, row: p.y }))
        }
    }
}

impl Terminal {
    pub fn track(&mut self, cell: Cell) -> Result<TrackedCell, Error> {
        let mut tracked = ptr::null_mut();
        unsafe {
            check(sys::ghostty_terminal_grid_ref_track(
                self.raw,
                cell.point(),
                &mut tracked,
            ))?;
        }
        Ok(TrackedCell(tracked))
    }

    fn grid_ref(&self, cell: Cell) -> Result<sys::GhosttyGridRef, Error> {
        let mut grid = MaybeUninit::uninit();
        unsafe {
            check(sys::ghostty_terminal_grid_ref(
                self.raw,
                cell.point(),
                grid.as_mut_ptr(),
            ))?;
            Ok(grid.assume_init())
        }
    }

    fn cell_from_ref(&self, grid: &sys::GhosttyGridRef) -> Option<Cell> {
        let mut out = MaybeUninit::<sys::GhosttyPointCoordinate>::uninit();
        let result = unsafe {
            sys::ghostty_terminal_point_from_grid_ref(
                self.raw,
                grid,
                sys::GHOSTTY_POINT_TAG_SCREEN,
                out.as_mut_ptr(),
            )
        };
        (result == sys::GHOSTTY_SUCCESS).then(|| {
            let out = unsafe { out.assume_init() };
            Cell {
                col: out.x,
                row: out.y,
            }
        })
    }

    fn selection(&self, start: Cell, end: Cell) -> Result<sys::GhosttySelection, Error> {
        Ok(sys::GhosttySelection {
            start: self.grid_ref(start)?,
            end: self.grid_ref(end)?,
            rectangle: false,
        })
    }

    pub fn current_selection(&mut self) -> Result<Option<(Cell, Cell, bool)>, Error> {
        // The snapshot clamps pruned endpoints to (0, 0). Only tracked
        // references distinguish that from a real selection of the first cell.
        if let Some([start, end]) = &self.selection_pins
            && !start.has_value()
            && !end.has_value()
        {
            self.select(None)?;
            return Ok(None);
        }
        let mut out = MaybeUninit::<sys::GhosttySelection>::uninit();
        let result = unsafe {
            sys::ghostty_terminal_get(
                self.raw,
                sys::GHOSTTY_TERMINAL_DATA_SELECTION,
                out.as_mut_ptr().cast(),
            )
        };
        if result == sys::GHOSTTY_NO_VALUE {
            self.selection_pins = None;
            return Ok(None);
        }
        check(result)?;
        let out = unsafe { out.assume_init() };
        Ok(self
            .cell_from_ref(&out.start)
            .zip(self.cell_from_ref(&out.end))
            .map(|(start, end)| (start, end, out.rectangle)))
    }

    pub fn cell_text(&self, cell: Cell) -> Result<String, Error> {
        let grid = self.grid_ref(cell)?;
        let mut points = [0; 32];
        let mut len = 0usize;
        let result = unsafe {
            sys::ghostty_grid_ref_graphemes(&grid, points.as_mut_ptr(), points.len(), &mut len)
        };
        if result == sys::GHOSTTY_OUT_OF_SPACE {
            let mut points = vec![0; len.min(1024)];
            let result = unsafe {
                sys::ghostty_grid_ref_graphemes(&grid, points.as_mut_ptr(), points.len(), &mut len)
            };
            if result == sys::GHOSTTY_OUT_OF_SPACE {
                return Ok(String::from(char::REPLACEMENT_CHARACTER));
            }
            check(result)?;
            if points.first() == Some(&0x10eeee) {
                return Ok(String::new());
            }
            return Ok(points[..len]
                .iter()
                .filter_map(|&cp| char::from_u32(cp))
                .collect());
        }
        check(result)?;
        if len > 0 {
            if points.first() == Some(&0x10eeee) {
                return Ok(String::new());
            }
            return Ok(points[..len]
                .iter()
                .filter_map(|&cp| char::from_u32(cp))
                .collect());
        }
        let mut cell = MaybeUninit::uninit();
        let mut wide = sys::GHOSTTY_CELL_WIDE_NARROW;
        unsafe {
            check(sys::ghostty_grid_ref_cell(&grid, cell.as_mut_ptr()))?;
            check(sys::ghostty_cell_get(
                cell.assume_init(),
                sys::GHOSTTY_CELL_DATA_WIDE,
                ptr::from_mut(&mut wide).cast(),
            ))?;
        }
        Ok(if wide == sys::GHOSTTY_CELL_WIDE_SPACER_TAIL {
            String::new()
        } else {
            " ".into()
        })
    }

    pub fn select(&mut self, range: Option<(Cell, Cell)>) -> Result<(), Error> {
        self.select_rectangle(range, false)
    }

    pub fn select_rectangle(
        &mut self,
        range: Option<(Cell, Cell)>,
        rectangle: bool,
    ) -> Result<(), Error> {
        let pins = match range {
            Some((start, end)) => Some([self.track(start)?, self.track(end)?]),
            None => None,
        };
        let selection = range
            .map(|(start, end)| {
                self.selection(start, end)
                    .map(|selection| sys::GhosttySelection {
                        rectangle,
                        ..selection
                    })
            })
            .transpose()?;
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_SELECTION,
                selection
                    .as_ref()
                    .map_or(ptr::null(), |sel| ptr::from_ref(sel).cast()),
            )?;
        }
        self.selection_pins = pins;
        Ok(())
    }

    pub fn text(&self, start: Cell, end: Cell) -> Result<Vec<u8>, Error> {
        self.text_rectangle(start, end, false)
    }

    pub fn text_rectangle(
        &self,
        start: Cell,
        end: Cell,
        rectangle: bool,
    ) -> Result<Vec<u8>, Error> {
        let mut formatter = ptr::null_mut();
        unsafe {
            check(sys::ghostty_formatter_terminal_new(
                ptr::null(),
                &mut formatter,
                self.raw,
            ))?;
            let result = (|| {
                let unwrap = !rectangle;
                check(sys::ghostty_formatter_set(
                    formatter,
                    sys::GHOSTTY_FORMATTER_OPT_UNWRAP,
                    ptr::from_ref(&unwrap).cast(),
                ))?;
                let format = |start, end| {
                    let selection = sys::GhosttySelection {
                        rectangle,
                        ..self.selection(start, end)?
                    };
                    check(sys::ghostty_formatter_set(
                        formatter,
                        sys::GHOSTTY_FORMATTER_OPT_SELECTION,
                        ptr::from_ref(&selection).cast(),
                    ))?;
                    read_buffer(|buf, cap, written| {
                        sys::ghostty_formatter_format_buf(formatter, buf, cap, written)
                    })
                };
                if !rectangle || start.row == end.row {
                    return format(start, end);
                }

                // libghostty can omit separators at page boundaries and skip
                // blank rows. Keep using its glyph handling within each row.
                let first = start.row.min(end.row);
                let mut text = Vec::new();
                for row in first..=start.row.max(end.row) {
                    if row != first {
                        text.push(b'\n');
                    }
                    text.extend(format(Cell { row, ..start }, Cell { row, ..end })?);
                }
                Ok(text)
            })();
            sys::ghostty_formatter_free(formatter);
            result.map(|text| {
                use unicode_segmentation::UnicodeSegmentation;
                if memchr::memchr(0xf4, &text).is_some() {
                    String::from_utf8_lossy(&text)
                        .graphemes(true)
                        .filter(|s| !s.contains('\u{10eeee}'))
                        .collect::<String>()
                        .into_bytes()
                } else {
                    text
                }
            })
        }
    }

    pub fn count_matches(&mut self, needle: &str) -> Result<usize, Error> {
        let mut search = ptr::null_mut();
        let needle = if needle.contains('\u{10eeee}') {
            ""
        } else {
            needle
        };
        let needle = byte_string(needle.as_bytes());
        unsafe {
            check(sys::ghostty_search_new(ptr::null(), &mut search, self.raw))?;
            let result = (|| {
                check(sys::ghostty_search_set(
                    search,
                    sys::GHOSTTY_SEARCH_OPT_NEEDLE,
                    ptr::from_ref(&needle).cast(),
                ))?;
                check(sys::ghostty_search_run(search))?;
                let mut count = 0usize;
                check(sys::ghostty_search_get(
                    search,
                    sys::GHOSTTY_SEARCH_DATA_TOTAL_MATCHES,
                    ptr::from_mut(&mut count).cast(),
                ))?;
                Ok(count)
            })();
            sys::ghostty_search_free(search);
            result
        }
    }
}

pub struct Search {
    raw: sys::GhosttySearch,
    terminal: u64,
}

impl Drop for Search {
    fn drop(&mut self) {
        // The native handle is detached automatically if the terminal has dropped.
        unsafe { sys::ghostty_search_free(self.raw) };
    }
}

pub struct SearchMatch {
    pub start: Cell,
    pub end: Cell,
    pub selected: bool,
}

impl Search {
    pub fn new(terminal: &mut Terminal) -> Result<Self, Error> {
        let mut raw = ptr::null_mut();
        unsafe { check(sys::ghostty_search_new(ptr::null(), &mut raw, terminal.raw))? };
        Ok(Self {
            raw,
            terminal: terminal.render_identity(),
        })
    }

    pub fn set_needle(&mut self, needle: &str) -> Result<(), Error> {
        let needle = if needle.contains('\u{10eeee}') {
            ""
        } else {
            needle
        };
        let needle = byte_string(needle.as_bytes());
        unsafe {
            check(sys::ghostty_search_set(
                self.raw,
                sys::GHOSTTY_SEARCH_OPT_NEEDLE,
                ptr::from_ref(&needle).cast(),
            ))
        }
    }

    pub fn step(&mut self, changed: bool) -> Result<bool, Error> {
        let mut status = self
            .data(sys::GHOSTTY_SEARCH_DATA_STATUS)?
            .unwrap_or_default();
        unsafe {
            if changed || status == sys::GHOSTTY_SEARCH_STATUS_FEED_REQUIRED {
                check(sys::ghostty_search_feed(self.raw))?;
            }
            check(sys::ghostty_search_tick(self.raw, &mut status))?;
        }
        Ok(status == sys::GHOSTTY_SEARCH_STATUS_COMPLETE)
    }

    pub fn select(&mut self, forward: bool) -> Result<(), Error> {
        let result = unsafe {
            if forward {
                sys::ghostty_search_select_next(self.raw)
            } else {
                sys::ghostty_search_select_prev(self.raw)
            }
        };
        if result == sys::GHOSTTY_NO_VALUE {
            return Ok(());
        }
        check(result)
    }

    pub fn counts(&self) -> Result<(usize, Option<usize>), Error> {
        Ok((
            self.data(sys::GHOSTTY_SEARCH_DATA_TOTAL_MATCHES)?
                .unwrap_or_default(),
            self.data(sys::GHOSTTY_SEARCH_DATA_SELECTED_INDEX)?,
        ))
    }

    pub fn viewport_matches(&self, terminal: &Terminal) -> Result<Vec<SearchMatch>, Error> {
        if terminal.render_identity() != self.terminal {
            return Err(Error(sys::GHOSTTY_INVALID_VALUE));
        }
        let mut buffer = sys::GhosttySelectionBuffer {
            ptr: ptr::null_mut(),
            cap: 0,
            len: 0,
        };
        let result = |buffer: &mut sys::GhosttySelectionBuffer| unsafe {
            sys::ghostty_search_get(
                self.raw,
                sys::GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES,
                ptr::from_mut(buffer).cast(),
            )
        };
        let sizing = result(&mut buffer);
        if sizing != sys::GHOSTTY_OUT_OF_SPACE {
            check(sizing)?;
        }
        // The UI highlights visible matches and never retains a pathological
        // page's entire result set. Counts and navigation remain available.
        if buffer.len == 0 || buffer.len > 8192 {
            return Ok(Vec::new());
        }
        let mut selections = Vec::<MaybeUninit<sys::GhosttySelection>>::with_capacity(buffer.len);
        buffer.ptr = selections.as_mut_ptr().cast();
        buffer.cap = buffer.len;
        check(result(&mut buffer))?;
        // The C function initialized exactly `len` entries.
        unsafe { selections.set_len(buffer.len) };
        let endpoints = |selection: sys::GhosttySelection| {
            terminal
                .cell_from_ref(&selection.start)
                .zip(terminal.cell_from_ref(&selection.end))
        };
        let selected = self
            .data(sys::GHOSTTY_SEARCH_DATA_SELECTED_MATCH)?
            .and_then(endpoints);
        Ok(selections
            .into_iter()
            .filter_map(|selection| {
                let (start, end) = endpoints(unsafe { selection.assume_init() })?;
                Some(SearchMatch {
                    start,
                    end,
                    selected: selected == Some((start, end)),
                })
            })
            .collect())
    }

    fn data<T>(&self, key: sys::GhosttySearchData) -> Result<Option<T>, Error> {
        let mut out = MaybeUninit::<T>::uninit();
        let result = unsafe { sys::ghostty_search_get(self.raw, key, out.as_mut_ptr().cast()) };
        if result == sys::GHOSTTY_NO_VALUE {
            return Ok(None);
        }
        check(result)?;
        Ok(Some(unsafe { out.assume_init() }))
    }
}
