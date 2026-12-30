use super::super::terminal_colors::{ColorScheme, TerminalColors};
use super::*;

fn run(filter: &mut DaFilter, input: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut out = Vec::new();
    let mut replies = Vec::new();
    filter.process(input, &mut out, |r| replies.push(r.to_vec()));
    (out, replies)
}

fn theme(background: [u8; 3]) -> TerminalColors {
    TerminalColors {
        foreground: [0xfb, 0xfb, 0xfb],
        background,
        cursor: [0xaa, 0xbb, 0xcc],
        palette: std::array::from_fn(|i| [i as u8 * 10, 0, 0]),
    }
}

fn themed() -> (DaFilter, Arc<ColorState>) {
    let state = Arc::new(ColorState::new(Some(theme([0x09, 0x0b, 0x0c]))));
    (DaFilter::with_colors(state.clone()), state)
}

/// Feeds `input` in pieces of `size` bytes, collecting what the reader would.
fn run_chunked(filter: &mut DaFilter, input: &[u8], size: usize) -> (Vec<u8>, Vec<u8>) {
    let mut out = Vec::new();
    let mut replies = Vec::new();
    for piece in input.chunks(size) {
        if filter.passes_through(piece) {
            out.extend_from_slice(piece);
        } else {
            filter.process(piece, &mut out, |r| replies.extend_from_slice(r));
        }
    }
    (out, replies)
}

#[test]
fn da1_bare() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[c");
    assert!(out.is_empty());
    assert_eq!(replies, vec![DA1_REPLY.to_vec()]);
}

#[test]
fn da1_with_zero_param() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[0c");
    assert!(out.is_empty());
    assert_eq!(replies, vec![DA1_REPLY.to_vec()]);
}

#[test]
fn da2_secondary() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[>c");
    assert!(out.is_empty());
    assert_eq!(replies, vec![DA2_REPLY.to_vec()]);
}

#[test]
fn da3_consumed_silently() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[=c");
    assert!(out.is_empty());
    assert!(replies.is_empty());
}

#[test]
fn plain_text_passes_through() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"hello world\n");
    assert_eq!(out, b"hello world\n");
    assert!(replies.is_empty());
}

