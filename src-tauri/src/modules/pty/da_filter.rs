use std::sync::Arc;

use memchr::{memchr, memchr2};

use super::terminal_colors::{diverged, push_color_reply, ColorState, Terminator};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;
const LBRACKET: u8 = 0x5b;
const FINAL_C: u8 = 0x63;
const FINAL_N: u8 = 0x6e;
const PREFIX_GT: u8 = 0x3e;
const PREFIX_EQ: u8 = 0x3d;

// Same answers as the webview model, so a program sees one terminal whichever
// side replies.
const DA1_REPLY: &[u8] = b"\x1b[?62;22;52c";
const DA2_REPLY: &[u8] = b"\x1b[>1;10;0c";
// pwsh/PSReadLine blocks on a startup cursor-position query (ESC[6n) before any
// renderer slot is bound to answer it; on a fresh console the cursor is at home.
const DSR_CPR_REPLY: &[u8] = b"\x1b[1;1R";
const COLOR_SCHEME_QUERY: &[u8] = b"\x1b[?996n";
/// Soft terminal reset, which clears every private mode the program set.
const DECSTR: &[u8] = b"\x1b[!p";
const SCHEME_REPORTS_MODE: &[u8] = b"2031";

const HOLD_MAX: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StringKind {
    Osc,
    /// Doubled escapes are literal inside it (tmux passthrough).
    Dcs,
    /// APC, PM and SOS.
    Other,
}

#[derive(Clone, Copy)]
enum State {
    Idle,
    AfterEsc,
    InsideCsi,
    /// `ESC ]` and the digits of the OSC number so far.
    OscHead,
    /// After `ESC ] 133 ;`: the next byte names the semantic prompt mark.
    Osc133Mark,
    /// A colour OSC held until its terminator.
    OscQuery,
    /// The held OSC ended at an ESC; `\` completes its terminator.
    OscQueryEsc {
        swallowed: bool,
    },
    InString(StringKind),
    StringEsc(StringKind),
}

/// Answers the queries that must not wait for the webview.
///
/// Terminal queries have two owners. This filter replies, and removes the
/// query from the stream, for device attributes sent before any output (the
/// pwsh startup probe), colour queries (`OSC 4/10/11/12`) and the colour
/// scheme query (`CSI ? 996 n`), all from the theme the frontend pushed. A
/// program that asks for colours gives up after a short timeout, and a reply
/// that arrives later is echoed as text. Everything else reaches the webview
/// model unchanged and is answered there, so no query is ever answered twice.
///
/// A `CSI c` right after an answered colour query is the usual end-of-replies
/// sentinel; it is answered here too so it cannot overtake the colour reply
/// or arrive after the program stopped listening.
pub struct DaFilter {
    state: State,
    hold: Vec<u8>,
    reply: Vec<u8>,
    colors: Arc<ColorState>,
    cpr_replied: bool,
    saw_output: bool,
    /// The previous thing in the stream was a query answered here.
    sentinel: bool,
    /// Divergence of a colour OSC that outgrew `hold` and streams to `out`.
    osc_tail: Option<OscTail>,
}

