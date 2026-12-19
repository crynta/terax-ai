use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::OnceLock;

use terax_vt_sys::*;

use crate::{Terminal, frame::RenderFrame};

const MAX_GLYPHS: usize = 16 * 1024;
const MAX_GLYPH_WORDS: usize = 256 * 1024;
const MAX_CLUSTER: usize = 1024;
const KITTY_PLACEHOLDER: u32 = 0x10eeee;
const ATTR_SHIFT: u32 = 24;
const DECORATIONS: u32 = 0x1f;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
    pub style: u8,
    pub blinking: bool,
    pub wide_tail: bool,
    pub color_rgba: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowMetadata {
    pub wrapped: bool,
    /// The last cell is padding before a wide glyph on the next row.
    pub spacer_head: bool,
    /// Half-open extent of explicit ASCII spaces for cached linear copies.
    /// Only prefixes, suffixes and full rows can affect row breaks.
    pub spaces: Option<(u16, u16)>,
    /// Inclusive columns.
    pub selection: Option<(u16, u16)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
    pub codepoints: Arc<[u32]>,
    pub style: u32,
}

#[derive(Debug)]
pub struct RenderError(pub GhosttyResult);

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "libghostty-vt render error ({})", self.0)
    }
}

impl std::error::Error for RenderError {}

fn check(result: GhosttyResult) -> Result<(), RenderError> {
    if result == GHOSTTY_SUCCESS {
        Ok(())
    } else {
        Err(RenderError(result))
    }
}

fn out<T>(value: &mut T) -> *mut c_void {
    (value as *mut T).cast()
}

struct NativeRender {
    state: GhosttyRenderState,
    row: GhosttyRenderStateRowIterator,
    cells: GhosttyRenderStateRowCells,
}

impl NativeRender {
    fn new() -> Result<Self, RenderError> {
        let mut render = Self {
            state: null_mut(),
            row: null_mut(),
            cells: null_mut(),
        };
        // The default allocator and each output pointer are valid for the call.
        unsafe {
            check(ghostty_render_state_new(null(), &mut render.state))?;
            check(ghostty_render_state_row_iterator_new(
                null(),
                &mut render.row,
            ))?;
            check(ghostty_render_state_row_cells_new(
                null(),
                &mut render.cells,
            ))?;
        }
        Ok(render)
    }
}

impl Drop for NativeRender {
    fn drop(&mut self) {
        // Each non-null handle was allocated by its corresponding constructor.
        unsafe {
            if !self.cells.is_null() {
                ghostty_render_state_row_cells_free(self.cells);
            }
            if !self.row.is_null() {
                ghostty_render_state_row_iterator_free(self.row);
            }
            if !self.state.is_null() {
                ghostty_render_state_free(self.state);
            }
        }
    }
}

struct GlyphTable {
    entries: Vec<Glyph>,
    ascii: [[u32; 4]; 128],
    others: [HashMap<Arc<[u32]>, u32>; 4],
    words: usize,
}

impl GlyphTable {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            ascii: [[0; 4]; 128],
            others: Default::default(),
            words: 0,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.ascii = [[0; 4]; 128];
        self.others.iter_mut().for_each(HashMap::clear);
        self.words = 0;
    }

    /// Returns None when the table must start a new epoch.
    fn intern(&mut self, codepoints: &[u32], style: usize) -> Option<u32> {
        let ascii = codepoints.len() == 1 && codepoints[0] < 128;
        let existing = if ascii {
            self.ascii[codepoints[0] as usize][style]
        } else {
            self.others[style].get(codepoints).copied().unwrap_or(0)
        };
        if existing != 0 {
            return Some(existing);
        }
        let words = 3 + codepoints.len();
        if self.entries.len() == MAX_GLYPHS || self.words + words > MAX_GLYPH_WORDS {
            return None;
        }

        let id = self.entries.len() as u32 + 1;
        let codepoints: Arc<[u32]> = codepoints.into();
        if ascii {
            self.ascii[codepoints[0] as usize][style] = id;
        } else {
            self.others[style].insert(Arc::clone(&codepoints), id);
        }
        self.entries.push(Glyph {
            codepoints,
            style: style as u32,
        });
        self.words += words;
        Some(id)
    }
}