#[test]
fn da_after_output_in_same_chunk_passes_through() {
    let mut f = DaFilter::new();
    let input = b"pre\x1b[0cpost";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn da_after_osc_queries_passes_through() {
    let mut f = DaFilter::new();
    let input = b"\x1b]10;?\x07\x1b]11;?\x07\x1b[c";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn da_after_output_in_prior_chunk_passes_through() {
    let mut f = DaFilter::new();
    let (initial, initial_replies) = run(&mut f, b"prompt");
    assert_eq!(initial, b"prompt");
    assert!(initial_replies.is_empty());

    let input = b"\x1b[c";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn non_da_csi_passes_through() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[?2004h");
    assert_eq!(out, b"\x1b[?2004h");
    assert!(replies.is_empty());
}

#[test]
fn split_across_chunks() {
    let mut f = DaFilter::new();
    let (out1, r1) = run(&mut f, b"\x1b");
    let (out2, r2) = run(&mut f, b"[");
    let (out3, r3) = run(&mut f, b"c");
    assert!(out1.is_empty() && out2.is_empty() && out3.is_empty());
    assert!(r1.is_empty() && r2.is_empty());
    assert_eq!(r3, vec![DA1_REPLY.to_vec()]);
}

#[test]
fn escape_then_non_csi() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1bM");
    assert_eq!(out, b"\x1bM");
    assert!(replies.is_empty());
}

#[test]
fn da_after_escape_passes_through() {
    let mut f = DaFilter::new();
    let input = b"\x1b\x1b[c";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn da1_response_passes_through_no_loop() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[?1;2c");
    assert_eq!(out, b"\x1b[?1;2c");
    assert!(replies.is_empty());
}

#[test]
fn da2_response_passes_through_no_loop() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[>0;276;0c");
    assert_eq!(out, b"\x1b[>0;276;0c");
    assert!(replies.is_empty());
}

#[test]
fn da_with_question_prefix_is_response() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[?6c");
    assert_eq!(out, b"\x1b[?6c");
    assert!(replies.is_empty());
}

#[test]
fn runaway_csi_flushes_at_hold_max() {
    let mut f = DaFilter::new();
    let mut input = Vec::from(b"\x1b[".as_slice());
    input.extend(std::iter::repeat_n(b'0', HOLD_MAX));
    let (out, replies) = run(&mut f, &input);
    assert_eq!(out.len(), HOLD_MAX + 2);
    assert!(replies.is_empty());
}

#[test]
fn cpr_startup_answered_and_swallowed() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[6n");
    assert!(out.is_empty());
    assert_eq!(replies, vec![DSR_CPR_REPLY.to_vec()]);
}

#[test]
fn cpr_answered_only_once() {
    let mut f = DaFilter::new();
    let (_, r1) = run(&mut f, b"\x1b[6n");
    assert_eq!(r1, vec![DSR_CPR_REPLY.to_vec()]);
    let (out, r2) = run(&mut f, b"\x1b[6n");
    assert_eq!(out, b"\x1b[6n");
    assert!(r2.is_empty());
}

#[test]
fn cpr_passes_through_after_output() {
    let mut f = DaFilter::new();
    let (o1, _) = run(&mut f, b"PS C:\\> ");
    assert_eq!(o1, b"PS C:\\> ");
    let (out, replies) = run(&mut f, b"\x1b[6n");
    assert_eq!(out, b"\x1b[6n");
    assert!(replies.is_empty());
}

#[test]
fn cpr_passes_through_when_output_precedes_in_same_chunk() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"hi\x1b[6n");
    assert_eq!(out, b"hi\x1b[6n");
    assert!(replies.is_empty());
}

#[test]
fn cpr_answered_when_split_across_reads() {
    let mut f = DaFilter::new();
    let (o1, r1) = run(&mut f, b"\x1b[6");
    assert!(o1.is_empty() && r1.is_empty());
    let (o2, r2) = run(&mut f, b"n");
    assert!(o2.is_empty());
    assert_eq!(r2, vec![DSR_CPR_REPLY.to_vec()]);
}

#[test]
fn other_dsr_passes_through() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[5n");
    assert_eq!(out, b"\x1b[5n");
    assert!(replies.is_empty());
}

#[test]
fn da_still_answered_with_cpr_logic() {
    let mut f = DaFilter::new();
    let (out, replies) = run(&mut f, b"\x1b[c");
    assert!(out.is_empty());
    assert_eq!(replies, vec![DA1_REPLY.to_vec()]);
}

#[test]
fn background_query_is_answered_with_the_queried_terminator() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"x\x1b]11;?\x07");
    assert_eq!(out, b"x");
    assert_eq!(replies, vec![b"\x1b]11;rgb:0909/0b0b/0c0c\x07".to_vec()]);

    let (out, replies) = run(&mut f, b"\x1b]11;?\x1b\\");
    assert!(out.is_empty());
    assert_eq!(replies, vec![b"\x1b]11;rgb:0909/0b0b/0c0c\x1b\\".to_vec()]);
}

#[test]
fn foreground_and_cursor_queries_use_their_own_slots() {
    let (mut f, _) = themed();
    let (_, replies) = run(&mut f, b"\x1b]10;?\x07\x1b]12;?\x07");
    assert_eq!(
        replies,
        vec![
            b"\x1b]10;rgb:fbfb/fbfb/fbfb\x07".to_vec(),
            b"\x1b]12;rgb:aaaa/bbbb/cccc\x07".to_vec(),
        ]
    );
}

#[test]
fn chained_dynamic_queries_answer_each_slot() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]10;?;?\x07");
    assert!(out.is_empty());
    assert_eq!(
        replies,
        vec![b"\x1b]10;rgb:fbfb/fbfb/fbfb\x07\x1b]11;rgb:0909/0b0b/0c0c\x07".to_vec()]
    );
}

#[test]
fn the_colour_batch_and_its_da1_sentinel_are_answered_in_order() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c");
    assert!(out.is_empty());
    assert_eq!(
        replies,
        vec![
            b"\x1b]10;rgb:fbfb/fbfb/fbfb\x1b\\".to_vec(),
            b"\x1b]11;rgb:0909/0b0b/0c0c\x1b\\".to_vec(),
            DA1_REPLY.to_vec(),
        ]
    );
}

