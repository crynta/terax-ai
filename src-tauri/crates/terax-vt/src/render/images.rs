//! Ghostty owns image storage and resolves both pinned and Unicode placements.
//! The client keeps a mirror of images it has seen, including offscreen ones.
use super::{RenderError, check, out};
use crate::Terminal;
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    ptr::{null, null_mut},
};
use terax_vt_sys::*;

// Only the first twelve words are transmitted. The rest resolve draw order
// and distinguish the placement requested by a placeholder from its siblings.
const Z: usize = 12;
const KIND: usize = 13;
const PLACEMENT_ID: usize = 14;
const GRID_COLS: usize = 15;
type Quad = [u32; 16];
type PlacementKey = (u32, u32);
const FIELDS: [GhosttyRenderStateImageData; 16] = [
    GHOSTTY_RENDER_STATE_IMAGE_DATA_IMAGE_ID,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_LAYER,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_COL,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_VIEWPORT_ROW,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_X,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_CELL_OFFSET_Y,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_WIDTH,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_PIXEL_HEIGHT,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_X,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_Y,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_WIDTH,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_SOURCE_HEIGHT,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_Z,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_KIND,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_KITTY_PLACEMENT_ID,
    GHOSTTY_RENDER_STATE_IMAGE_DATA_GRID_COLS,
];
struct IteratorGuard(GhosttyRenderStateImageIterator);
impl Drop for IteratorGuard {
    fn drop(&mut self) {
        unsafe { ghostty_render_state_image_iterator_free(self.0) }
    }
}

#[derive(Default)]
pub(super) struct Images {
    rows: BTreeMap<u16, Vec<Run>>,
    // (screen, protocol id) -> (Ghostty generation, client id)
    sent: HashMap<(bool, u32), (u64, u32)>,
    placements: Vec<Quad>,
    next: u32,
    reset: bool,
    storage: Option<(bool, u64)>,
    layout: Option<(u64, u64)>,
    #[cfg(test)]
    scans: (usize, usize),
}
fn word(bytes: &mut Vec<u8>, n: u32) {
    bytes.extend(n.to_le_bytes());
}

