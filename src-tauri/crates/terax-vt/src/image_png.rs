use std::{ffi::c_void, io::Cursor, ptr, sync::OnceLock};
use terax_vt_sys as sys;

const MAX_PIXELS: usize = 6_000_000;
const MAX_EDGE: u32 = 6144;
const MAX_INPUT: usize = 25 * 1024 * 1024;

pub(super) fn install() -> Result<(), crate::Error> {
    static INSTALLED: OnceLock<sys::GhosttyResult> = OnceLock::new();
    // Global, installed before any terminal can process a transmission.
    crate::check(*INSTALLED.get_or_init(|| unsafe {
        sys::ghostty_sys_set(sys::GHOSTTY_SYS_OPT_DECODE_PNG, decode_png as *const c_void)
    }))
}

unsafe extern "C" fn decode_png(
    _: *mut c_void,
    allocator: *const sys::GhosttyAllocator,
    data: *const u8,
    len: usize,
    out: *mut sys::GhosttySysImage,
) -> bool {
    if data.is_null() || out.is_null() || !(33..=MAX_INPUT).contains(&len) {
        return false;
    }
    // Ghostty owns the input for this call and takes ownership only on success.
    std::panic::catch_unwind(|| unsafe {
        decode(allocator, std::slice::from_raw_parts(data, len), MAX_PIXELS).is_some_and(|image| {
            out.write(image);
            true
        })
    })
    .unwrap_or(false)
}

struct Buffer(*const sys::GhosttyAllocator, *mut u8, usize);
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe { sys::ghostty_free(self.0, self.1, self.2) }
    }
}

fn decode(
    allocator: *const sys::GhosttyAllocator,
    data: &[u8],
    limit: usize,
) -> Option<sys::GhosttySysImage> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: 2 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let header = decoder.read_header_info().ok()?;
    let (width, height) = (header.width, header.height);
    if width == 0 || height == 0 || width > MAX_EDGE || height > MAX_EDGE {
        return None;
    }
    let pixels = width as usize * height as usize;
    if pixels > limit {
        return None;
    }
    let len = pixels * 4;
    // The host allocator reserves the output against the app budget before decoding.
    let bytes = unsafe { sys::ghostty_alloc(allocator, len) };
    if bytes.is_null() {
        return None;
    }
    let guard = Buffer(allocator, bytes, len);
    // SAFETY: this new allocation is uniquely held until success or guard drop.
    let dst = unsafe {
        ptr::write_bytes(bytes, 0, len);
        std::slice::from_raw_parts_mut(bytes, len)
    };
    let mut reader = decoder.read_info().ok()?;
    let info = reader.next_frame(dst).ok()?;
    if (info.width, info.height) != (width, height) || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    match info.color_type {
        png::ColorType::Rgba => {}
        png::ColorType::GrayscaleAlpha => {
            for i in (0..pixels).rev() {
                let (gray, a) = (dst[2 * i], dst[2 * i + 1]);
                dst[4 * i..4 * i + 4].copy_from_slice(&[gray, gray, gray, a]);
            }
        }
        _ => return None,
    }
    std::mem::forget(guard);
    Some(sys::GhosttySysImage {
        width,
        height,
        data: bytes,
        data_len: len,
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    pub(crate) fn screenshot(w: u32, h: u32) -> Vec<u8> {
        let mut data = Vec::new();
        let mut encoder = png::Encoder::new(&mut data, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut raw = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let rgb = if x < w / 5 {
                    [35, 41, 49]
                } else if y % 28 < 13 && x % 9 < 6 && (x / 9 + y / 28) % 13 < 9 {
                    [190 + (x / 20 % 60) as u8, 209, 225]
                } else {
                    [23 + (x / 200) as u8, 27, 34]
                };
                raw.extend_from_slice(&rgb);
            }
        }
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&raw)
            .unwrap();
        data
    }

    #[test]
    fn chunked_png_and_errors() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut t = crate::Terminal::new(80, 24, 100).unwrap();
        for (index, data) in [
            screenshot(1000, 1000),
            screenshot(3001, 2000),
            vec![1, 2, 3],
        ]
        .iter()
        .enumerate()
        {
            let encoded = STANDARD.encode(data);
            let mut chunks = encoded.as_bytes().chunks(4096).peekable();
            while let Some(chunk) = chunks.next() {
                t.write(if chunks.peek().is_some() {
                    b"\x1b_Gi=1,f=100,a=T,m=1;"
                } else {
                    b"\x1b_Gi=1,f=100,a=T,m=0;"
                });
                t.write(chunk);
                let now = std::time::Instant::now();
                t.write(b"\x1b\\");
                if chunks.peek().is_none() {
                    eprintln!("last chunk {:?}", now.elapsed());
                }
            }
            let reply = t.take_replies();
            assert!(!reply.is_empty());
            assert_eq!(
                reply.ends_with(b";OK\x1b\\"),
                index == 0,
                "{}",
                String::from_utf8_lossy(&reply)
            );
        }
    }

    #[test]
    #[ignore = "release PNG decode timing"]
    fn measure_terminal_png() {
        for (w, h) in [
            (500, 400),
            (1000, 1000),
            (2000, 1000),
            (2000, 2000),
            (3000, 2000),
            (4000, 2000),
        ] {
            let data = screenshot(w, h);
            let mut times = vec![];
            for _ in 0..21 {
                let start = std::time::Instant::now();
                let img = decode(ptr::null(), &data, 8_000_000).unwrap();
                times.push(start.elapsed());
                drop(Buffer(ptr::null(), img.data, img.data_len));
            }
            times.sort();
            println!(
                "{w}x{h}: {} bytes median {:?}, p95 {:?}, max {:?}",
                data.len(),
                times[10],
                times[19],
                times[20]
            );
        }
    }

    #[test]
    fn rejects_bad_and_oversize_png_before_output() {
        let data = screenshot(50, 40);
        for bad in [&data[..8], &data[..33], &[0; 48]] {
            assert!(decode(ptr::null(), bad, MAX_PIXELS).is_none());
        }
        assert!(decode(ptr::null(), &data, 1999).is_none());
        let img = decode(ptr::null(), &data, 2000).unwrap();
        assert_eq!((img.width, img.height, img.data_len), (50, 40, 8000));
        drop(Buffer(ptr::null(), img.data, img.data_len));
    }
}