impl DaFilter {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_colors(Arc::new(ColorState::default()))
    }

    pub fn with_colors(colors: Arc<ColorState>) -> Self {
        DaFilter {
            state: State::Idle,
            hold: Vec::with_capacity(16),
            reply: Vec::with_capacity(64),
            colors,
            cpr_replied: false,
            saw_output: false,
            sentinel: false,
            osc_tail: None,
        }
    }

    /// True when `input` would be copied through unchanged: no escape
    /// sequence is in progress and none starts here. Lets the reader forward
    /// its read buffer as-is, skipping the copy `process` would make.
    pub fn passes_through(&mut self, input: &[u8]) -> bool {
        if matches!(self.state, State::Idle) && memchr(ESC, input).is_none() {
            if !input.is_empty() {
                self.saw_output = true;
                self.sentinel = false;
            }
            return true;
        }
        false
    }

    pub fn process<F: FnMut(&[u8])>(&mut self, input: &[u8], out: &mut Vec<u8>, mut respond: F) {
        let mut i = 0;
        while i < input.len() {
            match self.state {
                State::Idle => {
                    // Plain text is copied in one run up to the next ESC.
                    let Some(run) = memchr(ESC, &input[i..]) else {
                        out.extend_from_slice(&input[i..]);
                        self.sentinel = false;
                        break;
                    };
                    if run > 0 {
                        out.extend_from_slice(&input[i..i + run]);
                        self.sentinel = false;
                    }
                    self.state = State::AfterEsc;
                    self.hold.clear();
                    self.hold.push(ESC);
                    i += run + 1;
                }
                State::AfterEsc => {
                    let b = input[i];
                    i += 1;
                    match b {
                        LBRACKET => {
                            self.state = State::InsideCsi;
                            self.hold.push(b);
                        }
                        b']' => {
                            self.state = State::OscHead;
                            self.hold.push(b);
                        }
                        ESC => {
                            out.extend_from_slice(&self.hold);
                            self.hold.clear();
                            self.hold.push(b);
                            self.sentinel = false;
                        }
                        b'P' | b'_' | b'^' | b'X' => {
                            out.extend_from_slice(&self.hold);
                            out.push(b);
                            self.hold.clear();
                            self.sentinel = false;
                            self.state = State::InString(if b == b'P' {
                                StringKind::Dcs
                            } else {
                                StringKind::Other
                            });
                        }
                        _ => {
                            if b == b'c' {
                                // RIS: the model's colours are no longer the theme's.
                                self.colors.mark_diverged(diverged::THEME_PUSH_CLEARS);
                                self.colors.clear_diverged(diverged::PALETTE_EXTENDED);
                                self.colors.set_scheme_reports(false);
                            }
                            out.extend_from_slice(&self.hold);
                            out.push(b);
                            self.hold.clear();
                            self.sentinel = false;
                            self.state = State::Idle;
                        }
                    }
                }
                State::InsideCsi => {
                    let b = input[i];
                    i += 1;
                    self.hold.push(b);
                    if (0x40..=0x7e).contains(&b) {
                        self.finish_csi(b, out, &mut respond);
                        self.hold.clear();
                        self.state = State::Idle;
                    } else if self.hold.len() >= HOLD_MAX {
                        out.extend_from_slice(&self.hold);
                        self.hold.clear();
                        self.sentinel = false;
                        self.state = State::Idle;
                    }
                }
                State::OscHead => {
                    let b = input[i];
                    if b.is_ascii_digit() && self.hold.len() < 5 {
                        self.hold.push(b);
                        i += 1;
                    } else if is_colour_osc(&self.hold[2..]) && matches!(b, b';' | BEL | ESC) {
                        self.state = State::OscQuery;
                    } else if &self.hold[2..] == b"133" && b == b';' {
                        out.extend_from_slice(&self.hold);
                        out.push(b);
                        self.hold.clear();
                        self.sentinel = false;
                        i += 1;
                        self.state = State::Osc133Mark;
                    } else {
                        // Not a colour sequence: release it and skip the string.
                        out.extend_from_slice(&self.hold);
                        self.hold.clear();
                        self.sentinel = false;
                        self.state = State::InString(StringKind::Osc);
                    }
                }
                State::Osc133Mark => {
                    // A new prompt: whatever asked for scheme reports is gone
                    // or has stopped caring, and the shell must not be sent
                    // reports it never asked for.
                    if input[i] == b'A' {
                        self.colors.set_scheme_reports(false);
                    }
                    self.state = State::InString(StringKind::Osc);
                }
                State::OscQuery => {
                    let b = input[i];
                    i += 1;
                    match b {
                        BEL => {
                            if !self.finish_osc(Terminator::Bel, out, &mut respond) {
                                out.push(BEL);
                            }
                            self.state = State::Idle;
                        }
                        ESC => {
                            let swallowed = self.finish_osc(Terminator::St, out, &mut respond);
                            self.state = State::OscQueryEsc { swallowed };
                        }
                        CAN | SUB => {
                            out.extend_from_slice(&self.hold);
                            out.push(b);
                            self.hold.clear();
                            self.sentinel = false;
                            self.state = State::Idle;
                        }
                        _ => {
                            self.hold.push(b);
                            if self.hold.len() >= HOLD_MAX {
                                // Too long to answer, so the model gets it.
                                // Keep following its fields: a set or reset
                                // still has to reach the colour state later
                                // queries are answered from.
                                self.osc_tail = OscTail::start(&self.hold[2..], &self.colors);
                                out.extend_from_slice(&self.hold);
                                self.hold.clear();
                                self.sentinel = false;
                                self.state = State::InString(StringKind::Osc);
                            }
                        }
                    }
                }
                State::OscQueryEsc { swallowed } => {
                    if input[i] == b'\\' {
                        i += 1;
                        if !swallowed {
                            out.extend_from_slice(&[ESC, b'\\']);
                        }
                        self.state = State::Idle;
                    } else {
                        // The escape starts a new sequence, as in the model's parser.
                        if !swallowed {
                            out.push(ESC);
                        }
                        self.hold.clear();
                        self.hold.push(ESC);
                        self.state = State::AfterEsc;
                    }
                }
                State::InString(kind) => {
                    let rest = &input[i..];
                    let end = if kind == StringKind::Osc {
                        memchr2(ESC, BEL, rest)
                    } else {
                        memchr(ESC, rest)
                    };
                    match end {
                        None => {
                            self.feed_osc_tail(rest);
                            out.extend_from_slice(rest);
                            break;
                        }
                        Some(at) => {
                            self.feed_osc_tail(&rest[..at]);
                            out.extend_from_slice(&rest[..at]);
                            i += at + 1;
                            if rest[at] == BEL {
                                self.end_osc_tail();
                                out.push(BEL);
                                self.state = State::Idle;
                            } else {
                                self.state = State::StringEsc(kind);
                            }
                        }
                    }
                }
                State::StringEsc(kind) => {
                    let b = input[i];
                    if b == b'\\' {
                        i += 1;
                        out.extend_from_slice(&[ESC, b'\\']);
                        self.end_osc_tail();
                        self.state = State::Idle;
                    } else if b == ESC && kind == StringKind::Dcs {
                        i += 1;
                        out.extend_from_slice(&[ESC, ESC]);
                        self.state = State::InString(kind);
                    } else {
                        // The escape aborts the string, so a reset streamed
                        // so far must not be applied.
                        self.osc_tail = None;
                        self.hold.clear();
                        self.hold.push(ESC);
                        self.state = State::AfterEsc;
                    }
                }
            }
        }
        if !out.is_empty() {
            self.saw_output = true;
        }
    }

    /// `hold` is a complete CSI sequence ending in `last`.
    fn finish_csi<F: FnMut(&[u8])>(&mut self, last: u8, out: &mut Vec<u8>, respond: &mut F) {
        let sentinel = std::mem::take(&mut self.sentinel);
        match last {
            FINAL_C => {
                let middle = &self.hold[2..self.hold.len() - 1];
                let is_response = memchr2(b'?', b';', middle).is_some();
                let is_startup_query = (!self.saw_output && out.is_empty()) || sentinel;
                let prefix = middle.first().copied().unwrap_or(0);
                if is_response || !is_startup_query {
                    out.extend_from_slice(&self.hold);
                } else {
                    match prefix {
                        PREFIX_GT => respond(DA2_REPLY),
                        PREFIX_EQ => {}
                        0 | b'0'..=b'9' => respond(DA1_REPLY),
                        _ => out.extend_from_slice(&self.hold),
                    }
                }
            }
            FINAL_N => {
                if self.hold.len() == 4
                    && self.hold[2] == b'6'
                    && !self.cpr_replied
                    && !self.saw_output
                    && out.is_empty()
                {
                    respond(DSR_CPR_REPLY);
                    self.cpr_replied = true;
                } else if self.hold == COLOR_SCHEME_QUERY {
                    if let Some(colors) = self.colors.snapshot() {
                        respond(colors.scheme().report());
                        self.sentinel = true;
                    } else {
                        out.extend_from_slice(&self.hold);
                    }
                } else {
                    out.extend_from_slice(&self.hold);
                }
            }
            b'h' | b'l' => {
                if self.hold[2] == b'?'
                    && self.hold[3..self.hold.len() - 1]
                        .split(|&b| b == b';')
                        .any(|mode| mode == SCHEME_REPORTS_MODE)
                {
                    self.colors.set_scheme_reports(last == b'h');
                }
                out.extend_from_slice(&self.hold);
            }
            b'p' => {
                if self.hold == DECSTR {
                    self.colors.set_scheme_reports(false);
                }
                out.extend_from_slice(&self.hold);
            }
            _ => out.extend_from_slice(&self.hold),
        }
    }

    /// `hold` is `ESC ]` and a colour OSC without its terminator. Returns true
    /// when it was answered and dropped; otherwise the sequence went to `out`
    /// (terminator excepted).
    fn finish_osc<F: FnMut(&[u8])>(
        &mut self,
        terminator: Terminator,
        out: &mut Vec<u8>,
        respond: &mut F,
    ) -> bool {
        let swallowed = answer_osc(
            &self.colors,
            &mut self.reply,
            &self.hold[2..],
            terminator,
            respond,
        );
        if !swallowed {
            out.extend_from_slice(&self.hold);
        }
        self.hold.clear();
        self.sentinel = swallowed;
        swallowed
    }

    /// Streams the bytes of a colour OSC that is no longer held.
    fn feed_osc_tail(&mut self, bytes: &[u8]) {
        if self.osc_tail.is_none() {
            return;
        }
        for &b in bytes {
            if matches!(b, CAN | SUB) {
                // The model cancels the string here, so nothing after it
                // changes the colours this filter answers from.
                self.osc_tail = None;
                return;
            }
            if let Some(tail) = self.osc_tail.as_mut() {
                tail.feed(b, &self.colors);
            }
        }
    }

    /// Ends a streamed colour OSC, applying the resets it held.
    fn end_osc_tail(&mut self) {
        if let Some(mut tail) = self.osc_tail.take() {
            tail.finish(&self.colors);
        }
    }
}