impl Images {
    pub(super) fn invalidate(&mut self) {
        self.sent.clear();
        self.placements.clear();
        self.reset = true;
        self.storage = None;
        self.layout = None;
    }
    pub(super) fn capture(
        &mut self,
        t: &mut Terminal,
        state: GhosttyRenderState,
    ) -> Result<(Vec<u8>, ImageTransfer), RenderError> {
        let hints = t.hints.as_ref().map_or(0, |h| h.revision);
        if hints == 0 && self.rows.is_empty() && self.placements.is_empty() {
            return Ok(Default::default());
        }
        let alt = t.alternate_screen().map_err(|e| RenderError(e.0))?;
        let mut graphics: GhosttyKittyGraphics = null_mut();
        let (mut storage, mut layout) = (0u64, 0u64);
        // SAFETY: both generations are u64 and borrowed from this snapshot.
        unsafe {
            check(ghostty_terminal_get(
                t.raw(),
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                out(&mut graphics),
            ))?;
            check(ghostty_kitty_graphics_get(
                graphics,
                GHOSTTY_KITTY_GRAPHICS_DATA_GENERATION,
                out(&mut storage),
            ))?;
            check(ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_IMAGE_PLACEMENTS_GENERATION,
                out(&mut layout),
            ))?;
        }
        let storage_changed = self.storage != Some((alt, storage));
        if !storage_changed && self.layout == Some((layout, hints)) {
            return Ok(Default::default());
        }
        #[cfg(test)]
        {
            self.scans.0 += usize::from(storage_changed);
            self.scans.1 += 1;
        }
        let mut iter = IteratorGuard(null_mut());
        unsafe {
            check(ghostty_render_state_image_iterator_new(null(), &mut iter.0))?;
            check(ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR,
                out(&mut iter.0),
            ))?;
        }
        let old_len = self.sent.len();
        if storage_changed {
            self.sent.retain(|&(screen, id), &mut (generation, _)| {
                if screen != alt {
                    return alt;
                }
                let mut current = 0u64;
                unsafe {
                    let image = ghostty_kitty_graphics_image(graphics, id);
                    !image.is_null()
                        && ghostty_kitty_graphics_image_get(
                            image,
                            GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION,
                            out(&mut current),
                        ) == GHOSTTY_SUCCESS
                        && current == generation
                }
            });
        }
        let mut changed = self.reset || self.sent.len() != old_len;
        let mut placements = Vec::new();
        let mut bytes = Vec::new();
        let mut uploads = ImageTransfer::default();
        let mut visible = HashSet::new();
        while placements.len() < 65536
            && unsafe { ghostty_render_state_image_iterator_next(iter.0) }
        {
            // Every field is 32 bits. Signed coordinates and z keep their bits.
            let mut quad = [0u32; FIELDS.len()];
            let mut fields = quad.each_mut().map(out);
            unsafe {
                check(ghostty_render_state_image_get_multi(
                    iter.0,
                    FIELDS.len(),
                    FIELDS.as_ptr(),
                    fields.as_mut_ptr(),
                    null_mut(),
                ))?
            }
            let id = quad[0];
            let key = (alt, id);
            if !self.sent.contains_key(&key) {
                if self.sent.len() >= 65536 {
                    continue;
                }
                let image = unsafe { ghostty_kitty_graphics_image(graphics, id) };
                self.next = self.next.wrapping_add(1).max(1);
                let Some((generation, len)) = describe(
                    image,
                    self.next,
                    &mut bytes,
                    crate::image_memory::SCREEN as usize - uploads.remaining,
                )?
                else {
                    continue;
                };
                self.sent.insert(key, (generation, self.next));
                uploads.pending.push_back((id, len as u32, generation));
                uploads.remaining += len;
                changed = true;
            }
            if quad[KIND] == GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_FIXED {
                visible.insert((id, quad[PLACEMENT_ID]));
            }
            quad[0] = self.sent[&key].1;
            placements.push(quad);
        }
        let watch_pins = self.missing(t, alt, &visible, &mut placements);
        self.storage = Some((alt, storage));
        self.layout = (!watch_pins).then_some((layout, hints));
        // Preserve the iterator order of equal keys.
        placements.sort_by_key(|q| (q[1], q[Z] as i32));
        if !changed && placements == self.placements {
            return Ok((bytes, uploads));
        }
        self.reset = false;
        self.placements = placements;
        // Upload count, uploads (id, w, h, byte length), live id set,
        // ordered placement count and quads. No image bytes in the JSON trailer.
        if uploads.pending.is_empty() {
            word(&mut bytes, 0)
        } else {
            bytes[..4].copy_from_slice(&u32::to_le_bytes(uploads.pending.len() as u32));
        }
        word(&mut bytes, self.sent.len() as u32);
        for (_, handle) in self.sent.values() {
            word(&mut bytes, *handle);
        }
        word(&mut bytes, self.placements.len() as u32);
        for &n in self.placements.iter().flat_map(|q| &q[..Z]) {
            word(&mut bytes, n);
        }
        Ok((bytes, uploads))
    }
}

/// The PTY stream holds only one bounded batch of pixels at a time.
/// Never keep a borrowed Ghostty pointer across terminal writes.
#[derive(Default)]
pub struct ImageTransfer {
    pending: VecDeque<(u32, u32, u64)>,
    offset: usize,
    remaining: usize,
}

impl ImageTransfer {
    pub fn remaining(&self) -> usize {
        self.remaining
    }

