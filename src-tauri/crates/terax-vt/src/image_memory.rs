//! Use libghostty's APC boundaries to meter its own image allocations, including
//! partial transmissions and decompression.
use crate::{Error, Terminal};
use std::{
    alloc::{self, Layout},
    cell::Cell,
    ffi::c_void,
    ptr,
    sync::atomic::{AtomicUsize, Ordering},
};
use terax_vt_sys as sys;

pub(crate) const SCREEN: u64 = 96 * 1024 * 1024;
const APP: usize = 512 * 1024 * 1024;
const SINGLE: usize = 32 * 1024 * 1024;
static USED: AtomicUsize = AtomicUsize::new(0);
thread_local! { static IN_APC: Cell<bool> = const { Cell::new(false) }; }

// SAFETY: immutable vtable, null context. Allocations can outlast the terminal
// (tracked positions) and be released on a different thread.
struct Shared<T>(T);
unsafe impl Sync for Shared<sys::GhosttyAllocatorVtable> {}
unsafe impl Sync for Shared<sys::GhosttyAllocator> {}
static TABLE: Shared<sys::GhosttyAllocatorVtable> = Shared(sys::GhosttyAllocatorVtable {
    alloc: Some(allocate),
    resize: None,
    remap: None,
    free: Some(free),
    reserved: [ptr::null_mut(); 4],
});
static HOST: Shared<sys::GhosttyAllocator> = Shared(sys::GhosttyAllocator {
    ctx: ptr::null_mut(),
    vtable: &TABLE.0,
});
pub(super) fn allocator() -> &'static sys::GhosttyAllocator {
    &HOST.0
}

// One trailing tag preserves Zig's requested alignment and records which
// allocations to release from the budget, even on a later clear or eviction.
fn layout(len: usize, alignment: u8) -> Option<Layout> {
    Layout::from_size_align(len.checked_add(1)?, 1usize.checked_shl(alignment.into())?).ok()
}

fn reserve(used: &AtomicUsize, len: usize) -> bool {
    len <= SINGLE
        && used
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n <= APP - len).then_some(n + len)
            })
            .is_ok()
}

unsafe extern "C" fn allocate(_: *mut c_void, len: usize, alignment: u8, _: usize) -> *mut c_void {
    let Some(layout) = layout(len, alignment) else {
        return ptr::null_mut();
    };
    let charge = IN_APC.get();
    if charge && !reserve(&USED, len) {
        return ptr::null_mut();
    }
    unsafe {
        let data = alloc::alloc(layout);
        if !data.is_null() {
            data.add(len).write(charge.into())
        } else if charge {
            USED.fetch_sub(len, Ordering::Relaxed);
        }
        data.cast()
    }
}
unsafe extern "C" fn free(_: *mut c_void, raw: *mut c_void, len: usize, alignment: u8, _: usize) {
    // SAFETY: libghostty supplies the same length and alignment as allocate.
    if let Some(layout) = layout(len, alignment) {
        unsafe {
            let data = raw.cast::<u8>();
            if data.add(len).read() != 0 {
                USED.fetch_sub(len, Ordering::Relaxed);
            }
            alloc::dealloc(data, layout);
        }
    }
}