/// The fields of a colour OSC that outgrew `hold`, read as they stream past.
///
/// Once `HOLD_MAX` forces the sequence out of `OscQuery`, `answer_osc` never
/// runs for it, so the colour state a set or reset changes has to be tracked
/// here instead. Fields are delimited by `;` and may be split across reads.
#[derive(Clone, Copy)]
struct OscTail {
    kind: OscTailKind,
    /// First dynamic slot, for `OSC 10/11/12` and their resets.
    first: u8,
    /// Fields after the OSC number that have started.
    field: u32,
    /// Bytes in the current field.
    len: u32,
    /// The current field is exactly `?`.
    query: bool,
    /// Palette index of the pair being read, once its index field ended.
    pair: Option<u8>,
    /// Digits of the field being read as an index.
    digits: u16,
    digits_ok: bool,
    /// Resets that count only when the OSC really terminates.
    clear: u8,
}

#[derive(Clone, Copy)]
enum OscTailKind {
    /// `OSC 10/11/12`: every field is a slot, starting at `first`.
    Dynamic,
    /// `OSC 4`: index and spec fields alternate.
    Palette,
    /// `OSC 104`: every field is a palette index.
    PaletteReset,
    /// `OSC 110/111/112`: one dynamic slot is reset.
    DynamicReset,
}