#[test]
fn the_sentinel_is_answered_after_output_and_across_reads() {
    let (mut f, _) = themed();
    let (o1, _) = run(&mut f, b"prompt$ ");
    assert_eq!(o1, b"prompt$ ");
    let (_, r1) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(r1.len(), 1);
    let (out, r2) = run(&mut f, b"\x1b[c");
    assert!(out.is_empty());
    assert_eq!(r2, vec![DA1_REPLY.to_vec()]);
}

#[test]
fn a_da1_that_is_not_adjacent_goes_to_the_model() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]11;?\x07x\x1b[c");
    assert_eq!(replies.len(), 1);
    assert_eq!(out, b"x\x1b[c");

    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]11;?\x07\x1b[?u\x1b[c");
    assert_eq!(replies.len(), 1);
    assert_eq!(out, b"\x1b[?u\x1b[c");
}

#[test]
fn the_sentinel_is_answered_once() {
    let (mut f, _) = themed();
    run(&mut f, b"prompt");
    let (out, replies) = run(&mut f, b"\x1b]11;?\x07\x1b[c\x1b[c");
    assert_eq!(replies.len(), 2);
    assert_eq!(out, b"\x1b[c");
}

#[test]
fn colour_queries_pass_through_until_the_theme_is_known() {
    let mut f = DaFilter::new();
    let input = b"\x1b]11;?\x07\x1b]4;1;?\x07\x1b[?996n";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn a_pushed_theme_takes_effect_for_the_next_query() {
    let (mut f, state) = themed();
    let (_, before) = run(&mut f, b"\x1b]11;?\x07");
    state.update(theme([255, 255, 255]));
    let (_, after) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(before, vec![b"\x1b]11;rgb:0909/0b0b/0c0c\x07".to_vec()]);
    assert_eq!(after, vec![b"\x1b]11;rgb:ffff/ffff/ffff\x07".to_vec()]);
}

#[test]
fn a_split_query_is_answered_once_at_every_chunk_size() {
    let input = b"a\x1b]11;?\x1b\\b\x1b]10;?\x07\x1b[c\x1b[1;31mred\x1b[0m\x1b]4;1;?\x07";
    let (mut whole, _) = themed();
    let (out, replies) = run_chunked(&mut whole, input, input.len());
    assert_eq!(out, b"ab\x1b[1;31mred\x1b[0m");
    assert_eq!(
        replies,
        b"\x1b]11;rgb:0909/0b0b/0c0c\x1b\\\x1b]10;rgb:fbfb/fbfb/fbfb\x07\x1b[?62;22;52c\x1b]4;1;rgb:0a0a/0000/0000\x07"
    );
    for size in 1..=9 {
        let (mut f, _) = themed();
        assert_eq!(
            run_chunked(&mut f, input, size),
            (out.clone(), replies.clone()),
            "chunk size {size}"
        );
    }
}

#[test]
fn ordinary_streams_are_forwarded_byte_for_byte_at_every_chunk_size() {
    let input: &[u8] =
        b"\x1b]0;title with 11;? inside\x07\x1b]8;;https://x.test\x1b\\link\x1b]8;;\x1b\\\
            \x1b]133;A\x1b\\\x1b]7;file:///tmp\x07\x1b]1337;File=inline=1:AAAA\x07\
            \x1b_Gf=100,a=T;AAAA\x1b\\\x1bP1$r0m\x1b\\\x1bPtmux;\x1b\x1b]11;?\x07\x1b\\\
            \x1b[?2026h\x1b[38;5;196mtext\x1b[0m\x1b[?2026l\x1b(B\x1b=\x1bM";
    for size in [input.len(), 1, 2, 3, 5, 7, 16] {
        let (mut f, _) = themed();
        let (out, replies) = run_chunked(&mut f, input, size);
        assert_eq!(out, input, "chunk size {size}");
        assert!(replies.is_empty(), "chunk size {size}");
    }
}

#[test]
fn queries_inside_other_strings_are_not_answered() {
    let (mut f, _) = themed();
    let input = b"\x1b]0;11;?\x07\x1b_G11;?\x1b\\\x1bPtmux;\x1b\x1b]11;?\x07\x1b\\";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn a_string_stays_open_across_reads() {
    let (mut f, _) = themed();
    let (o1, r1) = run(&mut f, b"\x1b]0;a title");
    let (o2, r2) = run(&mut f, b" continues\x07\x1b]11;?\x07");
    assert_eq!(o1, b"\x1b]0;a title");
    assert_eq!(o2, b" continues\x07");
    assert!(r1.is_empty());
    assert_eq!(r2.len(), 1);
}

#[test]
fn an_escape_inside_a_string_starts_a_new_sequence() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]0;broken\x1b]11;?\x07");
    assert_eq!(out, b"\x1b]0;broken");
    assert_eq!(replies.len(), 1);
}