pub struct RenderBridge {
    native: NativeRender,
    cell_layout: &'static CellLayout,
    terminal_identity: Option<u64>,
    cols: u16,
    rows: u16,
    valid: bool,
    epoch: u32,
    glyphs: GlyphTable,
    links: Vec<Arc<[u8]>>,
    link_map: HashMap<Arc<[u8]>, u32>,
    link_bytes: usize,
    /// Link table size right after the last reset.
    link_compacted: (usize, usize),
    link_scratch: Vec<u8>,
    records: Vec<[u32; 4]>,
    link_ids: Vec<u32>,
    row_metadata: Vec<RowMetadata>,
    row_blink: Vec<u16>,
    blinking_cells: u32,
    damaged_rows: Vec<u16>,
}

impl RenderBridge {
    /// Create a bridge for a single terminal. Its successive captures form one delta stream.
    pub fn new() -> Result<Self, RenderError> {
        Ok(Self {
            native: NativeRender::new()?,
            cell_layout: CellLayout::linked()?,
            terminal_identity: None,
            cols: 0,
            rows: 0,
            valid: false,
            // The adapted model starts at 1 and advances once when it selects GPU format.
            epoch: 2,
            glyphs: GlyphTable::new(),
            links: Vec::new(),
            link_map: HashMap::new(),
            link_bytes: 0,
            link_compacted: (0, 0),
            link_scratch: Vec::new(),
            records: Vec::new(),
            link_ids: Vec::new(),
            row_metadata: Vec::new(),
            row_blink: Vec::new(),
            blinking_cells: 0,
            damaged_rows: Vec::new(),
        })
    }

