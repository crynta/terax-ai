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

pub struct TrackedCell(sys::GhosttyTrackedGridRef);
impl Drop for TrackedCell {
    fn drop(&mut self) {
        unsafe { sys::ghostty_tracked_grid_ref_free(self.0) };
    }
}

impl TrackedCell {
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

    fn selection(&self, start: Cell, end: Cell) -> Result<sys::GhosttySelection, Error> {
        let grid_ref = |cell: Cell| {
            let mut grid = MaybeUninit::uninit();
            unsafe {
                check(sys::ghostty_terminal_grid_ref(
                    self.raw,
                    cell.point(),
                    grid.as_mut_ptr(),
                ))?;
                Ok(grid.assume_init())
            }
        };
        Ok(sys::GhosttySelection {
            start: grid_ref(start)?,
            end: grid_ref(end)?,
            rectangle: false,
        })
    }

    pub fn select(&mut self, range: Option<(Cell, Cell)>) -> Result<(), Error> {
        let selection = range
            .map(|(start, end)| self.selection(start, end))
            .transpose()?;
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_SELECTION,
                selection
                    .as_ref()
                    .map_or(ptr::null(), |sel| ptr::from_ref(sel).cast()),
            )
        }
    }

    pub fn text(&self, start: Cell, end: Cell) -> Result<Vec<u8>, Error> {
        let selection = self.selection(start, end)?;
        let mut formatter = ptr::null_mut();
        unsafe {
            check(sys::ghostty_formatter_terminal_new(
                ptr::null(),
                &mut formatter,
                self.raw,
            ))?;
            let result = (|| {
                check(sys::ghostty_formatter_set(
                    formatter,
                    sys::GHOSTTY_FORMATTER_OPT_SELECTION,
                    ptr::from_ref(&selection).cast(),
                ))?;
                check(sys::ghostty_formatter_set(
                    formatter,
                    sys::GHOSTTY_FORMATTER_OPT_UNWRAP,
                    ptr::from_ref(&true).cast(),
                ))?;
                read_buffer(|buf, cap, written| {
                    sys::ghostty_formatter_format_buf(formatter, buf, cap, written)
                })
            })();
            sys::ghostty_formatter_free(formatter);
            result
        }
    }

    pub fn count_matches(&mut self, needle: &str) -> Result<usize, Error> {
        let mut search = ptr::null_mut();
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