#[test]
fn an_osc_ended_by_an_escape_that_is_not_st_still_answers() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]11;?\x1b[c");
    assert!(out.is_empty());
    assert_eq!(
        replies,
        vec![
            b"\x1b]11;rgb:0909/0b0b/0c0c\x1b\\".to_vec(),
            DA1_REPLY.to_vec()
        ]
    );
}

#[test]
fn an_aborted_unanswered_colour_osc_forwards_its_escape_once() {
    let input = b"\x1b]11;?\x1b[c";
    for size in 1..=input.len() {
        let mut f = DaFilter::new();
        let (out, replies) = run_chunked(&mut f, input, size);
        assert_eq!(out, input, "chunk size {size}");
        assert!(replies.is_empty(), "chunk size {size}");
    }
}

#[test]
fn malformed_colour_sequences_are_left_to_the_model() {
    for input in [
        &b"\x1b]11\x07"[..],
        b"\x1b]11;\x07",
        b"\x1b]11;?x\x07",
        b"\x1b]13;?\x07",
        b"\x1b]10;?;?;?;?\x07",
        b"\x1b]4;?\x07",
        b"\x1b]4;1\x07",
        b"\x1b]4;999;?\x07",
        b"\x1b]4;x;?\x07",
        b"\x1b]011;?\x07",
        b"\x1b]1111;?\x07",
    ] {
        let (mut f, _) = themed();
        let (out, replies) = run(&mut f, input);
        assert_eq!(out, input, "{input:?}");
        assert!(replies.is_empty(), "{input:?}");
    }
}

#[test]
fn a_runaway_colour_sequence_is_forwarded_whole() {
    let (mut f, _) = themed();
    let mut input = b"\x1b]11;".to_vec();
    input.extend(std::iter::repeat_n(b'a', HOLD_MAX * 2));
    input.push(BEL);
    let (out, replies) = run_chunked(&mut f, &input, 37);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn a_set_before_the_overflow_is_still_tracked() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]4;1;rgb:ff/00/00;".to_vec();
    input.extend(std::iter::repeat_n(b'0', HOLD_MAX));
    input.push(BEL);
    let (out, replies) = run(&mut f, &input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), diverged::PALETTE_THEMED);

    let query = b"\x1b]4;1;?\x07";
    let (out, replies) = run(&mut f, query);
    assert_eq!(out, query);
    assert!(replies.is_empty());
}

#[test]
fn a_streamed_palette_set_is_not_answered_from_the_theme() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]4;1;rgb:ff/00/00".to_vec();
    input.extend(std::iter::repeat_n(b'0', HOLD_MAX));
    input.push(BEL);
    let (out, replies) = run(&mut f, &input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), diverged::PALETTE_THEMED);

    let (out, replies) = run(&mut f, b"\x1b]4;1;?\x07");
    assert_eq!(out, b"\x1b]4;1;?\x07");
    assert!(replies.is_empty());

    let (out, replies) = run(&mut f, b"\x1b]4;16;?\x07");
    assert!(out.is_empty());
    assert_eq!(replies, vec![b"\x1b]4;16;rgb:0000/0000/0000\x07".to_vec()]);
}

#[test]
fn cancelled_streamed_sets_leave_the_theme_unchanged() {
    for cancel in [CAN, SUB] {
        let (mut f, state) = themed();
        let mut input = b"\x1b]4;1;#abcdef;".to_vec();
        input.extend(std::iter::repeat_n(b'9', HOLD_MAX));
        input.extend([cancel, BEL]);
        run_chunked(&mut f, &input, 7);
        assert_eq!(state.diverged(), 0);
    }
}