    /// Capture the terminal assigned to this bridge. Consume each frame in capture order.
    pub fn capture(&mut self, terminal: &mut Terminal) -> Result<RenderFrame<'_>, RenderError> {
        let identity = terminal.render_identity();
        if *self.terminal_identity.get_or_insert(identity) != identity {
            return Err(RenderError(GHOSTTY_INVALID_VALUE));
        }
        match self.update(terminal.raw()) {
            Ok((cursor, glyph_start, link_start, links_reset, full_damage)) => Ok(RenderFrame {
                rows: self.rows,
                cols: self.cols,
                epoch: self.epoch,
                cursor,
                full_damage,
                damaged_rows: &self.damaged_rows,
                records: &self.records,
                link_ids: &self.link_ids,
                row_metadata: &self.row_metadata,
                blinking_cells: self.blinking_cells,
                glyphs: &self.glyphs.entries,
                glyph_start,
                links: &self.links,
                link_start,
                links_reset,
            }),
            Err(error) => {
                self.request_full_refresh();
                Err(error)
            }
        }
    }

    /// After losing a frame, request a complete viewport and new tables on the next capture.
    pub fn request_full_refresh(&mut self) {
        self.valid = false;
        // A new bridge already starts with a full viewport and empty tables.
        if self.terminal_identity.is_some() {
            self.reset_glyphs();
        }
    }

    fn reset_glyphs(&mut self) {
        self.glyphs.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn reset_links(&mut self) {
        self.links.clear();
        self.link_map.clear();
        self.link_bytes = 0;
    }

    fn update(
        &mut self,
        terminal: GhosttyTerminal,
    ) -> Result<(Cursor, usize, usize, bool, bool), RenderError> {
        let state = self.native.state;
        let (mut rows, mut cols, mut dirty) = (0u16, 0u16, 0 as GhosttyRenderStateDirty);
        // All-zero values of the C structs are valid, including flags and color tags.
        let mut colors: GhosttyRenderStateColors = unsafe { zeroed() };
        colors.size = size_of::<GhosttyRenderStateColors>();
        let mut cursor: GhosttyRenderStateCursor = unsafe { zeroed() };
        cursor.size = size_of::<GhosttyRenderStateCursor>();

        // The state and terminal are live, and each data key is paired with its C output type.
        unsafe {
            check(ghostty_render_state_update(state, terminal))?;
            for (key, value) in [
                (GHOSTTY_RENDER_STATE_DATA_ROWS, out(&mut rows)),
                (GHOSTTY_RENDER_STATE_DATA_COLS, out(&mut cols)),
                (GHOSTTY_RENDER_STATE_DATA_DIRTY, out(&mut dirty)),
                (GHOSTTY_RENDER_STATE_DATA_COLORS, out(&mut colors)),
                (GHOSTTY_RENDER_STATE_DATA_CURSOR, out(&mut cursor)),
            ] {
                check(ghostty_render_state_get(state, key, value))?;
            }
        }

        let mut full_damage = !self.valid || (rows, cols) != (self.rows, self.cols);
        if full_damage {
            self.rows = rows;
            self.cols = cols;
            let count = usize::from(rows) * usize::from(cols);
            self.records.resize(count, [0; 4]);
            self.link_ids.resize(count, 0);
            self.row_metadata
                .resize(usize::from(rows), RowMetadata::default());
            self.row_blink.clear();
            self.row_blink.resize(usize::from(rows), 0);
            self.blinking_cells = 0;
        }
        let mut glyph_start = self.glyphs.entries.len();
        // A reset renumbers the table, so the receiver drops every per-cell
        // link id: the same frame must carry every row back. Compact only once
        // the table outgrew the last reset, or a viewport of links would reset
        // and resend every row on each frame.
        let over_link_limit = self.link_bytes > 64 * 1024 || self.links.len() > 4 * 1024;
        let link_growth = self.link_bytes > self.link_compacted.0.saturating_add(64 * 1024)
            || self.links.len() > self.link_compacted.1.saturating_add(1024);
        let mut links_reset = full_damage || (over_link_limit && link_growth);
        let mut link_start = self.links.len();
        if links_reset {
            self.reset_links();
            link_start = 0;
        }

        let rewrite_all = full_damage || (links_reset && dirty != GHOSTTY_RENDER_STATE_DIRTY_FULL);
        if !self.write_rows(
            terminal,
            &colors,
            rewrite_all,
            full_damage || links_reset,
            false,
        )? {
            self.reset_glyphs();
            self.reset_links();
            glyph_start = 0;
            link_start = 0;
            full_damage = true;
            links_reset = true;
            self.write_rows(terminal, &colors, true, true, true)?;
        }
        if links_reset {
            self.link_compacted = (self.link_bytes, self.links.len());
        }
        // The snapshot is complete, so the next capture can consume only the new damage.
        check(unsafe { ghostty_render_state_clean(state) })?;
        self.valid = true;

        let cursor = Cursor {
            row: if cursor.viewport_has_value {
                cursor.viewport_y
            } else {
                0
            },
            col: if cursor.viewport_has_value {
                cursor.viewport_x
            } else {
                0
            },
            visible: cursor.viewport_has_value && cursor.visible,
            blinking: cursor.blinking,
            wide_tail: cursor.viewport_has_value && cursor.wide_tail,
            color_rgba: if colors.cursor_has_value {
                rgba(colors.cursor, 255)
            } else {
                0
            },
            style: match cursor.visual_style {
                GHOSTTY_CURSOR_STYLE_BAR => 1,
                GHOSTTY_CURSOR_STYLE_UNDERLINE => 2,
                GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => 3,
                _ => 0,
            },
        };
        Ok((cursor, glyph_start, link_start, links_reset, full_damage))
    }

    fn write_rows(
        &mut self,
        terminal: GhosttyTerminal,
        colors: &GhosttyRenderStateColors,
        rewrite_all: bool,
        invalidate_all: bool,
        allow_overflow: bool,
    ) -> Result<bool, RenderError> {
        self.damaged_rows.clear();
        let mut iter = self.native.row;
        let cells = self.native.cells;
        let fg = rgba(colors.foreground, 255);
        let blank = [0, fg, rgba(colors.background, 255), fg];
        let default = ResolvedStyle {
            words: blank,
            glyph_style: 0,
            invisible: false,
        };
        let mut sequence = [0u32; MAX_CLUSTER];
        // Iterators and views borrow the current snapshot. This block never updates it,
        // and every output points to the C type prescribed by its query key.
        unsafe {
            check(ghostty_render_state_get(
                self.native.state,
                GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                out(&mut iter),
            ))?;
            let mut next_y = 0u16;
            while if rewrite_all {
                ghostty_render_state_row_iterator_next(iter)
            } else {
                ghostty_render_state_row_iterator_next_dirty(iter, &mut next_y)
            } {
                let y = next_y;
                if rewrite_all {
                    next_y += 1;
                }
                let mut raw_row = 0u64;
                let mut raw_cells: GhosttyCellsView = zeroed();
                for (key, value) in [
                    (GHOSTTY_RENDER_STATE_ROW_DATA_RAW, out(&mut raw_row)),
                    (GHOSTTY_RENDER_STATE_ROW_DATA_CELLS_RAW, out(&mut raw_cells)),
                ] {
                    check(ghostty_render_state_row_get(iter, key, value))?;
                }
                if y >= self.rows || raw_cells.len != usize::from(self.cols) {
                    return Err(RenderError(GHOSTTY_INVALID_VALUE));
                }
                if raw_cells.ptr.is_null() {
                    return Err(RenderError(GHOSTTY_INVALID_VALUE));
                }
                let raw_cells = std::slice::from_raw_parts(raw_cells.ptr, raw_cells.len);
                let row = y as usize;
                let mut wrapped = false;
                check(ghostty_row_get(
                    raw_row,
                    GHOSTTY_ROW_DATA_WRAP_CONTINUATION,
                    out(&mut wrapped),
                ))?;
                let mut selection = GhosttyRenderStateRowSelection {
                    size: size_of::<GhosttyRenderStateRowSelection>(),
                    start_x: 0,
                    end_x: 0,
                };
                let selection = match ghostty_render_state_row_get(
                    iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION,
                    out(&mut selection),
                ) {
                    GHOSTTY_SUCCESS => Some((selection.start_x, selection.end_x)),
                    GHOSTTY_NO_VALUE => None,
                    error => return Err(RenderError(error)),
                };
                // A spacer head paints like an empty cell but extends a linear
                // selection to the wide character on the following row.
                let mut metadata = RowMetadata {
                    wrapped,
                    spacer_head: raw_cells.last().is_some_and(|&raw| {
                        self.cell_layout.decode(raw).wide == GHOSTTY_CELL_WIDE_SPACER_HEAD
                    }),
                    spaces: None,
                    selection,
                };
                let mut damaged = invalidate_all;

                let mut cells = cells;
                check(ghostty_render_state_row_get(
                    iter,
                    GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                    out(&mut cells),
                ))?;
                let mut row_blink = 0u16;
                let mut lead: Option<[u32; 4]> = None;
                let mut style_cache = (0u16, default);

                for (col, &raw) in raw_cells.iter().enumerate() {
                    let cell = row * raw_cells.len() + col;
                    if raw == 0 {
                        damaged |= self.records[cell] != blank || self.link_ids[cell] != 0;
                        self.records[cell] = blank;
                        self.link_ids[cell] = 0;
                        lead = None;
                        continue;
                    }
                    let info = self.cell_layout.decode(raw);
                    let mut words = blank;
                    if info.wide != GHOSTTY_CELL_WIDE_SPACER_HEAD {
                        let style = if info.bg_only() || info.style_id != style_cache.0 {
                            let style = resolve_style(cells, col as u16, &info, colors)?;
                            if !info.bg_only() {
                                style_cache = (info.style_id, style);
                            }
                            style
                        } else {
                            style_cache.1
                        };
                        words = style.words;
                        if info.wide == GHOSTTY_CELL_WIDE_SPACER_TAIL {
                            words = lead.unwrap_or(words);
                            words[0] &= DECORATIONS << ATTR_SHIFT;
                        } else {
                            if info.wide == GHOSTTY_CELL_WIDE_WIDE {
                                words[0] |= 1 << (ATTR_SHIFT + 6);
                            }
                            if info.codepoint == 32 && !style.invisible {
                                let x = col as u16;
                                metadata.spaces.get_or_insert((x, x)).1 = x + 1;
                            } else if info.codepoint > 32
                                && info.codepoint != KITTY_PLACEHOLDER
                                && !style.invisible
                            {
                                let count =
                                    if info.content == GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME {
                                        read_cluster(cells, col as u16, &mut sequence)?
                                    } else {
                                        sequence[0] = info.codepoint;
                                        1
                                    };
                                if count != 0 {
                                    match self.glyphs.intern(&sequence[..count], style.glyph_style)
                                    {
                                        Some(id) => {
                                            words[0] |= id;
                                            row_blink +=
                                                u16::from(words[0] & (1 << (ATTR_SHIFT + 5)) != 0);
                                        }
                                        None if !allow_overflow => return Ok(false),
                                        None => {}
                                    }
                                }
                            }
                        }
                    }
                    lead = (info.wide == GHOSTTY_CELL_WIDE_WIDE).then_some(words);
                    let link = if info.hyperlink {
                        self.link_for_cell(terminal, col as u16, y as u32)?
                    } else {
                        0
                    };
                    damaged |= self.records[cell] != words || self.link_ids[cell] != link;
                    self.records[cell] = words;
                    self.link_ids[cell] = link;
                }
                damaged |= self.row_metadata[row] != metadata;
                self.row_metadata[row] = metadata;
                self.blinking_cells =
                    self.blinking_cells - u32::from(self.row_blink[row]) + u32::from(row_blink);
                self.row_blink[row] = row_blink;
                if damaged {
                    self.damaged_rows.push(row as u16);
                }
            }
        }
        Ok(true)
    }

    fn link_for_cell(
        &mut self,
        terminal: GhosttyTerminal,
        x: u16,
        y: u32,
    ) -> Result<u32, RenderError> {
        let point = GhosttyPoint {
            tag: GHOSTTY_POINT_TAG_VIEWPORT,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate { x, y },
            },
        };
        // The viewport coordinate comes from the current snapshot of this terminal.
        // The grid ref is used before any operation that could invalidate it.
        let mut grid: GhosttyGridRef = unsafe { zeroed() };
        let mut len = 0;
        unsafe {
            check(ghostty_terminal_grid_ref(terminal, point, &mut grid))?;
            let mut result = ghostty_grid_ref_hyperlink_uri(
                &grid,
                self.link_scratch.as_mut_ptr(),
                self.link_scratch.len(),
                &mut len,
            );
            if result == GHOSTTY_OUT_OF_SPACE {
                self.link_scratch.resize(len, 0);
                result = ghostty_grid_ref_hyperlink_uri(
                    &grid,
                    self.link_scratch.as_mut_ptr(),
                    self.link_scratch.len(),
                    &mut len,
                );
            }
            if result == GHOSTTY_NO_VALUE {
                return Ok(0);
            }
            check(result)?;
        }
        if len == 0 {
            return Ok(0);
        }
        let uri = &self.link_scratch[..len];
        if let Some(&id) = self.link_map.get(uri) {
            return Ok(id);
        }
        let uri: Arc<[u8]> = uri.into();
        let id = self.links.len() as u32 + 1;
        self.link_bytes += uri.len();
        self.link_map.insert(Arc::clone(&uri), id);
        self.links.push(uri);
        Ok(id)
    }
}