impl OscTail {
    /// Starts on the body (`<number>;<args>`) of a colour OSC too long to hold.
    fn start(body: &[u8], colors: &ColorState) -> Option<Self> {
        let at = memchr(b';', body)?;
        let number = &body[..at];
        let (kind, first) = match number {
            b"10" | b"11" | b"12" => (OscTailKind::Dynamic, number[1] - b'0' + 10),
            b"4" => (OscTailKind::Palette, 0),
            b"104" => (OscTailKind::PaletteReset, 0),
            b"110" | b"111" | b"112" => (OscTailKind::DynamicReset, number[2] - b'0' + 10),
            _ => return None,
        };
        let mut tail = OscTail {
            kind,
            first,
            field: 0,
            len: 0,
            query: false,
            pair: None,
            digits: 0,
            digits_ok: true,
            clear: match kind {
                OscTailKind::DynamicReset => diverged::dynamic(first),
                _ => 0,
            },
        };
        for &b in &body[at + 1..] {
            tail.feed(b, colors);
        }
        Some(tail)
    }

    fn feed(&mut self, b: u8, colors: &ColorState) {
        if b == b';' {
            self.end_field(colors);
            self.field += 1;
            self.len = 0;
            self.query = false;
            self.digits = 0;
            self.digits_ok = true;
            return;
        }
        if self.index_field() {
            if self.len < 3 && b.is_ascii_digit() {
                self.digits = self.digits * 10 + u16::from(b - b'0');
            } else {
                self.digits_ok = false;
            }
        }
        self.query = self.len == 0 && b == b'?';
        self.len += 1;
    }

    /// Whether the current field holds a palette index.
    fn index_field(&self) -> bool {
        match self.kind {
            OscTailKind::Palette => self.field % 2 == 0,
            OscTailKind::PaletteReset => true,
            _ => false,
        }
    }

    /// Ends the current field, applying what it changes.
    fn end_field(&mut self, colors: &ColorState) {
        match self.kind {
            OscTailKind::Dynamic => {
                if !self.query {
                    let offset = u8::try_from(self.field).unwrap_or(u8::MAX);
                    let slot = self.first.saturating_add(offset);
                    colors.mark_diverged(diverged::dynamic(slot));
                }
            }
            OscTailKind::Palette => {
                if self.field % 2 == 0 {
                    self.pair = self.index();
                } else {
                    if !self.query {
                        if let Some(index) = self.pair {
                            colors.mark_diverged(diverged::palette(index));
                        }
                    }
                    self.pair = None;
                }
            }
            OscTailKind::PaletteReset => {
                if let Some(index) = self.index() {
                    if index < 16 {
                        colors.mark_diverged(diverged::PALETTE_THEMED);
                    }
                }
            }
            OscTailKind::DynamicReset => {}
        }
    }

