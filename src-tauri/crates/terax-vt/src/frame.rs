use std::sync::Arc;

use crate::render::{Cursor, Glyph, RowMetadata};

/// One logical render update. Full tables and packed row records are available
/// in-process; only their deltas are written by the encoder.
#[non_exhaustive]
pub struct RenderFrame<'a> {
    pub images: Vec<u8>,
    pub uploads: crate::render::ImageTransfer,
    pub rows: u16,
    pub cols: u16,
    pub epoch: u32,
    pub cursor: Cursor,
    pub full_damage: bool,
    pub damaged_rows: &'a [u16],
    pub records: &'a [[u32; 4]],
    pub link_ids: &'a [u32],
    pub row_metadata: &'a [RowMetadata],
    pub blinking_cells: u32,
    pub glyphs: &'a [Glyph],
    pub glyph_start: usize,
    pub links: &'a [Arc<[u8]>],
    pub link_start: usize,
    pub links_reset: bool,
}

pub const PTY_CHUNK_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameSizeError;

impl std::fmt::Display for FrameSizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("terminal render frame exceeds the 32-bit wire size")
    }
}

impl std::error::Error for FrameSizeError {}

impl RenderFrame<'_> {
    /// Reuse the destination buffer for one little-endian frame.
    ///
    /// The u32 length includes itself. It is followed by the four-byte magic
    /// and version, flags (u16), dimensions (u16 each), and epoch (u32).
    /// Next are the cursor (row and column u16, style and flags u8, RGBA u32),
    /// then the counts of new glyphs (u32), new links (u32) and rows (u16),
    /// followed by the visible blinking glyph count (u32).
    /// Glyph entries carry id, style, length and codepoints (all u32).
    /// Link entries carry id and length (u32) followed by URI bytes.
    /// Each damaged row carries its index, flags, selection bounds (all u16),
    /// the packed cells, and a sparse link map (u16 count then u16 column and
    /// u32 id per link). A row's link map replaces the previous row's map.
    ///
    /// Bit 0 in the frame flags invalidates all rows, bit 1 resets links.
    /// Bit 2 adds bitmap descriptors and placements after the rows. Send
    /// the upload bytes in order after the length-delimited frame.
    /// Cursor flags from bit 0 are visible, blinking, then wide-tail.
    /// Row flags from bit 0 are wrapped, selected, then a trailing spacer head.
    /// Frames with explicit ASCII spaces use TVT v2. Row flag bit 3 adds
    /// the first space column and exclusive end (u16 each) after that row's
    /// links. The packed GPU records stay byte-identical to the WASM model.
    pub fn encode(&self, dst: &mut Vec<u8>) -> Result<(), FrameSizeError> {
        let cols = usize::from(self.cols);
        let mut size = 42u64 + self.images.len() as u64;
        for glyph in &self.glyphs[self.glyph_start..] {
            size += 12 + 4 * glyph.codepoints.len() as u64;
        }
        for uri in &self.links[self.link_start..] {
            size += 8 + uri.len() as u64;
        }
        size += (10 + 16 * cols as u64) * self.damaged_rows.len() as u64;
        let mut version = 1;
        for &row in self.damaged_rows {
            if self.row_metadata[usize::from(row)].spaces.is_some() {
                size += 4;
                version = 2;
            }
            let start = usize::from(row) * cols;
            size += 6 * self.link_ids[start..start + cols]
                .iter()
                .filter(|&&id| id != 0)
                .count() as u64;
        }
        let wire_size = u32::try_from(size).map_err(|_| FrameSizeError)?;
        let capacity = usize::try_from(wire_size).map_err(|_| FrameSizeError)?;
        dst.clear();
        dst.try_reserve(capacity).map_err(|_| FrameSizeError)?;

        put_u32(dst, wire_size);
        dst.extend_from_slice(b"TVT");
        dst.push(version);
        put_u16(
            dst,
            u16::from(self.full_damage)
                | (u16::from(self.links_reset) << 1)
                | (u16::from(!self.images.is_empty()) << 2),
        );
        put_u16(dst, self.cols);
        put_u16(dst, self.rows);
        put_u32(dst, self.epoch);
        put_u16(dst, self.cursor.row);
        put_u16(dst, self.cursor.col);
        dst.push(self.cursor.style);
        dst.push(
            u8::from(self.cursor.visible)
                | (u8::from(self.cursor.blinking) << 1)
                | (u8::from(self.cursor.wide_tail) << 2),
        );
        put_u32(dst, self.cursor.color_rgba);
        put_u32(dst, (self.glyphs.len() - self.glyph_start) as u32);
        put_u32(dst, (self.links.len() - self.link_start) as u32);
        put_u16(dst, self.damaged_rows.len() as u16);
        put_u32(dst, self.blinking_cells);

        for (index, glyph) in self.glyphs.iter().enumerate().skip(self.glyph_start) {
            put_u32(dst, index as u32 + 1);
            put_u32(dst, glyph.style);
            put_u32(dst, glyph.codepoints.len() as u32);
            put_words(dst, &glyph.codepoints);
        }
        for (index, uri) in self.links.iter().enumerate().skip(self.link_start) {
            put_u32(dst, index as u32 + 1);
            put_u32(dst, uri.len() as u32);
            dst.extend_from_slice(uri);
        }

        for &row in self.damaged_rows {
            let metadata = self.row_metadata[usize::from(row)];
            let start = usize::from(row) * cols;
            let (selection_start, selection_end) = metadata.selection.unwrap_or((0, 0));
            put_u16(dst, row);
            put_u16(
                dst,
                u16::from(metadata.wrapped)
                    | (u16::from(metadata.selection.is_some()) << 1)
                    | (u16::from(metadata.spacer_head) << 2)
                    | (u16::from(metadata.spaces.is_some()) << 3),
            );
            put_u16(dst, selection_start);
            put_u16(dst, selection_end);
            put_words(dst, self.records[start..start + cols].as_flattened());
            let count_offset = dst.len();
            put_u16(dst, 0);
            let mut count = 0u16;
            for (col, &id) in self.link_ids[start..start + cols].iter().enumerate() {
                if id != 0 {
                    put_u16(dst, col as u16);
                    put_u32(dst, id);
                    count += 1;
                }
            }
            dst[count_offset..count_offset + 2].copy_from_slice(&count.to_le_bytes());
            if let Some((first, end)) = metadata.spaces {
                put_u16(dst, first);
                put_u16(dst, end);
            }
        }
        // Flag bit 2 adds binary image updates after the last row.
        dst.extend_from_slice(&self.images);
        debug_assert_eq!(dst.len(), capacity);
        Ok(())
    }
}

/// Split an encoded frame into byte-stream chunks for the existing PTY v2
/// 64 KiB chunk cap. Large logical frames can span pull responses. The
/// receiver needs the whole length-prefixed frame before applying its deltas.
pub fn pty_chunks(frame: &[u8]) -> std::slice::Chunks<'_, u8> {
    frame.chunks(PTY_CHUNK_BYTES)
}

fn put_u16(dst: &mut Vec<u8>, value: u16) {
    dst.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(dst: &mut Vec<u8>, value: u32) {
    dst.extend_from_slice(&value.to_le_bytes());
}

#[cfg(target_endian = "little")]
fn put_words(dst: &mut Vec<u8>, words: &[u32]) {
    // The complete initialized u32 slice is readable as little-endian bytes.
    let bytes =
        unsafe { std::slice::from_raw_parts(words.as_ptr().cast(), std::mem::size_of_val(words)) };
    dst.extend_from_slice(bytes);
}

#[cfg(target_endian = "big")]
fn put_words(dst: &mut Vec<u8>, words: &[u32]) {
    for &word in words {
        put_u32(dst, word);
    }
}

#[cfg(test)]
#[path = "tests/frame.rs"]
mod tests;