struct CellInfo {
    content: GhosttyCellContentTag,
    wide: GhosttyCellWide,
    codepoint: u32,
    style_id: u16,
    hyperlink: bool,
}

struct CellLayout {
    content_tag: Bits,
    content: Bits,
    codepoint: Bits,
    cluster_base: Bits,
    wide: Bits,
    style_id: Bits,
    hyperlink: Bits,
}

impl CellLayout {
    fn linked() -> Result<&'static Self, RenderError> {
        static LAYOUT: OnceLock<Option<CellLayout>> = OnceLock::new();
        LAYOUT
            .get_or_init(|| {
                // Ghostty owns the static, NUL-terminated ABI descriptor.
                let manifest = unsafe { ghostty_type_json() };
                if manifest.is_null() {
                    return None;
                }
                let manifest = unsafe { CStr::from_ptr(manifest) };
                let json: serde_json::Value = serde_json::from_slice(manifest.to_bytes()).ok()?;
                let cell = &json["types"]["GhosttyCell"];
                if cell["underlying"].as_str()? != "u64" {
                    return None;
                }
                let bits = &cell["bits"];
                let arms = &bits["content"]["arms"];
                Some(Self {
                    content_tag: Bits::parse(&bits["content_tag"], 32)?,
                    content: Bits::parse(&bits["content"], 32)?,
                    codepoint: Bits::parse(&arms["CODEPOINT"]["bits"]["codepoint"], 32)?,
                    cluster_base: Bits::parse(
                        &arms["CODEPOINT_GRAPHEME"]["bits"]["codepoint"],
                        32,
                    )?,
                    wide: Bits::parse(&bits["wide"], 32)?,
                    style_id: Bits::parse(&bits["style_id"], 16)?,
                    hyperlink: Bits::parse(&bits["hyperlink"], 1)?,
                })
            })
            .as_ref()
            .ok_or(RenderError(GHOSTTY_UNSUPPORTED))
    }

    fn decode(&self, raw: GhosttyCell) -> CellInfo {
        let content = self.content_tag.get(raw) as GhosttyCellContentTag;
        let codepoint = match content {
            GHOSTTY_CELL_CONTENT_CODEPOINT => self.codepoint.get(self.content.get(raw)),
            GHOSTTY_CELL_CONTENT_CODEPOINT_GRAPHEME => self.cluster_base.get(self.content.get(raw)),
            _ => 0,
        };
        CellInfo {
            content,
            wide: self.wide.get(raw) as GhosttyCellWide,
            codepoint: codepoint as u32,
            style_id: self.style_id.get(raw) as u16,
            hyperlink: self.hyperlink.get(raw) != 0,
        }
    }
}

