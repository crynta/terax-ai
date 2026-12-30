use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use serde::Serialize;
use serde_json::{json, Value};
use terax_vt::{render::Cursor, Cell, RenderBridge, Search, Terminal, TerminalEvent};

use super::{NativeFailure, NativeIntent, SearchDirection};
use crate::modules::pty::{
    queue::OutputQueue,
    terminal_colors::TerminalColors,
    voice_key::{asks, Screen, PILE},
};

const DEFAULT_SCROLLBACK: usize = 10_000;
const MAX_CELLS: usize = 256 * 1024;
const MAX_FRAME: usize = 12 * 1024 * 1024;
const MAX_EVENTS: usize = 256;
const MAX_EVENT_BYTES: usize = 256 * 1024;
const HOLD_TIMEOUT: Duration = Duration::from_secs(1);
const SEARCH_STEP: Duration = Duration::from_millis(16);
const DEC_MODES: &[u16] = &[
    1, 3, 5, 6, 7, 9, 12, 25, 45, 47, 66, 69, 80, 1000, 1002, 1003, 1004, 1005, 1006, 1007, 1015,
    1016, 1047, 1048, 1049, 2004, 2026, 2031,
];
const ANSI_MODES: &[u16] = &[2, 4, 12, 20];

// Keep the field order of the JSON maps used in earlier frames.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct MarkerMeta {
    column: u16,
    id: u32,
    line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchMatchMeta {
    end_column: u32,
    row: u32,
    selected: bool,
    start_column: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchMeta {
    active: bool,
    complete: bool,
    generation: u32,
    pending: bool,
    selected_index: i64,
    total_matches: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectionPointMeta {
    column: u16,
    line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SelectionMeta {
    anchor: SelectionPointMeta,
    focus: SelectionPointMeta,
    rectangular: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
struct NativeMetadata {
    ansi_modes: Vec<u16>,
    cursor_column: u16,
    cursor_line: usize,
    history: usize,
    kitty_flags: u8,
    markers: Vec<MarkerMeta>,
    modes: Vec<u16>,
    offset: usize,
    origin: u32,
    search: SearchMeta,
    search_matches: Vec<SearchMatchMeta>,
    selection: Option<SelectionMeta>,
    selection_seq: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MetadataTrailer<'a> {
    #[serde(flatten)]
    state: &'a NativeMetadata,
    event_start: u64,
    events: Vec<&'a Value>,
}

pub(in crate::modules::pty) struct NativeModel {
    search: Option<Search>,
    pub terminal: Terminal,
    render: RenderBridge,
    size: (u16, u16),
    held_until: Option<Instant>,
    events: VecDeque<(usize, Value)>,
    event_start: u64,
    event_delivery: Option<(u64, usize)>,
    event_bytes: usize,
    overflow: usize,
    selection_seq: u32,
    search_generation: u32,
    search_changed: bool,
    presented: Option<(Cursor, NativeMetadata)>,
}

// All Ghostty objects, including the terminal's search and tracked refs, are
// owned by this state. The session mutex serializes every call (including
// callbacks), and only owned Rust data leaves that mutex.
unsafe impl Send for NativeModel {}

impl NativeModel {
    pub fn new(
        cols: u16,
        rows: u16,
        colors: Option<TerminalColors>,
        blocks: bool,
    ) -> Result<Self, String> {
        Self::validate_size(cols, rows)?;
        let mut terminal = Terminal::new(cols, rows, DEFAULT_SCROLLBACK).map_err(error)?;
        terminal.enable_markers(blocks);
        let mut model = Self {
            search: None,
            terminal,
            render: RenderBridge::new().map_err(error)?,
            size: (cols, rows),
            held_until: None,
            events: VecDeque::new(),
            event_start: 1,
            event_delivery: None,
            event_bytes: 0,
            overflow: 0,
            selection_seq: 0,
            search_generation: 0,
            search_changed: true,
            presented: None,
        };
        if let Some(colors) = colors {
            model.set_colors(colors)?;
        }
        Ok(model)
    }

    fn validate_size(cols: u16, rows: u16) -> Result<(), String> {
        if cols == 0 || rows == 0 || usize::from(cols) * usize::from(rows) > MAX_CELLS {
            return Err("Invalid native terminal dimensions".into());
        }
        Ok(())
    }

    pub fn set_colors(&mut self, colors: TerminalColors) -> Result<(), String> {
        self.terminal
            .set_colors(colors.foreground, colors.background, colors.cursor)
            .map_err(error)?;
        self.terminal.set_palette(&colors.palette).map_err(error)
    }

    pub fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        width: u16,
        height: u16,
    ) -> Result<(), NativeFailure> {
        Self::validate_size(cols, rows).map_err(NativeFailure::Request)?;
        if width != 0 && height != 0 {
            self.terminal
                .resize_pixels(cols, rows, u32::from(width), u32::from(height))
                .map_err(NativeFailure::fault)?;
        } else {
            self.terminal
                .resize(cols, rows)
                .map_err(NativeFailure::fault)?;
        }
        self.size = (cols, rows);
        self.search_changed = true;
        Ok(())
    }

    #[cfg(test)]
    pub fn feed(&mut self, mut bytes: &[u8], output: &OutputQueue) -> Vec<u8> {
        let mut all = Vec::new();
        while !bytes.is_empty() {
            let (n, reply) = self.feed_step(bytes, output);
            all.extend(reply);
            bytes = &bytes[n..];
        }
        all
    }

    pub fn feed_step(&mut self, bytes: &[u8], output: &OutputQueue) -> (usize, Vec<u8>) {
        let consumed = self.terminal.write_step(bytes);
        let now = Instant::now();
        let was_held = self.held_until.is_some();
        let replies = self.take_effects(output, now);
        if was_held || self.held_until.is_some() {
            self.dirty(output, now);
        } else {
            output.dirty_native_output(now, consumed);
        }
        (consumed, replies)
    }

    pub fn collect_effects(&mut self, output: &OutputQueue) -> Vec<u8> {
        let now = Instant::now();
        let replies = self.take_effects(output, now);
        self.dirty(output, now);
        replies
    }

    fn take_effects(&mut self, output: &OutputQueue, now: Instant) -> Vec<u8> {
        let (events, dropped) = self.terminal.take_events();
        if !events.is_empty() {
            self.retire_events(output);
        }
        self.overflow = self.overflow.saturating_add(dropped);
        for event in events {
            self.apply_event(event, now);
        }
        self.search_changed = true;
        self.terminal.take_replies()
    }

    pub fn dirty(&self, output: &OutputQueue, now: Instant) {
        output.dirty_native(self.held_until.map_or(now, |until| until.max(now)));
    }

    fn apply_event(&mut self, event: TerminalEvent, now: Instant) {
        let bytes;
        let value = match event {
            TerminalEvent::RenderHold(held) => {
                if held {
                    self.held_until.get_or_insert(now + HOLD_TIMEOUT);
                } else {
                    self.held_until = None;
                }
                return;
            }
            TerminalEvent::Reset => {
                self.held_until = None;
                bytes = 0;
                json!({"type":"screen-cleared"})
            }
            TerminalEvent::ScreenCleared => {
                bytes = 0;
                json!({"type":"screen-cleared"})
            }
            TerminalEvent::Bell => {
                bytes = 0;
                json!({"type":"bell"})
            }
            TerminalEvent::Title(title) => {
                bytes = title.len();
                json!({"type":"title","title":String::from_utf8_lossy(&title)})
            }
            TerminalEvent::Pwd(pwd) => {
                bytes = pwd.len();
                json!({"type":"pwd","uri":String::from_utf8_lossy(&pwd)})
            }
            TerminalEvent::SemanticPrompt {
                kind,
                prompt_kind,
                command,
                exit_code,
                marker,
                block_input,
                ..
            } => {
                bytes = command.len();
                let mut value = match kind {
                    1 if prompt_kind == 2 => json!({"type":"prompt-continuation"}),
                    1 if prompt_kind == 0 => json!({"type":"prompt-start"}),
                    2 => json!({"type":"prompt-end","blockInput":block_input}),
                    3 => json!({"type":"end-of-input","command":String::from_utf8_lossy(&command)}),
                    4 => json!({"type":"end-of-command","exitCode":exit_code}),
                    _ => return,
                };
                if let Some(marker) = marker {
                    value["marker"] = json!(marker);
                }
                value
            }
        };
        if self.events.len() < MAX_EVENTS && bytes <= MAX_EVENT_BYTES - self.event_bytes {
            self.events.push_back((bytes, value));
            self.event_bytes += bytes;
        } else {
            self.overflow = self.overflow.saturating_add(1);
        }
    }

    fn retire_events(&mut self, output: &OutputQueue) {
        if let Some((end, count)) = self.event_delivery {
            if output.native_acknowledged() >= end {
                for (bytes, _) in self.events.drain(..count) {
                    self.event_bytes -= bytes;
                }
                self.event_start += count as u64;
                self.event_delivery = None;
            }
        }
    }

    pub fn intent(&mut self, intent: NativeIntent) -> Result<Option<String>, NativeFailure> {
        match intent {
            NativeIntent::ScrollBy { lines } => self
                .terminal
                .scroll_by(lines)
                .map_err(NativeFailure::fault)?,
            NativeIntent::ScrollTo { offset } => self
                .terminal
                .scroll_to(offset as usize)
                .map_err(NativeFailure::fault)?,
            NativeIntent::Clear => self.terminal.clear().map_err(NativeFailure::fault)?,
            NativeIntent::Cursor { style, blinking } => self
                .terminal
                .set_cursor_options(&style, blinking)
                .map_err(NativeFailure::view)?,
            NativeIntent::PixelSize {
                width_px,
                height_px,
            } => {
                if width_px > 100_000 || height_px > 100_000 {
                    return Err(NativeFailure::request(
                        "Invalid native terminal pixel dimensions",
                    ));
                }
                self.terminal
                    .set_pixel_size(width_px, height_px)
                    .map_err(NativeFailure::fault)?;
            }
            NativeIntent::Search { query } => {
                if query.len() > 4096 {
                    return Err(NativeFailure::request("Terminal search query is too long"));
                }
                if query.is_empty() {
                    self.search = None;
                } else {
                    if self.search.is_none() {
                        self.search =
                            Some(Search::new(&mut self.terminal).map_err(NativeFailure::fault)?);
                    }
                    self.search
                        .as_mut()
                        .expect("search")
                        .set_needle(&query)
                        .map_err(NativeFailure::fault)?;
                }
                self.search_generation = self.search_generation.wrapping_add(1);
            }
            NativeIntent::SearchSelect { direction } => {
                if let Some(search) = &mut self.search {
                    search
                        .select(matches!(direction, SearchDirection::Next))
                        .map_err(NativeFailure::fault)?;
                }
            }
            NativeIntent::Selection { selection, seq } => {
                if seq < self.selection_seq {
                    return Ok(None);
                }
                let rectangular = selection
                    .as_ref()
                    .is_some_and(|selection| selection.rectangular);
                // The frontend continues dragging from the first pin after a frame.
                // Only order the endpoints when extracting text.
                let range =
                    selection.map(|selection| (selection.anchor.into(), selection.focus.into()));
                if self.terminal.select_rectangle(range, rectangular).is_err() {
                    // The frontend may still have the previous viewport after a
                    // prune or resize. Clear an obsolete selection.
                    self.terminal.select(None).map_err(NativeFailure::fault)?;
                }
                self.selection_seq = seq;
            }
            NativeIntent::Text {
                anchor,
                focus,
                rectangular,
            } => {
                let rectangular = rectangular.unwrap_or(false);
                let (start, end) = ordered(anchor.into(), focus.into(), rectangular);
                return self.read_text(start, end, rectangular).map(Some);
            }
            NativeIntent::MarkerText {
                start_marker,
                end_marker,
            } => {
                return self.read_marker_text(start_marker, end_marker);
            }
            NativeIntent::Lines { first, last } => {
                let (cols, rows) = self.size;
                let (_, history) = self
                    .terminal
                    .scroll_position()
                    .map_err(NativeFailure::fault)?;
                let last = last.min((history + usize::from(rows) - 1) as u32);
                let count = last.saturating_sub(first) as usize + 1;
                if count > 128 || count * usize::from(cols) > 32_768 {
                    return Err(NativeFailure::request("Terminal line range is too large"));
                }
                let lines = (first..=last)
                    .map(|row| {
                        (0..cols)
                            .map(|col| self.terminal.cell_text(Cell { row, col }))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(NativeFailure::view)?;
                return serde_json::to_string(&lines)
                    .map(Some)
                    .map_err(NativeFailure::fault);
            }
            NativeIntent::Tail { lines } => {
                let (_, history) = self
                    .terminal
                    .scroll_position()
                    .map_err(NativeFailure::fault)?;
                let (cols, rows) = self.size;
                let end = (history + usize::from(rows)) as u32;
                let count = lines.min(300).min((1024 * 1024) / u32::from(cols));
                if count == 0 {
                    return Ok(Some(String::new()));
                }
                let text = self.read_text(
                    Cell {
                        row: end.saturating_sub(count),
                        col: 0,
                    },
                    Cell {
                        row: end - 1,
                        col: cols - 1,
                    },
                    false,
                )?;
                return Ok(Some(text.trim_end().to_owned()));
            }
            NativeIntent::Markers { enabled } => self.terminal.enable_markers(enabled),
            NativeIntent::Scrollback { lines } => self
                .terminal
                .set_scrollback_limits(8 * 1024 * 1024, (lines as usize).min(1_000_000))
                .map_err(NativeFailure::fault)?,
        };
        self.search_changed = true;
        Ok(None)
    }

    pub fn claude_screen(&self) -> Result<Screen, NativeFailure> {
        let (cols, rows) = self.size;
        let (_, history) = self
            .terminal
            .scroll_position()
            .map_err(NativeFailure::fault)?;
        let (column, row) = self
            .terminal
            .cursor_position()
            .map_err(NativeFailure::fault)?;
        let read = |from: usize, to: usize, left: u16, right: u16| {
            self.read_text(
                Cell {
                    row: (history + from) as u32,
                    col: left,
                },
                Cell {
                    row: (history + to) as u32,
                    col: right,
                },
                true,
            )
        };
        let (last, row) = (usize::from(rows).saturating_sub(1), usize::from(row));
        Ok(Screen {
            asks: asks(&read(last.saturating_sub(40), last, 0, cols - 1)?),
            piled: column >= PILE && read(row, row, column - PILE, column - 1)?.trim().is_empty(),
        })
    }

    fn read_text(
        &self,
        start: Cell,
        end: Cell,
        rectangular: bool,
    ) -> Result<String, NativeFailure> {
        if (end.row - start.row) as usize * usize::from(self.size.0) > 1024 * 1024 {
            return Err(NativeFailure::request("Terminal text range is too large"));
        }
        let bytes = self
            .terminal
            .text_rectangle(start, end, rectangular)
            .map_err(NativeFailure::view)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_marker_text(
        &self,
        start_id: u32,
        end_id: Option<u32>,
    ) -> Result<Option<String>, NativeFailure> {
        if self
            .terminal
            .alternate_screen()
            .map_err(NativeFailure::fault)?
        {
            return Ok(None);
        }
        let markers = self.terminal.marker_positions();
        let find = |id| {
            markers
                .iter()
                .find(|(marker, _)| *marker == id)
                .map(|(_, cell)| *cell)
        };
        let Some(start) = find(start_id) else {
            return Ok(None);
        };
        let mut end = if let Some(id) = end_id {
            let Some(end) = find(id) else {
                return Ok(None);
            };
            if (start.row, start.col) >= (end.row, end.col) {
                return Ok(Some(String::new()));
            }
            end
        } else {
            let (_, history) = self
                .terminal
                .scroll_position()
                .map_err(NativeFailure::fault)?;
            let (_, cursor_row) = self
                .terminal
                .cursor_position()
                .map_err(NativeFailure::fault)?;
            Cell {
                row: history as u32 + u32::from(cursor_row),
                col: self.size.0,
            }
        };
        if end.col == 0 {
            let Some(previous_row) = end.row.checked_sub(1) else {
                return Ok(Some(String::new()));
            };
            end.row = previous_row;
            end.col = self.size.0;
        }
        end.col -= 1;
        if end.row < start.row {
            return Ok(Some(String::new()));
        }
        self.read_text(start, end, false).map(Some)
    }

    pub fn capture(&mut self, output: &OutputQueue, refresh: bool) -> Result<(), String> {
        self.capture_at(output, refresh, Instant::now())
    }

    fn capture_at(
        &mut self,
        output: &OutputQueue,
        refresh: bool,
        now: Instant,
    ) -> Result<(), String> {
        let Some(ticket) = output.begin_native_capture(refresh, now) else {
            return Ok(());
        };
        if let Some(until) = self.held_until.filter(|until| *until > now) {
            output.defer_native(until);
            return Ok(());
        }
        self.retire_events(output);
        if self.overflow != 0 && self.events.len() < MAX_EVENTS {
            let dropped = std::mem::take(&mut self.overflow);
            self.events
                .push_back((0, json!({"type":"overflow","dropped":dropped})));
        }
        let (metadata, search_pending) = self.metadata()?;
        let render = &mut self.render;
        if ticket.full {
            render.request_full_refresh();
        }
        let frame = render.capture(&mut self.terminal).map_err(error)?;
        let cursor = frame.cursor;
        let has_new_events = self.events.len() > self.event_delivery.map_or(0, |(_, count)| count);
        let metadata_changed = ticket.full
            || has_new_events
            || self
                .presented
                .as_ref()
                .is_none_or(|(_, previous)| *previous != metadata);
        let render_changed = frame.full_damage
            || !frame.images.is_empty()
            || !frame.damaged_rows.is_empty()
            || frame.glyph_start != frame.glyphs.len()
            || frame.links_reset
            || frame.link_start != frame.links.len()
            || self
                .presented
                .as_ref()
                .is_none_or(|(previous, _)| *previous != cursor);
        let mut bytes = Vec::new();
        if render_changed || metadata_changed {
            bytes = output.take_native_buffer(&ticket);
            frame.encode(&mut bytes).map_err(error)?;
            if metadata_changed {
                let length_offset = bytes.len();
                bytes.extend_from_slice(&[0; 4]);
                let trailer = MetadataTrailer {
                    state: &metadata,
                    event_start: self.event_start,
                    events: self.events.iter().map(|(_, value)| value).collect(),
                };
                serde_json::to_writer(&mut bytes, &trailer).map_err(error)?;
                let metadata_len = u32::try_from(bytes.len() - length_offset - 4)
                    .map_err(|_| "Native terminal frame exceeds the wire limit")?;
                bytes[length_offset..length_offset + 4]
                    .copy_from_slice(&metadata_len.to_le_bytes());
            }
            if bytes.len() - frame.images.len() > MAX_FRAME || bytes.len() > 116 * 1024 * 1024 {
                return Err("Native terminal frame exceeds the wire limit".into());
            }
            let frame_len = bytes.len() as u32;
            bytes[..4].copy_from_slice(&frame_len.to_le_bytes());
        }
        if let Some(end) = output.commit_native(ticket, bytes, now) {
            self.presented = Some((cursor, metadata));
            if metadata_changed && !self.events.is_empty() {
                self.event_delivery = Some((end, self.events.len()));
            }
            if search_pending {
                output.dirty_native(now + SEARCH_STEP);
            }
        } else {
            render.request_full_refresh();
        }
        Ok(())
    }

    fn metadata(&mut self) -> Result<(NativeMetadata, bool), String> {
        let mut search_matches = Vec::new();
        let mut search_pending = false;
        if let Some(search) = &mut self.search {
            search_pending = !search.step(self.search_changed).map_err(error)?;
        }
        self.search_changed = false;
        let (offset, history) = self.terminal.scroll_position().map_err(error)?;
        let origin = history.saturating_sub(offset) as u32;
        let (cursor_column, cursor_row) = self.terminal.cursor_position().map_err(error)?;
        let mut modes = DEC_MODES
            .iter()
            .copied()
            .filter(|&mode| self.terminal.mode(mode, false).unwrap_or(false))
            .collect::<Vec<_>>();
        if self.terminal.alternate_screen().map_err(error)?
            && ![47, 1047, 1049].iter().any(|mode| modes.contains(mode))
        {
            modes.push(1049);
        }
        let ansi_modes: Vec<_> = ANSI_MODES
            .iter()
            .copied()
            .filter(|&mode| self.terminal.mode(mode, true).unwrap_or(false))
            .collect();
        let markers: Vec<_> = self
            .terminal
            .marker_positions()
            .into_iter()
            .map(|(id, cell)| MarkerMeta {
                id,
                line: cell.row,
                column: cell.col,
            })
            .collect();
        let search = if let Some(search) = &self.search {
            'matches: for hit in search.viewport_matches(&self.terminal).map_err(error)? {
                let start = hit.start.row.max(origin);
                let end = hit.end.row.min(origin + u32::from(self.size.1) - 1);
                for line in start..=end {
                    if search_matches.len() == 8192 {
                        break 'matches;
                    }
                    let first = if line == hit.start.row {
                        hit.start.col
                    } else {
                        0
                    };
                    let last = if line == hit.end.row {
                        hit.end.col
                    } else {
                        self.size.0 - 1
                    };
                    search_matches.push(SearchMatchMeta {
                        row: line - origin,
                        start_column: first,
                        end_column: u32::from(last) + 1,
                        selected: hit.selected,
                    });
                }
            }
            let (total, selected) = search.counts().map_err(error)?;
            SearchMeta {
                active: true,
                pending: search_pending,
                complete: !search_pending,
                generation: self.search_generation,
                total_matches: total,
                selected_index: selected.map_or(-1, |index| index as i64),
            }
        } else {
            SearchMeta {
                active: false,
                pending: false,
                complete: true,
                generation: self.search_generation,
                total_matches: 0,
                selected_index: -1,
            }
        };
        let selection =
            self.terminal
                .current_selection()
                .map_err(error)?
                .map(|(start, end, rectangular)| SelectionMeta {
                    anchor: SelectionPointMeta {
                        line: start.row,
                        column: start.col,
                    },
                    focus: SelectionPointMeta {
                        line: end.row,
                        column: end.col,
                    },
                    rectangular,
                });
        Ok((
            NativeMetadata {
                modes,
                ansi_modes,
                kitty_flags: self.terminal.kitty_flags().map_err(error)?,
                history,
                offset,
                origin,
                cursor_line: history + usize::from(cursor_row),
                cursor_column,
                markers,
                search,
                search_matches,
                selection,
                selection_seq: self.selection_seq,
            },
            search_pending,
        ))
    }
}

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn ordered(mut start: Cell, mut end: Cell, rectangular: bool) -> (Cell, Cell) {
    if (start.row, start.col) > (end.row, end.col) {
        std::mem::swap(&mut start, &mut end);
    }
    if rectangular && start.col > end.col {
        std::mem::swap(&mut start.col, &mut end.col);
    }
    (start, end)
}

#[cfg(test)]
#[path = "../tests/native_model.rs"]
mod tests;