    /// False means the image was deleted, replaced or moved to an inactive
    /// screen. Discard this batch and start a fresh presentation in that case.
    pub fn read(
        &mut self,
        t: &Terminal,
        bytes: &mut Vec<u8>,
        limit: usize,
    ) -> Result<bool, RenderError> {
        let mut graphics: GhosttyKittyGraphics = null_mut();
        bytes.clear();
        bytes.reserve_exact(limit.min(self.remaining));
        // SAFETY: the session guard prevents terminal mutation while we
        // recheck each generation and copy its current pixel range.
        unsafe {
            check(ghostty_terminal_get(
                t.raw(),
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                out(&mut graphics),
            ))?;
            while let Some(&(id, len, expected)) = self.pending.front() {
                if bytes.len() == limit {
                    break;
                }
                let image = ghostty_kitty_graphics_image(graphics, id);
                if image.is_null() {
                    return Ok(false);
                }
                let mut generation = 0u64;
                check(ghostty_kitty_graphics_image_get(
                    image,
                    GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION,
                    out(&mut generation),
                ))?;
                if generation != expected {
                    return Ok(false);
                }
                let mut pixels = GhosttyString {
                    ptr: null(),
                    len: 0,
                };
                check(ghostty_kitty_graphics_image_get(
                    image,
                    GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS,
                    out(&mut pixels),
                ))?;
                if pixels.ptr.is_null() || pixels.len != len as usize {
                    return Ok(false);
                }
                let count = (pixels.len - self.offset).min(limit - bytes.len());
                bytes.extend_from_slice(std::slice::from_raw_parts(
                    pixels.ptr.add(self.offset),
                    count,
                ));
                self.remaining -= count;
                self.offset += count;
                if self.offset == pixels.len {
                    self.pending.pop_front();
                    self.offset = 0;
                }
            }
        }
        Ok(true)
    }
}

fn describe(
    image: GhosttyKittyGraphicsImage,
    handle: u32,
    bytes: &mut Vec<u8>,
    room: usize,
) -> Result<Option<(u64, usize)>, RenderError> {
    let mut width = 0u32;
    let mut height = 0u32;
    let mut generation = 0u64;
    let mut pixels = GhosttyString {
        ptr: null(),
        len: 0,
    };
    // SAFETY: width and height are u32, generation u64, pixels a borrowed
    // GhosttyString. Here only the length is needed.
    unsafe {
        for (field, dst) in [
            (GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_WIDTH, out(&mut width)),
            (GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_HEIGHT, out(&mut height)),
            (
                GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_GENERATION,
                out(&mut generation),
            ),
            (GHOSTTY_KITTY_GRAPHICS_IMAGE_DATA_PIXELS, out(&mut pixels)),
        ] {
            check(ghostty_kitty_graphics_image_get(image, field, dst))?;
        }
        if width == 0 || height == 0 || width > 8192 || height > 8192 || pixels.ptr.is_null() {
            return Ok(None);
        }
        let area = (width * height) as usize;
        if pixels.len > room.min(crate::image_memory::SINGLE)
            || !(1..=4).any(|n| pixels.len == n * area)
        {
            return Ok(None);
        }
        if bytes.is_empty() {
            word(bytes, 0)
        }
        for n in [handle, width, height, pixels.len as u32] {
            word(bytes, n);
        }
    }
    Ok(Some((generation, pixels.len)))
}

// Sparse runs from dirty rows. Ghostty preserves Unicode placeholders
// through scrollback/reflow even if their raster has since been evicted.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Run {
    left: u16,
    right: u16,
    image: u32,
    placement: u32,
}

