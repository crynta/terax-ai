// The C semantic-prompt callback omits Terax's Bash capability option,
// and ED does not trigger the RIS callback. Observe these shell sequences
// for blocks or picture hints and let Ghostty determine whether an introducer is
// in ground state (including across split writes and inside OSC/DCS strings).
use crate::{Terminal, TerminalEvent};
use std::ptr;
use terax_vt_sys as sys;

const CLEAR_SCREEN: &[u8] = b"\x1b[2J";
const CLEAR_HISTORY: &[u8] = b"\x1b[3J";
const DIRECT_BEL: &[u8] = b"\x1b]133;B;terax_blocks=0\x07";
const DIRECT_ST: &[u8] = b"\x1b]133;B;terax_blocks=0\x1b\\";
const SEQUENCES: [&[u8]; 8] = [
    CLEAR_SCREEN,
    CLEAR_HISTORY,
    DIRECT_BEL,
    DIRECT_ST,
    b"\x1b[22J",
    b"\x1b[?2J",
    b"\x1b[?3J",
    b"\x1b[?22J",
];

impl Terminal {
    pub(super) fn write_block_bytes(&mut self, mut bytes: &[u8]) -> usize {
        let total = bytes.len();
        let markers = self.effects.get_mut().markers_enabled();
        let sequences = if self.footprints().is_empty() {
            &SEQUENCES[..4]
        } else {
            &SEQUENCES[..]
        };
        while !bytes.is_empty() {
            if self.shell_prefix.is_empty() {
                let mut candidates = memchr::memchr_iter(27, bytes);
                let at = candidates.find(|&at| {
                    let tail = &bytes[at..];
                    sequences
                        .iter()
                        .any(|seq| seq.starts_with(tail) || tail.starts_with(seq))
                });
                let Some(at) = at else {
                    return total - bytes.len() + self.write_raw(bytes);
                };
                let n = self.write_raw(&bytes[..at]);
                if n < at {
                    return total - bytes.len() + n;
                }
                bytes = &bytes[at..];
                let mut ground = false;
                unsafe {
                    sys::ghostty_terminal_get(
                        self.raw,
                        sys::GHOSTTY_TERMINAL_DATA_VT_GROUND,
                        ptr::from_mut(&mut ground).cast(),
                    );
                }
                if ground {
                    self.shell_prefix.push(27);
                }
                let was_apc = self.in_apc;
                self.write_raw(&bytes[..1]);
                bytes = &bytes[1..];
                if was_apc && !self.in_apc {
                    return total - bytes.len();
                }
            } else {
                let matches = sequences.iter().find_map(|seq| {
                    let tail = seq.strip_prefix(self.shell_prefix.as_slice())?;
                    (tail.starts_with(bytes) || bytes.starts_with(tail))
                        .then_some((*seq, tail.len().min(bytes.len())))
                });
                let Some((seq, count)) = matches else {
                    // Feed the common prefix before checking the first differing
                    // byte; it may itself introduce the next candidate.
                    let common = sequences
                        .iter()
                        .filter_map(|s| s.strip_prefix(self.shell_prefix.as_slice()))
                        .map(|tail| tail.iter().zip(bytes).take_while(|(a, b)| a == b).count())
                        .max()
                        .unwrap_or(0);
                    self.shell_prefix.clear();
                    self.write_raw(&bytes[..common]);
                    bytes = &bytes[common..];
                    continue;
                };
                let complete = self.shell_prefix.len() + count == seq.len();
                self.effects.get_mut().direct_input = markers
                    && ((complete && seq == DIRECT_BEL)
                        || (seq == DIRECT_ST
                            && self.shell_prefix.len() + count >= DIRECT_ST.len() - 1));
                if markers
                    && complete
                    && (seq == CLEAR_SCREEN || seq == CLEAR_HISTORY)
                    && self.alternate_screen() == Ok(false)
                {
                    let effects = self.effects.get_mut();
                    effects.clear_markers();
                    effects.enqueue(0, || TerminalEvent::ScreenCleared);
                }
                // ED3 removes history pins. ED2 and ED22 can scroll first, so
                // only discard hints still intersecting the active screen afterwards.
                if complete && seq.ends_with(b"3J") {
                    self.erase_picture_hints(true);
                }
                self.write_raw(&bytes[..count]);
                if complete && seq.ends_with(b"2J") {
                    self.erase_picture_hints(false);
                }
                self.effects.get_mut().direct_input = false;
                if complete {
                    self.shell_prefix.clear();
                } else {
                    self.shell_prefix.extend_from_slice(&bytes[..count]);
                }
                bytes = &bytes[count..];
            }
        }
        total
    }
}