struct Bits {
    shift: u32,
    mask: u64,
}

impl Bits {
    fn parse(field: &serde_json::Value, max_width: u64) -> Option<Self> {
        let shift = field["lsb"].as_u64()?;
        let width = field["width"].as_u64()?;
        if width == 0 || width > max_width || shift > 64 - width {
            return None;
        }
        Some(Self {
            shift: shift as u32,
            mask: (1u64 << width) - 1,
        })
    }

    fn get(&self, value: u64) -> u64 {
        (value >> self.shift) & self.mask
    }
}

impl CellInfo {
    fn bg_only(&self) -> bool {
        matches!(
            self.content,
            GHOSTTY_CELL_CONTENT_BG_COLOR_PALETTE | GHOSTTY_CELL_CONTENT_BG_COLOR_RGB
        )
    }
}

#[derive(Clone, Copy)]
struct ResolvedStyle {
    words: [u32; 4],
    glyph_style: usize,
    invisible: bool,
}

unsafe fn resolve_style(
    cells: GhosttyRenderStateRowCells,
    col: u16,
    info: &CellInfo,
    colors: &GhosttyRenderStateColors,
) -> Result<ResolvedStyle, RenderError> {
    let mut style: GhosttyStyle = unsafe { zeroed() };
    let mut bg = colors.background;
    // The column is in range of the current iterator row. All outputs use the documented C types.
    unsafe {
        check(ghostty_render_state_row_cells_select(cells, col))?;
        if info.style_id != 0 {
            check(ghostty_render_state_row_cells_get(
                cells,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                out(&mut style),
            ))?;
        }
        if info.bg_only() {
            match ghostty_render_state_row_cells_get(
                cells,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
                out(&mut bg),
            ) {
                GHOSTTY_SUCCESS | GHOSTTY_NO_VALUE => {}
                error => return Err(RenderError(error)),
            }
        } else {
            bg = style_color(style.bg_color, &colors.palette).unwrap_or(bg);
        }
    }
    let fg = style_color(style.fg_color, &colors.palette).unwrap_or(colors.foreground);
    let flags = style.flags;
    let attrs = u32::from((flags >> GHOSTTY_STYLE_UNDERLINE_SHIFT) & 7)
        | (u32::from((flags & 0x40) != 0) << 3)
        | (u32::from((flags & 0x80) != 0) << 4)
        | (u32::from((flags & 0x08) != 0) << 5);
    let (fg, bg) = if flags & 0x10 != 0 {
        (bg, fg)
    } else {
        (fg, bg)
    };
    let ul = style_color(style.underline_color, &colors.palette).unwrap_or(fg);
    Ok(ResolvedStyle {
        words: [
            attrs << ATTR_SHIFT,
            rgba(fg, if flags & 4 != 0 { 128 } else { 255 }),
            rgba(bg, 255),
            rgba(ul, 255),
        ],
        glyph_style: usize::from(flags & 3),
        invisible: flags & 0x20 != 0,
    })
}