impl Images {
    pub(super) fn clear_rows(&mut self) {
        self.rows.clear()
    }
    pub(super) fn clear_row(&mut self, y: u16) {
        self.rows.remove(&y);
    }
    #[cold]
    pub(super) unsafe fn placeholder(
        &mut self,
        y: u16,
        x: u16,
        cells: GhosttyRenderStateRowCells,
    ) -> Result<(), RenderError> {
        // Kitty uses the palette index itself, not the RGB displayed by the theme.
        fn id(color: GhosttyStyleColor) -> u32 {
            unsafe {
                match color.tag as GhosttyStyleColorTag {
                    GHOSTTY_STYLE_COLOR_PALETTE => color.value.palette.into(),
                    GHOSTTY_STYLE_COLOR_RGB => {
                        let c = color.value.rgb;
                        u32::from_be_bytes([0, c.r, c.g, c.b])
                    }
                    _ => 0,
                }
            }
        }
        let mut style: GhosttyStyle = unsafe { std::mem::zeroed() };
        unsafe {
            check(ghostty_render_state_row_cells_select(cells, x))?;
            check(ghostty_render_state_row_cells_get(
                cells,
                GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                out(&mut style),
            ))?;
        }
        let image = id(style.fg_color);
        let placement = id(style.underline_color);
        let runs = self.rows.entry(y).or_default();
        if let Some(last) = runs.last_mut()
            && last.image == image
            && last.placement == placement
            && last.right == x
        {
            last.right += 1;
        } else {
            runs.push(Run {
                left: x,
                right: x + 1,
                image,
                placement,
            });
        }
        Ok(())
    }

    fn missing(
        &self,
        t: &mut Terminal,
        alt: bool,
        visible: &HashSet<PlacementKey>,
        quads: &mut Vec<Quad>,
    ) -> bool {
        if self.rows.is_empty() && t.footprints().is_empty() {
            return false;
        }
        let (cw, ch, height) = t.image_metrics();
        // Ghostty resolves virtual placements one row at a time. Subtract
        // those exact spans, including when two ids share their low 24 bits.
        let covered: BTreeMap<_, _> = quads
            .iter()
            .filter(|q| q[KIND] == GHOSTTY_RENDER_STATE_KITTY_PLACEMENT_KIND_VIRTUAL)
            .map(|q| ((q[3] as u16, q[2] as u16), (q[2] + q[GRID_COLS]) as u16))
            .collect();
        let mut occupied: HashSet<_> = quads.iter().map(|q| (q[2], q[3])).collect();
        // Handle zero requests a local, constant-size tile. It costs no
        // image budget, sends no pixels and writes nothing into the grid.
        let mut tile = |x: u32, y: u32, w: u32, h: u32| {
            if quads.len() < 65536 && occupied.insert((x, y)) {
                quads.push([
                    0,
                    1,
                    x,
                    y,
                    0,
                    0,
                    w.saturating_mul(cw),
                    h.saturating_mul(ch),
                    0,
                    0,
                    0,
                    0,
                    (-1i32) as u32,
                    0,
                    0,
                    0,
                ]);
            }
        };
        let mut blocks: Vec<(Run, u16, u16)> = Vec::new();
        let mut previous = HashMap::new();
        for (&y, runs) in &self.rows {
            for &run in runs {
                let mut missing = |left, right| {
                    if left >= right {
                        return;
                    }
                    let piece = Run { left, right, ..run };
                    let index = previous.entry(piece).or_insert(blocks.len());
                    if *index < blocks.len() && blocks[*index].2 == y {
                        blocks[*index].2 += 1;
                    } else {
                        *index = blocks.len();
                        blocks.push((piece, y, y + 1));
                    }
                };
                let mut left = run.left;
                for (&(_, start), &end) in covered.range((y, run.left)..(y, run.right)) {
                    missing(left, start);
                    left = end;
                }
                missing(left, run.right);
            }
        }
        for (run, y, end) in blocks {
            tile(
                run.left.into(),
                y.into(),
                (run.right - run.left).into(),
                (end - y).into(),
            );
        }

        let Ok((offset, history)) = t.scroll_position() else {
            return true;
        };
        let top = history.saturating_sub(offset) as i64;
        let mut unresolved = false;
        let pins = t.footprints();
        pins.retain(|p| {
            if alt != p.alt {
                return alt;
            }
            let Ok(Some(cell)) = p.start.position() else {
                return false;
            };
            let y = i64::from(cell.row) - top;
            if !visible.contains(&(p.id, p.placement)) {
                let on_screen = y < i64::from(height) && y + i64::from(p.rows) > 0;
                // Refused or evicted ordinary displays move independently of
                // Ghostty's placement list. Follow their pins on subsequent frames.
                unresolved |= on_screen || !self.sent.contains_key(&(alt, p.id));
                if on_screen {
                    tile(cell.col.into(), y as u32, p.cols, p.rows);
                }
            }
            true
        });
        unresolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RenderBridge;
    fn word_at(bytes: &[u8], i: usize) -> u32 {
        u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap())
    }