impl Terminal {
    pub(super) fn image_limit(&mut self, bytes: u64) -> Result<(), Error> {
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_STORAGE_LIMIT,
                ptr::from_ref(&bytes).cast(),
            )
        }
    }
    pub(super) fn configure_images(&mut self) -> Result<(), Error> {
        self.image_limit(SCREEN)?;
        // Local file, temp file and shared memory media are disabled by default.
        let max: usize = 32 * 1024 * 1024;
        unsafe {
            self.set(
                sys::GHOSTTY_TERMINAL_OPT_APC_MAX_BYTES_KITTY,
                ptr::from_ref(&max).cast(),
            )
        }
    }

    pub(super) fn write_raw(&mut self, mut bytes: &[u8]) -> usize {
        let total = bytes.len();
        // Tiny echo writes cannot enter an APC without one of the six
        // introducer bytes, including a split ESC and the SOS/PM aliases.
        if !self.in_apc
            && bytes.len() <= 64
            && !bytes
                .iter()
                .any(|b| matches!(*b, b'_' | b'X' | b'^' | 0x98 | 0x9e | 0x9f))
        {
            unsafe { sys::ghostty_terminal_vt_write(self.raw, bytes.as_ptr(), bytes.len()) };
            return total;
        }
        const START: u32 = sys::GHOSTTY_TERMINAL_BOUNDARY_APC_START;
        const END: u32 = sys::GHOSTTY_TERMINAL_BOUNDARY_APC_END;
        while !bytes.is_empty() {
            let mut stop = sys::GhosttyTerminalWriteStop {
                size: size_of::<sys::GhosttyTerminalWriteStop>(),
                ..unsafe { std::mem::zeroed() }
            };
            IN_APC.set(self.in_apc);
            unsafe {
                sys::ghostty_terminal_vt_write_until(
                    self.raw,
                    bytes.as_ptr(),
                    bytes.len(),
                    START | END,
                    &mut stop,
                )
            };
            IN_APC.set(false);
            if stop.consumed == 0 {
                return total;
            }
            if self.in_apc {
                let ended = stop.reached & END != 0;
                let data = &bytes[..stop.consumed - usize::from(ended)];
                if let Some(hints) = self.hints.as_mut() {
                    hints.extend(data)
                }
                if ended
                    && matches!(
                        stop.end,
                        sys::GHOSTTY_TERMINAL_STRING_END_ST_ESC
                            | sys::GHOSTTY_TERMINAL_STRING_END_ST_C1
                    )
                {
                    self.finish_hint();
                }
            }
            if stop.reached & START != 0 {
                let origin = self.cursor_position().ok().and_then(|(col, row)| {
                    Some(crate::Cell {
                        col,
                        row: u32::from(row) + self.scrollback_rows().ok()? as u32,
                    })
                });
                self.hints
                    .get_or_insert_with(Default::default)
                    .start(origin);
            }
            bytes = &bytes[stop.consumed..];
            self.in_apc = stop.reached & START != 0 || (self.in_apc && stop.reached & END == 0);
            self.saw_apc |= self.in_apc;
            if stop.reached & END != 0 {
                break;
            }
        }
        total - bytes.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placeholder_is_not_part_of_copied_text() {
        use crate::Cell;
        let mut t = Terminal::new(80, 24, 100).unwrap();
        t.write("a\u{10eeee}\u{305}\u{305}b".as_bytes());
        assert_eq!(
            t.text(Cell { col: 0, row: 0 }, Cell { col: 2, row: 0 })
                .unwrap(),
            b"ab"
        );
        assert_eq!(t.cell_text(Cell { col: 1, row: 0 }).unwrap(), "");
        assert_eq!(t.count_matches("\u{10eeee}").unwrap(), 0);
    }

    #[test]
    #[ignore = "process-wide accounting, run alone in release"]
    fn measure_conversation() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let used = || USED.load(Ordering::Relaxed);
        let mut t = Terminal::new(180, 60, 5000).unwrap();
        t.resize_pixels(180, 60, 3240, 2160).unwrap();
        let data = STANDARD.encode(crate::image_png::tests::screenshot(1000, 400));
        let mut bridge = crate::RenderBridge::new().unwrap();
        let mut wire = Vec::new();
        let mut captures = vec![];
        let mut feeds = vec![];
        for id in 1..=20 {
            let cmd = format!("\x1b_Ga=T,i={id},f=100,c=50,r=10;{data}\x1b\\\r\n");
            let now = std::time::Instant::now();
            t.write(cmd.as_bytes());
            feeds.push(now.elapsed());
            assert!(t.take_replies().ends_with(b";OK\x1b\\"));
            bridge.capture(&mut t).unwrap().encode(&mut wire).unwrap();
        }
        let peak = used();
        assert!(peak >= 32_000_000, "{peak}");
        for step in (0..160).chain((0..160).rev()) {
            let now = std::time::Instant::now();
            t.scroll_to(step).unwrap();
            bridge.capture(&mut t).unwrap().encode(&mut wire).unwrap();
            captures.push(now.elapsed());
        }
        t.clear().unwrap();
        bridge.capture(&mut t).unwrap().encode(&mut wire).unwrap();
        let cleared = used();
        drop(t);
        feeds.sort();
        captures.sort();
        println!(
            "20 shots {peak} clear {cleared} close {} feed p95 {:?} capture median {:?} p95 {:?} max {:?}",
            used(),
            feeds[18],
            captures[160],
            captures[303],
            captures[319]
        );
        assert!(cleared < 100_000);
        assert_eq!(used(), 0);
    }

    #[test]
    fn refuses_excess_before_allocating() {
        let used = AtomicUsize::new(APP - 4);
        assert!(reserve(&used, 4));
        assert!(!reserve(&used, 1));
        assert!(!reserve(&AtomicUsize::new(0), SINGLE + 1));
    }
    #[test]
    fn split_direct_query_and_disabled_media() {
        for markers in [false, true] {
            let mut t = Terminal::new(80, 24, 500).unwrap();
            t.enable_markers(markers);
            t.resize_pixels(80, 24, 800, 480).unwrap();
            for byte in b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[14t" {
                t.write(&[*byte]);
            }
            assert_eq!(
                t.take_replies(),
                b"\x1b_Gi=31;OK\x1b\\\x1b[6;20;10t\x1b[4;480;800t"
            );
            assert!(t.saw_apc && !t.in_apc);
            for medium in ["f", "t", "s"] {
                t.write(format!("\x1b_Gi=32,s=1,v=1,a=q,t={medium},f=24;YWJj\x1b\\").as_bytes());
                let reply = t.take_replies();
                assert!(
                    !reply.is_empty() && !reply.windows(2).any(|s| s == b"OK"),
                    "{reply:?}"
                );
            }
        }
    }
}
