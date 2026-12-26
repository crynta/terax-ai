//! Ghostty owns image storage and resolves both pinned and Unicode placements.
//! The client keeps a mirror of images it has seen, including offscreen ones.
use super::{RenderError, check, out};
use crate::Terminal;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ptr::{null, null_mut},
};
use terax_vt_sys::*;

type Quad = [u32; 12];
const FIELDS: [GhosttyRenderStateImageData; 12] = [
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
];
struct IteratorGuard(GhosttyRenderStateImageIterator);
impl Drop for IteratorGuard {
    fn drop(&mut self) {
        unsafe { ghostty_render_state_image_iterator_free(self.0) }
    }
}

#[derive(Default)]
pub(super) struct Images {
    // (screen, protocol id) -> (Ghostty generation, client id)
    rows: BTreeMap<u16, Vec<Run>>,
    sent: HashMap<(bool, u32), (u64, u32)>,
    placements: Vec<Quad>,
    next: u32,
    reset: bool,
}
fn word(bytes: &mut Vec<u8>, n: u32) {
    bytes.extend(n.to_le_bytes());
}

impl Images {
    pub(super) fn invalidate(&mut self) {
        self.sent.clear();
        self.placements.clear();
        self.reset = true;
    }
    pub(super) fn capture(
        &mut self,
        t: &mut Terminal,
        state: GhosttyRenderState,
    ) -> Result<Vec<u8>, RenderError> {
        if !t.saw_apc && self.rows.is_empty() && self.placements.is_empty() {
            return Ok(Vec::new());
        }
        let alt = t.alternate_screen().map_err(|e| RenderError(e.0))?;
        let mut graphics: GhosttyKittyGraphics = null_mut();
        let mut iter = IteratorGuard(null_mut());
        // SAFETY: all handles are borrowed during one render snapshot. The iterator
        // writes exactly twelve 32-bit fields (signed coordinates keep their bits).
        unsafe {
            check(ghostty_terminal_get(
                t.raw(),
                GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS,
                out(&mut graphics),
            ))?;
            check(ghostty_render_state_image_iterator_new(null(), &mut iter.0))?;
            check(ghostty_render_state_get(
                state,
                GHOSTTY_RENDER_STATE_DATA_IMAGE_ITERATOR,
                out(&mut iter.0),
            ))?;
        }
        let old_len = self.sent.len();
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
        let mut changed = self.reset || self.sent.len() != old_len;
        let mut placements = Vec::new();
        let mut bytes = Vec::new();
        let mut uploads = 0;
        let mut visible = HashSet::new();
        while placements.len() < 65536
            && unsafe { ghostty_render_state_image_iterator_next(iter.0) }
        {
            let mut quad = [0u32; 12];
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
                let Some(generation) = upload(image, self.next, &mut bytes)? else {
                    continue;
                };
                self.sent.insert(key, (generation, self.next));
                uploads += 1;
                changed = true;
            }
            visible.insert(id);
            visible.insert(id & 0x00ff_ffff);
            quad[0] = self.sent[&key].1;
            placements.push(quad);
        }
        self.missing(t, alt, &visible, &mut placements);
        if !changed && placements == self.placements {
            return Ok(bytes);
        }
        self.reset = false;
        self.placements = placements;
        // Upload count, uploads (id, w, h, byte length, pixels), live id set,
        // ordered placement count and quads. No image bytes in the JSON trailer.
        if uploads == 0 {
            word(&mut bytes, 0)
        } else {
            bytes[..4].copy_from_slice(&u32::to_le_bytes(uploads));
        }
        word(&mut bytes, self.sent.len() as u32);
        for (_, handle) in self.sent.values() {
            word(&mut bytes, *handle);
        }
        word(&mut bytes, self.placements.len() as u32);
        for &n in self.placements.as_flattened() {
            word(&mut bytes, n);
        }
        Ok(bytes)
    }
}

fn upload(
    image: GhosttyKittyGraphicsImage,
    handle: u32,
    bytes: &mut Vec<u8>,
) -> Result<Option<u64>, RenderError> {
    let mut width = 0u32;
    let mut height = 0u32;
    let mut generation = 0u64;
    let mut pixels = GhosttyString {
        ptr: null(),
        len: 0,
    };
    // SAFETY: width and height are u32, generation u64, pixels a borrowed
    // GhosttyString. Copy before any terminal mutation can free the storage.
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
        if !(1..=4).any(|n| pixels.len == n * area) {
            return Ok(None);
        }
        if bytes.is_empty() {
            word(bytes, 0)
        }
        for n in [handle, width, height, pixels.len as u32] {
            word(bytes, n);
        }
        bytes.extend_from_slice(std::slice::from_raw_parts(pixels.ptr, pixels.len));
    }
    Ok(Some(generation))
}

// Sparse runs from dirty rows. Ghostty preserves Unicode placeholders
// through scrollback/reflow even if their raster has since been evicted.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Run {
    left: u16,
    right: u16,
    fg: u32,
    underline: u32,
}

impl Images {
    pub(super) fn clear_rows(&mut self) {
        self.rows.clear()
    }
    pub(super) fn clear_row(&mut self, y: u16) {
        self.rows.remove(&y);
    }
    pub(super) fn placeholder(&mut self, y: u16, x: u16, fg: u32, underline: u32) {
        let runs = self.rows.entry(y).or_default();
        if let Some(last) = runs.last_mut()
            && last.fg == fg
            && last.underline == underline
            && last.right == x
        {
            last.right += 1;
        } else {
            runs.push(Run {
                left: x,
                right: x + 1,
                fg,
                underline,
            });
        }
    }

    fn missing(&self, t: &mut Terminal, alt: bool, visible: &HashSet<u32>, quads: &mut Vec<Quad>) {
        if self.rows.is_empty() && t.footprints().is_empty() {
            return;
        }
        let (cw, ch, height) = t.image_metrics();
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
                ]);
            }
        };
        let mut blocks: Vec<(Run, u16, u16)> = Vec::new();
        let mut previous = HashMap::new();
        for (&y, runs) in &self.rows {
            for &run in runs {
                let id = run.fg.swap_bytes() >> 8;
                if visible.contains(&id) {
                    continue;
                }
                let index = previous.entry(run).or_insert(blocks.len());
                if *index < blocks.len() && blocks[*index].2 == y {
                    blocks[*index].2 += 1;
                } else {
                    *index = blocks.len();
                    blocks.push((run, y, y + 1));
                }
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
            return;
        };
        let top = history.saturating_sub(offset) as i64;
        let pins = t.footprints();
        pins.retain(|p| {
            if alt != p.alt {
                return alt;
            }
            let Ok(Some(cell)) = p.start.position() else {
                return false;
            };
            let y = i64::from(cell.row) - top;
            if y < i64::from(height)
                && y + i64::from(p.rows) > 0
                && (p.id == 0 || !visible.contains(&p.id))
            {
                tile(cell.col.into(), y as u32, p.cols, p.rows);
            }
            true
        });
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
        let frame = bridge.capture(&mut t).unwrap();
        let data = &frame.images;
        assert_eq!(word_at(data, 0), 1);
        assert_eq!(&data[20..28], &[255, 0, 0, 255, 0, 255, 0, 255]);
        assert_eq!(word_at(data, 9), 1);
        assert_eq!(word_at(data, 11), 1);
        assert_eq!(word_at(data, 14), 2);
        assert_eq!(word_at(data, 18), 1);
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