    fn fixture() -> (Terminal, RenderBridge) {
        let mut t = Terminal::new(40, 8, 100).unwrap();
        t.resize_pixels(40, 8, 400, 160).unwrap();
        (t, RenderBridge::new().unwrap())
    }
    fn check_tile(bridge: &mut RenderBridge, t: &mut Terminal, w: u32, h: u32) {
        let images = bridge.capture(t).unwrap().images;
        assert_eq!(images.len(), 60, "{images:?}");
        assert_eq!(word_at(&images, 0), 0);
        assert_eq!(word_at(&images, 1), 0);
        assert_eq!(word_at(&images, 2), 1);
        assert_eq!(word_at(&images, 3), 0);
        assert_eq!((word_at(&images, 9), word_at(&images, 10)), (w, h));
    }

    #[test]
    fn screen_erase_retires_only_active_picture_hints() {
        for markers in [false, true] {
            for erased in [b"\x1b[2J".as_slice(), b"\x1b[?2J"] {
                for split in 0..=erased.len() {
                    let (mut t, mut bridge) = fixture();
                    t.enable_markers(markers);
                    t.write(b"\x1b_Ga=T,i=42,C=1,f=24,s=1,v=1,c=4,r=2;AAAA\x1b\\");
                    t.write(&erased[..split]);
                    t.write(&erased[split..]);
                    t.write(b"next command");
                    assert!(bridge.capture(&mut t).unwrap().images.is_empty());
                    assert!(t.footprints().is_empty());
                }
            }

            let (mut t, mut bridge) = fixture();
            t.enable_markers(markers);
            t.write(b"\x1b_Ga=T,i=1,C=1,f=100,c=2,r=1;AAAA\x1b\\");
            t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
            t.write(b"\x1b_Ga=T,i=2,C=1,f=100,c=4,r=2;AAAA\x1b\\");
            t.write(b"\x1b[0J\x1b[1J\x1b[2K");
            check_tile(&mut bridge, &mut t, 40, 40);
            t.write(b"\x1b[2J");
            assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
            t.scroll_to(100).unwrap();
            check_tile(&mut bridge, &mut t, 20, 20);
            t.write(b"\x1b[3J");
            assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
        }
    }

    #[test]
    fn history_erase_and_alternate_screen_do_not_clear_primary_hints() {
        for markers in [false, true] {
            let (mut t, mut bridge) = fixture();
            t.enable_markers(markers);
            t.write(b"\x1b_Ga=T,i=1,C=1,f=100,c=2,r=1;AAAA\x1b\\");
            t.write(b"\x1b[?1049h\x1b_Ga=T,i=2,C=1,f=100,c=3,r=1;AAAA\x1b\\\x1b[2J\x1b[?1049l");
            t.write(b"\x1b[3J");
            check_tile(&mut bridge, &mut t, 20, 20);
            t.write(b"text\x1b[22J");
            assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
            t.scroll_to(100).unwrap();
            check_tile(&mut bridge, &mut t, 20, 20);
            t.write(b"\x1b[?3J");
            assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
        }
    }