fn streamed_palette() -> Vec<u8> {
    let mut prefix = b"\x1b]4".to_vec();
    for index in 0..32 {
        prefix.extend_from_slice(format!(";{index};#abcdef").as_bytes());
    }
    prefix
}

#[test]
fn a_long_palette_update_hands_both_ranges_back_to_the_model() {
    let prefix = streamed_palette();
    for end in [b"\x07".as_slice(), b"\x1b\\", b""] {
        let input = [prefix.as_slice(), end, b"\x1b]4;1;?\x07\x1b]4;31;?\x07"].concat();
        for size in [1, 7, HOLD_MAX, input.len()] {
            let (mut filter, _) = themed();
            let (out, replies) = run_chunked(&mut filter, &input, size);
            assert_eq!(out, input);
            assert!(replies.is_empty());
        }
    }
}

#[test]
fn a_swallowed_query_finishes_the_streamed_string_in_the_model() {
    let prefix = streamed_palette();
    let expected = [prefix.as_slice(), b"\x1b\\text"].concat();
    for (query, reply) in [
        (
            b"\x1b]11;?\x07".as_slice(),
            b"\x1b]11;rgb:0909/0b0b/0c0c\x07".as_slice(),
        ),
        (COLOR_SCHEME_QUERY, b"\x1b[?997;1n"),
    ] {
        let input = [prefix.as_slice(), query, b"text"].concat();
        for size in [1, 7, HOLD_MAX, input.len()] {
            let (mut filter, state) = themed();
            let (out, replies) = run_chunked(&mut filter, &input, size);
            assert_eq!(out, expected);
            assert_eq!(replies, reply);
            assert_eq!(
                state.diverged(),
                diverged::PALETTE_THEMED | diverged::PALETTE_EXTENDED
            );
        }
    }
}

#[cfg(feature = "native-vt")]
#[test]
fn rejected_dynamic_colours_keep_local_replies() {
    for padding in [0, HOLD_MAX] {
        let mut field = b"\x1b]10;?;#ff00000".to_vec();
        field.extend(std::iter::repeat_n(b'0', padding));
        field.extend_from_slice(b";red\x07");
        for size in [1, HOLD_MAX, field.len()] {
            let (mut f, state) = themed();
            let (out, replies) = run_chunked(&mut f, &field, size);
            assert_eq!(out, field);
            assert!(replies.is_empty());
            assert_eq!(state.diverged(), 0);
            let (out, replies) = run(&mut f, b"\x1b]11;?\x07");
            assert!(out.is_empty());
            assert_eq!(replies, vec![b"\x1b]11;rgb:0909/0b0b/0c0c\x07".to_vec()]);
        }
    }
}

#[test]
fn dynamic_colours_follow_the_renderer_capture_limit() {
    for (len, expected) in [(2048, diverged::FOREGROUND), (2049, 0)] {
        let (mut f, state) = themed();
        let mut input = b"\x1b]10;;rgbi:0.5".to_vec();
        input.resize(5 + len - 4, b'0');
        input.extend_from_slice(b"/0/0\x07");
        let (out, replies) = run_chunked(&mut f, &input, 7);
        assert_eq!(out, input);
        assert!(replies.is_empty());
        assert_eq!(state.diverged(), expected);
    }
}

#[test]
fn the_capture_limit_applies_to_the_whole_palette_request() {
    let both = diverged::PALETTE_THEMED | diverged::PALETTE_EXTENDED;
    for (number, args, changed) in [
        ("4", "1;#123456;120;#789abc", both),
        ("104", "1;120", diverged::PALETTE_THEMED),
    ] {
        for size in [1, 7, 4096] {
            for len in [2048, 2049] {
                let (mut filter, state) = themed();
                let input = format!("\x1b]{number};{args:;<len$}\x07");
                let (out, replies) = run_chunked(&mut filter, input.as_bytes(), size);
                assert_eq!(out, input.as_bytes());
                assert!(replies.is_empty());
                assert_eq!(state.diverged(), if len == 2048 { changed } else { 0 });
            }
        }
    }
}