    /// The palette index in the current field, when it is a valid one.
    fn index(&self) -> Option<u8> {
        if self.digits_ok && self.len > 0 && self.len <= 3 {
            u8::try_from(self.digits).ok()
        } else {
            None
        }
    }

    /// The OSC terminated: apply the resets it held.
    fn finish(&mut self, colors: &ColorState) {
        self.end_field(colors);
        colors.clear_diverged(self.clear);
    }
}

fn is_colour_osc(number: &[u8]) -> bool {
    matches!(
        number,
        b"4" | b"10" | b"11" | b"12" | b"104" | b"110" | b"111" | b"112"
    )
}

fn parse_index(text: &[u8]) -> Option<u8> {
    if text.is_empty() || text.len() > 3 || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    text.iter()
        .try_fold(0u16, |n, d| Some(n * 10 + u16::from(d - b'0')))
        .and_then(|n| u8::try_from(n).ok())
}

/// Answers `body` (an OSC without its terminator) when every part of it is a
/// query the theme can answer. Sets and resets are noted, never answered, so a
/// later query for a colour a program changed is left to the model that holds
/// the real value.
fn answer_osc<F: FnMut(&[u8])>(
    colors: &ColorState,
    reply: &mut Vec<u8>,
    body: &[u8],
    terminator: Terminator,
    respond: &mut F,
) -> bool {
    let (number, args) = match memchr(b';', body) {
        Some(at) => (&body[..at], Some(&body[at + 1..])),
        None => (body, None),
    };
    let answered = match number {
        b"10" | b"11" | b"12" => {
            answer_dynamic(colors, reply, number[1] - b'0' + 10, args, terminator)
        }
        b"4" => answer_palette(colors, reply, args, terminator),
        b"104" => {
            match args {
                None => {
                    colors.clear_diverged(diverged::PALETTE_EXTENDED);
                    colors.mark_diverged(diverged::PALETTE_THEMED);
                }
                Some(args) => {
                    for index in args.split(|&b| b == b';').filter_map(parse_index) {
                        if index < 16 {
                            colors.mark_diverged(diverged::PALETTE_THEMED);
                        }
                    }
                }
            }
            false
        }
        b"110" | b"111" | b"112" => {
            colors.clear_diverged(diverged::dynamic(number[2] - b'0' + 10));
            false
        }
        _ => false,
    };
    if answered {
        respond(reply);
    }
    reply.clear();
    answered
}

/// Fills `reply` for `OSC <first> ; ? ; ? ...`; false when any part is a set
/// or cannot be answered from the theme.
fn answer_dynamic(
    colors: &ColorState,
    reply: &mut Vec<u8>,
    first: u8,
    args: Option<&[u8]>,
    terminator: Terminator,
) -> bool {
    let Some(args) = args else { return false };
    let theme = colors.snapshot();
    let mask = colors.diverged();
    let mut answerable = true;
    for (offset, item) in args.split(|&b| b == b';').enumerate() {
        let slot = first.saturating_add(u8::try_from(offset).unwrap_or(u8::MAX));
        if item != b"?" {
            colors.mark_diverged(diverged::dynamic(slot));
            answerable = false;
        } else if let Some(rgb) = theme
            .and_then(|theme| theme.dynamic(slot))
            .filter(|_| mask & diverged::dynamic(slot) == 0)
        {
            push_color_reply(reply, slot, rgb, terminator);
        } else {
            answerable = false;
        }
    }
    answerable
}

/// Fills `reply` for `OSC 4 ; <index> ; ? ; ...`.
fn answer_palette(
    colors: &ColorState,
    reply: &mut Vec<u8>,
    args: Option<&[u8]>,
    terminator: Terminator,
) -> bool {
    let Some(args) = args else { return false };
    let theme = colors.snapshot();
    let mask = colors.diverged();
    let mut answerable = theme.is_some();
    let mut pairs = 0;
    let mut items = args.split(|&b| b == b';');
    while let Some(index_text) = items.next() {
        let (Some(spec), Some(index)) = (items.next(), parse_index(index_text)) else {
            answerable = false;
            continue;
        };
        pairs += 1;
        match theme {
            Some(theme) if spec == b"?" && mask & diverged::palette(index) == 0 => {
                push_color_reply(
                    reply,
                    format_args!("4;{index}"),
                    theme.indexed(index),
                    terminator,
                );
            }
            _ => {
                if spec != b"?" {
                    colors.mark_diverged(diverged::palette(index));
                }
                answerable = false;
            }
        }
    }
    answerable && pairs > 0
}

#[cfg(test)]
#[path = "tests/da_filter.rs"]
mod tests;