    #[test]
    fn probes_and_unrelated_text_do_not_scan_images() {
        let (mut t, mut bridge) = fixture();
        t.write(b"\x1b_Ga=q,i=7,f=24,s=1,v=1;AAAA\x1b\\");
        for _ in 0..10 {
            t.write(b"\rtext");
            assert!(bridge.capture(&mut t).unwrap().images.is_empty());
        }
        assert_eq!(bridge.images.scans, (0, 0));
        t.write(b"\x1b_Ga=T,i=42,C=1,f=24,s=1,v=1,c=4,r=2;AAAA\x1b\\");
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
        t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 3), 0);
        for _ in 0..10 {
            t.write(b"\rtext");
            assert!(bridge.capture(&mut t).unwrap().images.is_empty());
        }
        assert_eq!(bridge.images.scans, (1, 2));
        t.scroll_to(100).unwrap();
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 3), 1);
        assert_eq!(bridge.images.scans, (1, 3));
        t.write(b"\x1b_Ga=d,d=I,i=42\x1b\\");
        assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
        assert_eq!(bridge.images.scans, (2, 4));
    }

    #[test]
    fn implicit_placement_ids_and_unstyled_cells_are_preserved() {
        let (mut t, mut bridge) = fixture();
        t.write("\x1b_Ga=T,i=42,U=1,p=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\\x1b[38;5;42m\u{10eeee}\u{305}\u{305}\x1b[0m\u{10eeee}".as_bytes());
        let images = bridge.capture(&mut t).unwrap().images;
        assert_eq!(word_at(&images, 7), 2);
        assert_ne!(word_at(&images, 8), 0);
        assert_eq!(word_at(&images, 20), 0);
        assert_eq!(word_at(&images, 22), 1);
    }

    #[test]
    fn overlapping_pictures_are_drawn_by_signed_z_in_either_transmission_order() {
        for (lower, higher) in [(1, 9), (-9, -1), (-1, 1)] {
            for order in [[(1, lower), (2, higher)], [(2, higher), (1, lower)]] {
                let (mut t, mut bridge) = fixture();
                for (id, z) in order {
                    t.write(
                        format!("\x1b_Ga=T,i={id},C=1,f=24,s=1,v=1,c={id},r=1,z={z};AAAA\x1b\\")
                            .as_bytes(),
                    );
                }
                let images = bridge.capture(&mut t).unwrap().images;
                assert_eq!(word_at(&images, 12), 2);
                assert_eq!((word_at(&images, 19), word_at(&images, 31)), (10, 20));
            }
        }
    }

    #[test]
    fn relative_children_follow_the_parent_without_a_cursor_tile() {
        for data in [
            "AAAA/wAA",
            "AAAA\x1b\\\x1b_Gm=0;/wAA",
            "AAAA\x1b\\\x1b_Ga=T,m=0;/wAA",
        ] {
            let (mut t, mut bridge) = fixture();
            t.write(b"\x1b_Ga=T,i=1,p=1,C=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\\x1b[5;1H");
            let more = u8::from(data.contains('\x1b'));
            t.write(
                format!(
                    "\x1b_Ga=T,i=2,p=2,P=1,Q=1,H=2,C=1,f=24,s=2,v=1,c=1,r=1,m={more};{data}\x1b\\"
                )
                .as_bytes(),
            );
            let images = bridge.capture(&mut t).unwrap().images;
            assert_eq!(word_at(&images, 0), 2);
            assert_eq!(word_at(&images, 12), 2);
            let mut cells = [
                (word_at(&images, 15), word_at(&images, 16)),
                (word_at(&images, 27), word_at(&images, 28)),
            ];
            cells.sort();
            assert_eq!(cells, [(0, 0), (2, 0)]);
            assert_eq!(t.footprints().len(), 1);
        }
    }

    #[test]
    fn a_retransmission_replaces_old_pins_but_a_placement_adds_one() {
        for (command, count) in [
            ("a=T,i=42,p=2,C=1,f=24,s=1,v=1;AAAA", 1),
            (
                "a=T,i=42,p=2,C=1,f=24,s=2,v=1,m=1;AAAA\x1b\\\x1b_Gm=0;AAAA",
                1,
            ),
            ("a=p,i=42,p=2,C=1", 2),
        ] {
            let (mut t, mut bridge) = fixture();
            t.write(b"\x1b_Ga=T,i=42,p=1,C=1,f=24,s=1,v=1;AAAA\x1b\\\x1b[5;1H");
            t.write(format!("\x1b_G{command}\x1b\\").as_bytes());
            let images = bridge.capture(&mut t).unwrap().images;
            assert_eq!(word_at(&images, 7), count);
            assert_eq!(t.footprints().len(), count as usize);
            if count == 1 {
                assert_eq!(word_at(&images, 11), 4);
            }
        }
    }

    #[test]
    fn a_virtual_run_with_same_low_bits_does_not_hide_missing_high_id() {
        let (mut t, mut bridge) = fixture();
        t.write(b"\x1b_Ga=T,i=42,U=1,p=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\");
        t.write("\x1b[38;2;0;0;42;58;2;0;0;1m\u{10eeee}\u{305}\u{305}\r\n\u{10eeee}\u{305}\u{305}\u{30d}".as_bytes());
        let images = bridge.capture(&mut t).unwrap().images;
        assert_eq!(word_at(&images, 7), 2);
        assert_ne!(word_at(&images, 8), 0);
        assert_eq!(word_at(&images, 20), 0);
        assert_eq!(word_at(&images, 23), 1);
    }

    #[test]
    fn one_virtual_placement_does_not_hide_a_missing_sibling() {
        for colors in ["38;2;0;0;42;58;2;0;0;1", "38;5;42;58;5;1"] {
            let (mut t, mut bridge) = fixture();
            t.write(b"\x1b_Ga=T,i=42,U=1,p=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\");
            t.write(
                format!(
                    "\x1b[{colors}m\u{10eeee}\u{305}\u{305}\x1b[58;2;0;0;2m\u{10eeee}\u{305}\u{305}"
                )
                .as_bytes(),
            );
            let images = bridge.capture(&mut t).unwrap().images;
            assert_eq!(word_at(&images, 7), 2);
            assert_ne!(word_at(&images, 8), 0);
            assert_eq!(word_at(&images, 20), 0);
            assert_eq!(word_at(&images, 22), 1);
        }
    }

    #[test]
    fn quiet_refusals_cover_the_display_once_and_leave_no_text() {
        for medium in ["t=f", "t=t", "t=s", "f=999", "f=100"] {
            let (mut t, mut bridge) = fixture();
            for byte in format!("\x1b_Ga=T,q=2,{medium},c=12,r=3;AAAA\x1b\\").bytes() {
                t.write(&[byte]);
            }
            assert!(t.take_replies().is_empty());
            check_tile(&mut bridge, &mut t, 120, 60);
            assert!(bridge.capture(&mut t).unwrap().images.is_empty());
            assert_eq!(t.count_matches("Picture").unwrap(), 0);
            t.clear().unwrap();
            assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
        }
    }

    #[test]
    fn rejected_virtual_cells_coalesce_and_follow_scrollback() {
        let (mut t, mut bridge) = fixture();
        t.write(b"\x1b_Ga=T,i=42,U=1,q=2,f=100,c=2,r=2;AAAA\x1b\\\x1b[38;2;0;0;42m");
        let cells = "\u{10eeee}\u{305}\u{305}\u{10eeee}\u{305}\u{30d}\r\n\u{10eeee}\u{30d}\u{305}\u{10eeee}\u{30d}\u{30d}";
        t.write(cells.as_bytes());
        check_tile(&mut bridge, &mut t, 20, 40);
        t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
        t.scroll_to(100).unwrap();
        check_tile(&mut bridge, &mut t, 20, 40);
        t.resize_pixels(40, 8, 800, 320).unwrap();
        check_tile(&mut bridge, &mut t, 40, 80);
    }

    #[test]
    fn evicted_virtual_image_has_a_tile_when_scrolled_back() {
        let (mut t, mut bridge) = fixture();
        t.image_limit(4).unwrap();
        t.write("\x1b_Ga=T,i=42,U=1,p=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\\x1b[38;2;0;0;42;58;2;0;0;1m\u{10eeee}\u{305}\u{305}".as_bytes());
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
        t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        t.write(b"\x1b_Ga=t,i=11,f=24,s=1,v=1;AAAA\x1b\\");
        let _ = bridge.capture(&mut t).unwrap();
        t.scroll_to(100).unwrap();
        check_tile(&mut bridge, &mut t, 10, 20);
    }

    #[test]
    fn evicted_fixed_image_has_a_tile_when_scrolled_back() {
        let (mut t, mut bridge) = fixture();
        t.image_limit(4).unwrap();
        t.write(b"\x1b_Ga=T,i=10,c=4,r=2,f=24,s=1,v=1;AAAA\x1b\\");
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
        t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        t.write(b"\x1b_Ga=t,i=11,f=24,s=1,v=1;AAAA\x1b\\");
        let _ = bridge.capture(&mut t).unwrap();
        t.scroll_to(100).unwrap();
        check_tile(&mut bridge, &mut t, 40, 40);
        t.write(b"\x1bc");
        assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
    }

    #[test]
    fn one_read_cannot_finish_two_images_in_a_single_turn() {
        for markers in [false, true] {
            let (mut t, mut bridge) = fixture();
            t.enable_markers(markers);
            let input =
                b"\x1b_Ga=T,i=1,f=24,s=1,v=1;AAAA\x1b\\\x1b_Ga=T,i=2,f=24,s=1,v=1;AAAA\x1b\\";
            let n = t.write_step(input);
            assert!(n > 0 && n < input.len());
            assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
            t.write(&input[n..]);
            assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
        }
    }
    #[test]
    fn transmits_once_until_replaced_or_resynced() {
        let mut t = Terminal::new(40, 8, 100).unwrap();
        t.resize_pixels(40, 8, 400, 160).unwrap();
        let mut bridge = RenderBridge::new().unwrap();
        let cmd = b"\x1b_Ga=T,i=42,f=32,s=2,v=1,c=2,r=1,z=-1,x=1,w=1,X=2,Y=3;/wAA/wD/AP8=\x1b\\";
        t.write(cmd);
        let mut frame = bridge.capture(&mut t).unwrap();
        let data = &frame.images;
        assert_eq!(word_at(data, 0), 1);
        let mut pixels = Vec::new();
        assert!(frame.uploads.read(&t, &mut pixels, 8).unwrap());
        assert_eq!(pixels, &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(word_at(data, 7), 1);
        assert_eq!(word_at(data, 9), 1);
        assert_eq!(word_at(data, 12), 2);
        assert_eq!(word_at(data, 16), 1);
        assert!(bridge.capture(&mut t).unwrap().images.is_empty());
        t.write(b"\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n");
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 0);
        t.scroll_to(100).unwrap();
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 0);
        t.write(b"\x1b[?1049h");
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 0);
        t.write(b"\x1b[?1049l");
        t.scroll_to(100).unwrap();
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 0);
        bridge.request_full_refresh();
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 1);
        t.write(b"\x1b_Ga=d,d=I,i=42\x1b\\");
        assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
    }
    #[test]
    fn resolves_virtual_and_drops_on_reset() {
        let mut t = Terminal::new(40, 8, 100).unwrap();
        t.resize_pixels(40, 8, 400, 160).unwrap();
        let mut bridge = RenderBridge::new().unwrap();
        t.write("\x1b_Ga=T,i=42,U=1,p=1,f=24,s=1,v=1,c=1,r=1;AAAA\x1b\\\x1b[38;2;0;0;42;58;2;0;0;1m\u{10eeee}\u{305}\u{305}".as_bytes());
        let f = bridge.capture(&mut t).unwrap();
        assert_eq!(word_at(&f.images, 0), 1);
        assert!(f.glyphs.iter().all(|g| !g.codepoints.contains(&0x10eeee)));
        t.resize_pixels(20, 8, 400, 320).unwrap();
        assert_eq!(word_at(&bridge.capture(&mut t).unwrap().images, 0), 0);
        t.write(b"\x1bc");
        assert_eq!(bridge.capture(&mut t).unwrap().images, [0; 12]);
    }
}