#[test]
fn an_oversized_reset_leaves_the_existing_colour_in_place() {
    let (mut filter, state) = themed();
    run(&mut filter, b"\x1b]11;#123456\x07");
    let reset = format!("\x1b]111;{}\x07", ";".repeat(2049));
    let (out, _) = run_chunked(&mut filter, reset.as_bytes(), 7);
    assert_eq!(out, reset.as_bytes());
    assert_eq!(state.diverged(), diverged::BACKGROUND);
}

#[test]
fn a_streamed_dynamic_set_marks_its_slot() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]10;?;#ff0000".to_vec();
    input.extend(std::iter::repeat_n(b' ', HOLD_MAX));
    input.push(BEL);
    let (out, replies) = run(&mut f, &input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), diverged::BACKGROUND);

    let query = b"\x1b]11;?\x07";
    let (out, replies) = run(&mut f, query);
    assert_eq!(out, query);
    assert!(replies.is_empty());
}

#[test]
fn a_streamed_reset_clears_the_divergence_at_the_terminator() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1b]11;rgb:ff/00/00\x07");
    assert_eq!(state.diverged(), diverged::BACKGROUND);

    let mut reset = b"\x1b]111;".to_vec();
    reset.extend(std::iter::repeat_n(b';', HOLD_MAX));
    reset.push(BEL);
    let (out, _) = run(&mut f, &reset);
    assert_eq!(out, reset);
    assert_eq!(state.diverged(), 0);

    let (_, replies) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(replies, vec![b"\x1b]11;rgb:0909/0b0b/0c0c\x07".to_vec()]);
}

#[test]
fn a_streamed_reset_ended_by_st_still_clears() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1b]11;rgb:ff/00/00\x07");
    let mut reset = b"\x1b]111;".to_vec();
    reset.extend(std::iter::repeat_n(b';', HOLD_MAX));
    reset.extend_from_slice(b"\x1b\\");
    run(&mut f, &reset);
    assert_eq!(state.diverged(), 0);
}

#[test]
fn an_aborted_streamed_reset_keeps_the_divergence() {
    for end in [&b"\x18\x07"[..], &b"\x1a\x07"[..]] {
        let (mut f, state) = themed();
        run(&mut f, b"\x1b]11;rgb:ff/00/00\x07");
        let mut reset = b"\x1b]111;".to_vec();
        reset.extend(std::iter::repeat_n(b';', HOLD_MAX));
        reset.extend_from_slice(end);
        let (out, replies) = run(&mut f, &reset);
        assert_eq!(out, reset);
        assert!(replies.is_empty());
        assert_eq!(state.diverged(), diverged::BACKGROUND, "{end:?}");

        let query = b"\x1b]11;?\x07";
        let (out, replies) = run(&mut f, query);
        assert_eq!(out, query, "{end:?}");
        assert!(replies.is_empty(), "{end:?}");
    }
}

#[test]
fn a_reset_with_nonempty_parameters_leaves_the_override_in_place() {
    for padding in [0, HOLD_MAX] {
        let mut input = b"\x1b]11;#abcdef\x07\x1b]111;".to_vec();
        input.extend(std::iter::repeat_n(b';', padding));
        input.extend_from_slice(b"x;\x07\x1b]11;?\x07");
        let (mut filter, state) = themed();
        let (out, replies) = run_chunked(&mut filter, &input, 7);
        assert_eq!(out, input);
        assert!(replies.is_empty());
        assert_eq!(state.diverged(), diverged::BACKGROUND);
    }
}

#[test]
fn an_incomplete_palette_pair_does_not_mark_a_set() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]4;?;255".to_vec();
    input.extend(std::iter::repeat_n(b'0', HOLD_MAX));
    input.push(BEL);
    let (out, replies) = run(&mut f, &input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), 0);

    let (out, replies) = run(&mut f, b"\x1b]4;255;?\x07");
    assert!(out.is_empty());
    assert_eq!(replies.len(), 1);
}

#[test]
fn a_streamed_palette_reset_marks_themed_entries() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]104;0;200;".to_vec();
    input.extend(std::iter::repeat_n(b'9', HOLD_MAX));
    input.push(BEL);
    let (out, _) = run(&mut f, &input);
    assert_eq!(out, input);
    assert_eq!(state.diverged(), diverged::PALETTE_THEMED);
}