fn style_color(
    color: GhosttyStyleColor,
    palette: &[GhosttyColorRgb; 256],
) -> Option<GhosttyColorRgb> {
    // The tag chooses the initialized member of the color union.
    unsafe {
        match color.tag as GhosttyStyleColorTag {
            GHOSTTY_STYLE_COLOR_PALETTE => Some(palette[usize::from(color.value.palette)]),
            GHOSTTY_STYLE_COLOR_RGB => Some(color.value.rgb),
            _ => None,
        }
    }
}

unsafe fn read_cluster(
    cells: GhosttyRenderStateRowCells,
    col: u16,
    sequence: &mut [u32; MAX_CLUSTER],
) -> Result<usize, RenderError> {
    let mut buffer = GhosttyCodepointBuffer {
        ptr: sequence.as_mut_ptr(),
        cap: sequence.len(),
        len: 0,
    };
    // The iterator is positioned on a valid row. The buffer describes a live writable slice.
    unsafe {
        check(ghostty_render_state_row_cells_select(cells, col))?;
        match ghostty_render_state_row_cells_get(
            cells,
            GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_BUF,
            out(&mut buffer),
        ) {
            GHOSTTY_SUCCESS => Ok(buffer.len),
            GHOSTTY_OUT_OF_SPACE => Ok(0),
            error => Err(RenderError(error)),
        }
    }
}

fn rgba(rgb: GhosttyColorRgb, alpha: u8) -> u32 {
    u32::from_le_bytes([rgb.r, rgb.g, rgb.b, alpha])
}

#[cfg(test)]
#[path = "tests/render.rs"]
mod tests;