#[test]
fn a_streamed_all_query_sequence_changes_nothing() {
    let (mut f, state) = themed();
    let mut input = b"\x1b]10;".to_vec();
    for _ in 0..HOLD_MAX {
        input.extend_from_slice(b"?;");
    }
    input.extend_from_slice(b"?");
    input.push(BEL);
    let (out, replies) = run_chunked(&mut f, &input, 13);
    assert_eq!(out, input);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), 0);
}

#[test]
fn streamed_colour_state_matches_at_every_chunk_size() {
    let mut input = Vec::new();
    input.extend_from_slice(b"\x1b]4;1;rgb:00/00/00;");
    input.extend(std::iter::repeat_n(b'?', HOLD_MAX));
    input.push(BEL);
    input.extend_from_slice(b"\x1b]4;1;?\x07");
    input.extend_from_slice(b"\x1b]10;?;#ff0000");
    input.extend(std::iter::repeat_n(b' ', HOLD_MAX));
    input.push(BEL);
    input.extend_from_slice(b"\x1b]11;?\x07");
    input.extend_from_slice(b"\x1b]111;");
    input.extend(std::iter::repeat_n(b';', HOLD_MAX));
    input.push(BEL);
    let query = b"\x1b]11;?\x07";
    input.extend_from_slice(query);

    let expected_reply = b"\x1b]11;rgb:0909/0b0b/0c0c\x07";
    for size in [
        input.len(),
        1,
        2,
        3,
        5,
        7,
        16,
        37,
        HOLD_MAX - 1,
        HOLD_MAX,
        HOLD_MAX + 1,
    ] {
        let (mut f, state) = themed();
        let (out, replies) = run_chunked(&mut f, &input, size);
        assert_eq!(
            out,
            &input[..input.len() - query.len()],
            "chunk size {size}"
        );
        assert_eq!(replies, expected_reply, "chunk size {size}");
        assert_eq!(
            state.diverged(),
            diverged::PALETTE_THEMED,
            "chunk size {size}"
        );
    }
}

#[test]
fn a_cancelled_colour_sequence_is_forwarded() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]11;?\x18ok");
    assert_eq!(out, b"\x1b]11;?\x18ok");
    assert!(replies.is_empty());
}

#[test]
fn a_program_that_set_the_background_is_answered_by_the_model() {
    let (mut f, state) = themed();
    let set = b"\x1b]11;rgb:ff/00/00\x07";
    let (out, replies) = run(&mut f, set);
    assert_eq!(out, set);
    assert!(replies.is_empty());
    assert_eq!(state.diverged(), diverged::BACKGROUND);

    let (out, replies) = run(&mut f, b"\x1b]11;?\x07\x1b]10;?\x07");
    assert_eq!(out, b"\x1b]11;?\x07");
    assert_eq!(replies, vec![b"\x1b]10;rgb:fbfb/fbfb/fbfb\x07".to_vec()]);

    let (out, _) = run(&mut f, b"\x1b]111\x07");
    assert_eq!(out, b"\x1b]111\x07");
    let (_, replies) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(replies.len(), 1);
}

#[test]
fn a_theme_push_overrides_what_a_program_set() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1b]10;rgb:00/00/00\x07\x1b]12;#fff\x07");
    assert_eq!(state.diverged(), diverged::FOREGROUND | diverged::CURSOR);
    state.update(theme([1, 2, 3]));
    assert_eq!(state.diverged(), 0);
}

#[test]
fn a_full_reset_hands_colour_queries_back_to_the_model() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1bc");
    let (out, replies) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(out, b"\x1b]11;?\x07");
    assert!(replies.is_empty());
    state.update(theme([0, 0, 0]));
    let (_, replies) = run(&mut f, b"\x1b]11;?\x07");
    assert_eq!(replies.len(), 1);
}

#[test]
fn palette_queries_answer_themed_and_extended_entries() {
    let (mut f, _) = themed();
    let (out, replies) = run(&mut f, b"\x1b]4;1;?;196;?\x07");
    assert!(out.is_empty());
    assert_eq!(
        replies,
        vec![b"\x1b]4;1;rgb:0a0a/0000/0000\x07\x1b]4;196;rgb:ffff/0000/0000\x07".to_vec()]
    );
}

#[test]
fn palette_sets_and_resets_are_tracked_by_range() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1b]4;200;rgb:00/00/00\x07");
    assert_eq!(state.diverged(), diverged::PALETTE_EXTENDED);
    let (out, replies) = run(&mut f, b"\x1b]4;1;?\x07\x1b]4;200;?\x07");
    assert_eq!(replies.len(), 1);
    assert_eq!(out, b"\x1b]4;200;?\x07");
    run(&mut f, b"\x1b]104\x07");
    assert_eq!(state.diverged(), diverged::PALETTE_THEMED);
    state.update(theme([0; 3]));
    assert_eq!(state.diverged(), 0);
}

#[test]
fn a_mixed_palette_request_is_not_answered_in_parts() {
    let (mut f, _) = themed();
    let input = b"\x1b]4;1;?;2;rgb:00/00/00\x07";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn colour_scheme_query_reports_the_theme_scheme() {
    let (mut f, state) = themed();
    let (out, replies) = run(&mut f, b"\x1b[?996n");
    assert!(out.is_empty());
    assert_eq!(replies, vec![b"\x1b[?997;1n".to_vec()]);
    state.update(theme([250, 250, 250]));
    let (_, replies) = run(&mut f, b"\x1b[?996n");
    assert_eq!(replies, vec![b"\x1b[?997;2n".to_vec()]);
}

#[test]
fn other_status_reports_still_reach_the_model() {
    let (mut f, _) = themed();
    let input = b"x\x1b[5n\x1b[6n\x1b[?996\x20n\x1b[996n";
    let (out, replies) = run(&mut f, input);
    assert_eq!(out, input);
    assert!(replies.is_empty());
}

#[test]
fn scheme_reports_follow_mode_2031() {
    let (mut f, state) = themed();
    let enable = b"\x1b[?2004;2031h";
    let (out, _) = run(&mut f, enable);
    assert_eq!(out, enable);
    assert_eq!(state.update(theme([255; 3])), Some(ColorScheme::Light));
    run(&mut f, b"\x1b[?2031l");
    assert_eq!(state.update(theme([0; 3])), None);
}

#[test]
fn scheme_reports_stop_when_the_program_that_asked_is_gone() {
    // A reset, a soft reset or the next prompt means the asker has gone;
    // a report sent to the shell afterwards would be typed at its prompt.
    for (label, ends) in [
        ("RIS", &b"\x1b\x63"[..]),
        ("DECSTR", &b"\x1b[!p"[..]),
        ("new prompt", &b"\x1b]133;A\x1b\\"[..]),
        ("new prompt, BEL", &b"\x1b]133;A\x07"[..]),
    ] {
        let (mut f, state) = themed();
        run(&mut f, b"\x1b[?2031h");
        let (out, _) = run(&mut f, ends);
        assert_eq!(out, ends, "{label} is forwarded");
        assert_eq!(state.update(theme([255; 3])), None, "{label}");
    }
}

#[test]
fn only_a_prompt_start_ends_scheme_reports_not_other_marks() {
    let (mut f, state) = themed();
    run(
        &mut f,
        b"\x1b[?2031h\x1b]133;B\x07\x1b]133;C;cmd\x07\x1b]133;D;0\x07\x1b]7;file:///a\x07",
    );
    assert_eq!(state.update(theme([255; 3])), Some(ColorScheme::Light));
}

#[test]
fn a_prompt_mark_split_across_chunks_still_ends_scheme_reports() {
    let input = b"x\x1b[?2031hy\x1b]133;A\x1b\\z";
    for size in 1..=input.len() {
        let (mut f, state) = themed();
        let (out, _) = run_chunked(&mut f, input, size);
        assert_eq!(out, input, "chunk size {size}");
        assert_eq!(state.update(theme([255; 3])), None, "chunk size {size}");
    }
}

#[test]
fn a_different_mode_that_contains_2031_is_not_the_scheme_mode() {
    let (mut f, state) = themed();
    run(&mut f, b"\x1b[?12031h\x1b[?20310h\x1b[2031h");
    assert_eq!(state.update(theme([255; 3])), None);
}
