use super::*;

fn run_all(d: &mut AgentDetector, input: &[u8]) -> Vec<Signal> {
    let mut out = Vec::new();
    d.process(input, |signal| out.push(signal));
    out
}

fn run(d: &mut AgentDetector, input: &[u8]) -> Vec<Transition> {
    run_all(d, input)
        .into_iter()
        .filter_map(|signal| match signal {
            Signal::Transition(transition) => Some(transition),
            Signal::Notification(_) | Signal::Title(_) => None,
        })
        .collect()
}

fn notifications(d: &mut AgentDetector, input: &[u8]) -> Vec<TerminalNotification> {
    run_all(d, input)
        .into_iter()
        .filter_map(|signal| match signal {
            Signal::Notification(notification) => Some(notification),
            Signal::Transition(_) | Signal::Title(_) => None,
        })
        .collect()
}

fn osc(body: &str) -> Vec<u8> {
    let mut v = vec![ESC, OSC_INTRO];
    v.extend_from_slice(body.as_bytes());
    v.extend_from_slice(&[ESC, ST_FINAL]);
    v
}

fn started(agent: &str) -> Transition {
    Transition::Started {
        agent: agent.into(),
    }
}

#[test]
fn arms_on_agent_command() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("133;C;claude -p hello")),
        vec![started("claude")]
    );
}

#[test]
fn arms_on_pi_command() {
    let mut d = AgentDetector::new();
    assert_eq!(run(&mut d, &osc("133;C;pi")), vec![started("pi")]);
}

#[test]
fn arms_on_opencode_and_grok_commands() {
    for agent in ["opencode", "grok", "agy"] {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc(&format!("133;C;{agent}"))),
            vec![started(agent)]
        );
    }
}

#[test]
fn arms_on_pathed_and_wrapped_command() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("133;C;/usr/local/bin/codex exec")),
        vec![started("codex")]
    );
    let mut d2 = AgentDetector::new();
    assert_eq!(
        run(&mut d2, &osc("133;C;npx claude")),
        vec![started("claude")]
    );
}

#[test]
fn arms_on_dash_suffixed_alias() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("133;C;claude-enigma")),
        vec![started("claude")]
    );
}

#[test]
fn does_not_arm_on_other_commands() {
    let mut d = AgentDetector::new();
    assert!(run(&mut d, &osc("133;C;vim src/main.rs")).is_empty());
    assert!(run(&mut d, &osc("133;C;cat claude.txt")).is_empty());
    assert!(run(&mut d, &osc("133;C;claudexyz")).is_empty());
}

#[test]
fn ignores_bell_and_plain_output() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    assert!(run(&mut d, &[BEL]).is_empty());
    assert!(run(&mut d, b"thinking...\x07more").is_empty());
}

#[test]
fn terax_marker_drives_status() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;attention")),
        vec![Transition::Attention]
    );
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;working")),
        vec![Transition::Working]
    );
    assert!(run(&mut d, &osc("777;notify;Terax;working")).is_empty());
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;finished")),
        vec![Transition::Finished]
    );
}

#[test]
fn terax_marker_auto_arms_without_preexec() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;attention")),
        vec![started("claude"), Transition::Attention]
    );
}

#[test]
fn four_field_marker_self_arms_named_agent() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;codex;working")),
        vec![started("codex"), Transition::Working]
    );
    let mut g = AgentDetector::new();
    assert_eq!(
        run(&mut g, &osc("777;notify;Terax;gemini;finished")),
        vec![started("gemini"), Transition::Finished]
    );
}

#[test]
fn pi_marker_self_arms_and_drives_status() {
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;pi;working")),
        vec![started("pi"), Transition::Working]
    );
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;pi;finished")),
        vec![Transition::Finished]
    );
}

#[test]
fn four_field_marker_ignores_unknown_agent() {
    let mut d = AgentDetector::new();
    assert!(run(&mut d, &osc("777;notify;Terax;evil;attention")).is_empty());
    // A known agent in the same chunk still works.
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;codex;attention")),
        vec![started("codex"), Transition::Attention]
    );
}

#[test]
fn four_field_marker_drives_status_after_preexec() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;gemini"));
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;gemini;attention")),
        vec![Transition::Attention]
    );
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;gemini;working")),
        vec![Transition::Working]
    );
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;gemini;finished")),
        vec![Transition::Finished]
    );
}

thread_local! {
    static NOW: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

fn fake_now() -> Instant {
    NOW.with(|now| {
        let value = now.get().unwrap_or_else(Instant::now);
        now.set(Some(value));
        value
    })
}

fn advance(by: Duration) {
    NOW.with(|now| now.set(Some(fake_now() + by)));
}

fn timed() -> AgentDetector {
    AgentDetector::with_clock(
        DEFAULT_AGENTS.iter().map(|s| s.to_string()).collect(),
        AgentLink::new(),
        fake_now,
    )
}

#[test]
fn generic_osc777_and_osc9_attention_only_when_armed() {
    let mut d = timed();
    assert!(run(&mut d, &osc("777;notify;Other;ready")).is_empty());
    assert!(run(&mut d, &osc("9;needs you")).is_empty());
    run(&mut d, &osc("133;C;codex"));
    assert_eq!(
        run(&mut d, &osc("777;notify;Codex;ready")),
        vec![Transition::Attention]
    );
    advance(ATTENTION_REPEAT);
    assert_eq!(
        run(&mut d, &osc("9;needs you")),
        vec![Transition::Attention]
    );
    assert!(run(&mut d, &osc("9;4;1;50")).is_empty());
}

#[test]
fn repeated_generic_attention_is_one_transition_until_the_window_passes() {
    let mut d = timed();
    run(&mut d, &osc("133;C;codex"));
    assert_eq!(
        run(&mut d, &osc("9;turn complete")),
        vec![Transition::Attention]
    );
    // A TUI that rings OSC 9 on every redraw must not flood the frontend.
    for _ in 0..500 {
        advance(Duration::from_millis(5));
        assert!(run(&mut d, &osc("9;still waiting")).is_empty());
    }
    // The next turn of an agent without hooks arrives much later.
    advance(ATTENTION_REPEAT);
    assert_eq!(
        run(&mut d, &osc("9;turn complete")),
        vec![Transition::Attention]
    );
}

#[test]
fn a_new_turn_after_working_is_a_fresh_transition() {
    let mut d = timed();
    run(&mut d, &osc("133;C;claude"));
    assert_eq!(run(&mut d, &osc("9;done")), vec![Transition::Attention]);
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;working")),
        vec![Transition::Working]
    );
    assert_eq!(
        run(&mut d, &osc("9;done again")),
        vec![Transition::Attention]
    );
}

#[test]
fn a_hook_marker_and_its_generic_twin_are_one_attention() {
    let mut d = timed();
    run(&mut d, &osc("133;C;codex"));
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;codex;finished")),
        vec![Transition::Finished]
    );
    assert!(run(&mut d, &osc("9;Agent turn complete")).is_empty());
    advance(ATTENTION_REPEAT);
    assert_eq!(
        run(&mut d, &osc("9;Agent turn complete")),
        vec![Transition::Attention]
    );
}

#[test]
fn disarming_forgets_the_attention_window() {
    let mut d = timed();
    run(&mut d, &osc("133;C;codex"));
    assert_eq!(run(&mut d, &osc("9;x")), vec![Transition::Attention]);
    run(&mut d, &osc("133;D;0"));
    run(&mut d, &osc("133;C;codex"));
    assert_eq!(run(&mut d, &osc("9;x")), vec![Transition::Attention]);
}

#[test]
fn plain_output_is_skipped_without_scanning_state_and_escapes_still_split_anywhere() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    let big = vec![b'a'; 1024 * 1024];
    assert!(run(&mut d, &big).is_empty());
    let marker = osc("777;notify;Terax;attention");
    // Every split point of the marker, embedded in plain text.
    for split in 1..marker.len() {
        let mut d = AgentDetector::new();
        run(&mut d, &osc("133;C;claude"));
        let mut out = run(&mut d, &[&big[..100], &marker[..split]].concat());
        out.extend(run(&mut d, &[&marker[split..], &big[..100]].concat()));
        assert_eq!(out, vec![Transition::Attention], "split at {split}");
    }
}

#[test]
fn a_body_that_ends_exactly_at_the_limit_still_terminates() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    let body = format!("9;{}", "x".repeat(OSC_MAX - 2));
    assert_eq!(body.len(), OSC_MAX);
    assert_eq!(run(&mut d, &osc(&body)), vec![Transition::Attention]);
    let too_long = format!("9;{}", "x".repeat(OSC_MAX - 1));
    assert!(run(&mut d, &osc(&too_long)).is_empty());
    // The decoder resynchronises on the next sequence.
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;attention")),
        vec![Transition::Attention]
    );
}

#[test]
fn exits_on_133d() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    assert_eq!(run(&mut d, &osc("133;D;0")), vec![Transition::Exited]);
    assert!(run(&mut d, &osc("133;D;0")).is_empty());
}

#[test]
fn shell_titles_around_preexec_never_name_the_session() {
    for name in DEFAULT_AGENTS {
        let mut d = AgentDetector::new();
        for _ in 0..2 {
            let input = format!(
                "\x1b]2;before preexec\x07\x1b]133;C;{name} --resume\x07\x1b[0m\x1b]0;{name} ~/D/Harbor\x07\x1b]2;{name} --resume\x07\x1b]0;arbitrary custom title\x07\x1b[?2004h\x1b]0;Real task\x07\x1b[?2004l\x1b]0;back in shell\x07\x1b]133;D;0\x07"
            );
            let mut titles = Vec::new();
            for byte in input.bytes() {
                d.process(&[byte], |event| {
                    if let Signal::Title(t) = event {
                        titles.push(t);
                    }
                });
            }
            assert_eq!(titles, ["Real task"]);
        }
    }
}

#[test]
fn titles_follow_the_armed_run_including_structured_hooks() {
    let mut d = AgentDetector::new();
    let title = Signal::Title("Check cache invalidation".into());
    let seq = b"\x1b]0;Check cache invalidation\x07";
    assert!(run_all(&mut d, seq).is_empty());
    run(&mut d, &osc("133;C;claude"));
    run(&mut d, b"\x1b[?1004h");
    assert_eq!(run_all(&mut d, seq), std::slice::from_ref(&title));
    for prefix in ["✳", "◐", "◑", "✓", "✻", ""] {
        assert!(run_all(
            &mut d,
            &osc(&format!("2;{prefix} Check cache invalidation"))
        )
        .is_empty());
    }
    run(&mut d, &osc("133;D;0"));
    assert!(run_all(&mut d, seq).is_empty());
    d.link.apply_hook("claude", HookIntent::Start);
    assert_eq!(run_all(&mut d, seq), [title]);
}

#[test]
fn split_titles_strip_spinner_and_only_the_known_folder() {
    let mut d = AgentDetector::new();
    d.set_cwd(r"C:\work\old");
    run(&mut d, &osc("7;file://localhost/work/probe%20folder/"));
    run(&mut d, &osc("133;C;codex"));
    run(&mut d, b"\x1b[?1049h");
    let mut out = Vec::new();
    for frame in [
        "probe folder",
        "⠋ probe folder",
        "⠼ Fix cache | probe folder",
        "⠴ Fix cache | probe folder",
        "Fix cache | probe folder",
        "Fix cache | tests",
    ] {
        for byte in osc(&format!("2;{frame}")) {
            d.process(&[byte], |event| out.push(event));
        }
    }
    assert_eq!(
        out,
        [
            Signal::Title("Fix cache".into()),
            Signal::Title("Fix cache | tests".into())
        ]
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn foreground_folder_matches_codex_titles_despite_in_command_osc7() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;codex"));
    run(&mut d, b"\x1b[?2004h");
    d.set_cwd("/work/actual");
    run(&mut d, &osc("7;file://remote/fake"));
    assert_eq!(
        run_all(&mut d, &osc("0;Fix cache | actual")),
        [Signal::Title("Fix cache".into())]
    );
}

#[test]
fn titles_are_bounded_plain_text() {
    let mut d = AgentDetector::new();
    d.set_cwd(r"C:\work\site");
    run(&mut d, &osc("133;C;claude"));
    run(&mut d, b"\x1b[?1004h");
    for text in [
        "",
        " ✳ Claude Code ",
        "claude",
        "Codex",
        " ◐ ",
        "site",
        "pwsh.exe",
        "-zsh",
        "bash",
        "/tmp/my project",
        r"C:\work\app",
        r"\\server\share",
        "~/src",
        "dir/file",
        "../relative",
    ] {
        assert!(
            run_all(&mut d, &osc(&format!("0;{text}"))).is_empty(),
            "{text}"
        );
    }
    assert!(run_all(&mut d, b"\x1b]0;\xff\x07").is_empty());
    let input = format!("2; \x01◑ \u{202e}a\nb\t;c\x7f{} ", "界".repeat(140));
    let expected = format!("ab;c{}", "界".repeat(116));
    assert_eq!(run_all(&mut d, &osc(&input)), [Signal::Title(expected)]);
    assert!(run_all(&mut d, &osc(&input)).is_empty());
}

#[test]
fn bel_terminator_inside_osc_is_not_attention() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    let mut seq = vec![ESC, OSC_INTRO];
    seq.extend_from_slice(b"0;set title");
    seq.push(BEL);
    assert!(run(&mut d, &seq).is_empty());
}

#[test]
fn started_split_across_chunks() {
    let mut d = AgentDetector::new();
    assert!(run(&mut d, &[ESC, OSC_INTRO]).is_empty());
    assert!(run(&mut d, b"133;C;cla").is_empty());
    let mut out = run(&mut d, b"ude");
    out.extend(run(&mut d, &[ESC, ST_FINAL]));
    assert_eq!(out, vec![started("claude")]);
}

#[test]
fn finish_reports_exited_when_armed() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    let mut out = Vec::new();
    d.finish(|signal| out.push(signal));
    assert_eq!(out, vec![Signal::Transition(Transition::Exited)]);
    let mut out2 = Vec::new();
    d.finish(|signal| out2.push(signal));
    assert!(out2.is_empty());
}

#[test]
fn oversized_osc_does_not_panic() {
    let mut d = AgentDetector::new();
    run(&mut d, &osc("133;C;claude"));
    let mut seq = vec![ESC, OSC_INTRO];
    seq.extend(std::iter::repeat_n(b'x', OSC_MAX + 100));
    seq.extend_from_slice(&[ESC, ST_FINAL]);
    assert!(run(&mut d, &seq).is_empty());
    assert_eq!(
        run(&mut d, &osc("777;notify;Terax;attention")),
        vec![Transition::Attention]
    );
}

fn note(kind: NotificationKind, title: Option<&str>, body: &str) -> TerminalNotification {
    TerminalNotification {
        kind,
        title: title.map(str::to_string),
        body: body.to_string(),
    }
}

#[test]
fn arms_on_windows_command_forms() {
    for command in [
        "claude.exe",
        "claude.cmd --resume",
        "CLAUDE.EXE",
        ".\\claude.exe",
        "& 'C:\\Users\\me\\.local\\bin\\claude.exe' -p hi",
        "\"C:\\Program Files\\nodejs\\claude.cmd\" --model opus",
        "C:\\Users\\me\\AppData\\Roaming\\npm\\claude.ps1",
        "npx -y @anthropic-ai/claude-code@latest",
        "cmd /c claude",
        "pwsh -NoProfile -Command claude.exe",
    ] {
        let mut d = AgentDetector::new();
        assert_eq!(
            run(&mut d, &osc(&format!("133;C;{command}"))),
            vec![started("claude")],
            "{command}"
        );
    }
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("133;C;codex.cmd exec")),
        vec![started("codex")]
    );
    let mut d = AgentDetector::new();
    assert_eq!(
        run(&mut d, &osc("133;C;gemini.ps1")),
        vec![started("gemini")]
    );
}

#[test]
fn windows_forms_do_not_arm_on_lookalikes() {
    for command in [
        "claude.txt",
        "notepad claude.md",
        "claudexyz.exe",
        "type claude.log",
        "dir C:\\docs\\claude.bak",
    ] {
        let mut d = AgentDetector::new();
        assert!(
            run(&mut d, &osc(&format!("133;C;{command}"))).is_empty(),
            "{command}"
        );
    }
}

#[test]
fn a_bell_is_a_terminal_notification() {
    let mut d = timed();
    assert_eq!(
        notifications(&mut d, b"build done\x07"),
        vec![note(NotificationKind::Bell, None, "")]
    );
}

#[test]
fn an_armed_agents_bell_is_not_a_terminal_notification() {
    let mut d = timed();
    run(&mut d, &osc("133;C;opencode"));
    assert!(run_all(&mut d, b"ding\x07").is_empty());
    run(&mut d, &osc("133;D;0"));
    advance(NOTIFY_WINDOW);
    assert_eq!(notifications(&mut d, b"\x07").len(), 1);
}

#[test]
fn a_bell_terminating_an_osc_is_not_a_bell() {
    let mut d = timed();
    assert!(run_all(&mut d, b"\x1b]0;title\x07").is_empty());
}

#[test]
fn notifications_are_rate_limited_and_deduplicated() {
    let mut d = timed();
    assert_eq!(notifications(&mut d, b"\x07\x07\x07").len(), 1);
    advance(NOTIFY_DUPLICATE);
    assert_eq!(notifications(&mut d, b"\x07").len(), 1);
    // A burst of distinct notifications is capped per window.
    let mut allowed = 0;
    for index in 0..6 {
        advance(NOTIFY_DUPLICATE);
        allowed += notifications(&mut d, &osc(&format!("9;message {index}"))).len();
    }
    assert_eq!(allowed, usize::from(NOTIFY_BURST) - 2);
    advance(NOTIFY_WINDOW);
    assert_eq!(notifications(&mut d, &osc("9;fresh window")).len(), 1);
}

#[test]
fn osc9_is_a_notification_unless_it_is_a_conemu_command() {
    let mut d = timed();
    assert_eq!(
        notifications(&mut d, &osc("9;Build finished")),
        vec![note(NotificationKind::Osc9, None, "Build finished")]
    );
    advance(NOTIFY_DUPLICATE);
    assert_eq!(
        notifications(&mut d, &osc("9;3 tests passed")),
        vec![note(NotificationKind::Osc9, None, "3 tests passed")]
    );
    for command in ["9;4;1;50", "9;4", "9;9;C:\\work", "9;1;100"] {
        advance(NOTIFY_DUPLICATE);
        assert!(notifications(&mut d, &osc(command)).is_empty(), "{command}");
    }
    assert!(notifications(&mut d, &osc("9;")).is_empty());
}

#[test]
fn osc777_notify_splits_title_and_body() {
    let mut d = timed();
    assert_eq!(
        notifications(&mut d, &osc("777;notify;Deploy;prod; 2 of 3 done")),
        vec![note(
            NotificationKind::Osc777,
            Some("Deploy"),
            "prod; 2 of 3 done"
        )]
    );
    advance(NOTIFY_DUPLICATE);
    assert!(notifications(&mut d, &osc("777;precmd")).is_empty());
    assert!(notifications(&mut d, &osc("777;notify;Terax;codex;finished")).is_empty());
}

#[test]
fn osc99_supports_single_chunked_and_base64_notifications() {
    let mut d = timed();
    assert_eq!(
        notifications(&mut d, &osc("99;;Hello")),
        vec![note(NotificationKind::Osc99, None, "Hello")]
    );
    advance(NOTIFY_DUPLICATE);
    let mut chunked = run_all(&mut d, &osc("99;i=1:d=0;Build"));
    chunked.extend(run_all(&mut d, &osc("99;i=1:d=0:p=body;all green")));
    assert!(chunked.is_empty());
    assert_eq!(
        notifications(&mut d, &osc("99;i=1:p=body;!")),
        vec![note(NotificationKind::Osc99, Some("Build"), "all green!")]
    );
    advance(NOTIFY_DUPLICATE);
    assert_eq!(
        notifications(&mut d, &osc("99;e=1;SGVsbG8gd29ybGQ=")),
        vec![note(NotificationKind::Osc99, None, "Hello world")]
    );
    advance(NOTIFY_DUPLICATE);
    for ignored in ["99;p=close:i=1;", "99;p=?;", "99;e=1;***", "99;p=icon;AAAA"] {
        assert!(notifications(&mut d, &osc(ignored)).is_empty(), "{ignored}");
    }
}

#[test]
fn base64_decoding_handles_padding_and_rejects_garbage() {
    assert_eq!(decode_base64(b"TWFu").unwrap(), b"Man");
    assert_eq!(decode_base64(b"TWE=").unwrap(), b"Ma");
    assert_eq!(decode_base64(b"TQ==").unwrap(), b"M");
    assert_eq!(decode_base64(b"TQ").unwrap(), b"M");
    assert_eq!(decode_base64(b"").unwrap(), b"");
    assert_eq!(decode_base64(b"T").ok_or(()), Err(()));
    assert_eq!(decode_base64(b"T*Q=").ok_or(()), Err(()));
}

#[test]
fn notification_text_is_sanitized_and_bounded() {
    let mut d = timed();
    let long = "x".repeat(1500);
    let out = notifications(&mut d, &osc(&format!("777;notify;a\x01b;{long}")));
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].title.as_deref(), Some("ab"));
    assert!(out[0].body.len() <= MAX_NOTIFY_BODY + 3);
}

#[test]
fn osc_notifications_are_attention_not_notifications_while_an_agent_runs() {
    let mut d = timed();
    run(&mut d, &osc("133;C;codex"));
    let signals = run_all(&mut d, &osc("9;needs you"));
    assert_eq!(signals, vec![Signal::Transition(Transition::Attention)]);
}

#[test]
fn notification_event_wire_shape() {
    let event = note(NotificationKind::Osc777, Some("T"), "B").into_event(4);
    assert_eq!(
        serde_json::to_value(event).unwrap(),
        serde_json::json!({ "ptyId": 4, "title": "T", "body": "B", "kind": "osc777" })
    );
    let bell = note(NotificationKind::Bell, None, "").into_event(1);
    assert_eq!(
        serde_json::to_value(bell).unwrap(),
        serde_json::json!({ "ptyId": 1, "body": "", "kind": "bell" })
    );
}

fn hooked(link: &Arc<AgentLink>, intent: HookIntent) -> Vec<Transition> {
    link.apply_hook("claude", intent).0
}

#[test]
fn hooks_self_arm_then_track_turns() {
    let link = AgentLink::new();
    assert_eq!(hooked(&link, HookIntent::Start), vec![started("claude")]);
    assert_eq!(hooked(&link, HookIntent::Working), [Transition::Working]);
    assert!(hooked(&link, HookIntent::Working).is_empty());
    assert!(hooked(&link, HookIntent::Activity).is_empty());
    assert_eq!(
        hooked(&link, HookIntent::Attention),
        vec![Transition::Attention]
    );
    assert!(hooked(&link, HookIntent::Attention).is_empty());
    assert_eq!(
        hooked(&link, HookIntent::Finished),
        vec![Transition::Finished]
    );
    assert_eq!(
        hooked(&link, HookIntent::Working),
        vec![Transition::Working]
    );
    assert!(hooked(&link, HookIntent::Quiet).is_empty());
}

#[test]
fn tool_activity_never_hides_a_pending_attention() {
    let link = AgentLink::new();
    hooked(&link, HookIntent::Working);
    assert_eq!(
        hooked(&link, HookIntent::Attention),
        vec![Transition::Attention]
    );
    // A background tool hook that lost the race against the permission
    // request arrives afterwards, and so does tool traffic for another tool.
    for _ in 0..3 {
        assert!(hooked(&link, HookIntent::Activity).is_empty());
    }
    // Still waiting: another attention is the same moment, not a new one.
    assert!(hooked(&link, HookIntent::Attention).is_empty());
    assert_eq!(
        hooked(&link, HookIntent::Working),
        vec![Transition::Working]
    );
}

#[test]
fn trailing_activity_hooks_do_not_start_an_agent() {
    let link = AgentLink::new();
    assert!(hooked(&link, HookIntent::Activity).is_empty());
    assert!(hooked(&link, HookIntent::Quiet).is_empty());
    assert!(!link.is_armed());
    assert!(!link.is_hooked());
}

#[test]
fn a_first_attention_hook_arms_before_signalling() {
    let link = AgentLink::new();
    assert_eq!(
        hooked(&link, HookIntent::Attention),
        vec![started("claude"), Transition::Attention]
    );
}

#[test]
fn a_hook_after_osc_arming_does_not_start_twice() {
    let link = AgentLink::new();
    let mut d = AgentDetector::with_link(link.clone());
    assert_eq!(run(&mut d, &osc("133;C;claude")), vec![started("claude")]);
    assert!(hooked(&link, HookIntent::Start).is_empty());
    assert!(link.is_hooked());
    assert!(run(&mut d, &osc("133;C;claude")).is_empty());
}

#[test]
fn osc_state_hints_are_ignored_for_a_hooked_agent() {
    let link = AgentLink::new();
    let mut d = timed_with(link.clone());
    run(&mut d, &osc("133;C;codex"));
    hooked(&link, HookIntent::Working);
    assert!(run_all(&mut d, &osc("9;Agent turn complete")).is_empty());
    assert!(run_all(&mut d, &osc("777;notify;Terax;codex;finished")).is_empty());
    assert!(run_all(&mut d, b"\x07").is_empty());
    // Process lifecycle still comes from OSC 133.
    assert_eq!(run(&mut d, &osc("133;D;0")), vec![Transition::Exited]);
    assert!(!link.is_hooked());
    run(&mut d, &osc("133;C;codex"));
    advance(ATTENTION_REPEAT);
    assert_eq!(run(&mut d, &osc("9;done")), vec![Transition::Attention]);
}

#[test]
fn a_hook_after_the_process_exited_starts_a_fresh_run() {
    let link = AgentLink::new();
    let mut d = AgentDetector::with_link(link.clone());
    run(&mut d, &osc("133;C;claude"));
    run(&mut d, &osc("133;D;0"));
    assert_eq!(
        hooked(&link, HookIntent::Working),
        vec![started("claude"), Transition::Working]
    );
}

fn timed_with(link: Arc<AgentLink>) -> AgentDetector {
    AgentDetector::with_clock(
        DEFAULT_AGENTS.iter().map(|s| s.to_string()).collect(),
        link,
        fake_now,
    )
}

#[test]
fn codex_completed_turn_stops_work_across_split_reads() {
    let mut d = AgentDetector::new();
    let mut events = Vec::new();
    for byte in concat!(
        "\x1b]133;C;codex\x07",
        "\x1b]7501;state=idle:app=codex\x1b\\",
        "\x1b]7501;state=working:app=codex\x1b\\",
        "\x1b]7501;state=done:app=codex\x1b\\",
        "\x1b]7501;state=done:app=codex:id=untrusted\x07",
        "\x1b]7501;state=working:app=codex\x07",
        "\x1b]7501;state=done:app=codex\x07",
    )
    .bytes()
    {
        events.extend(run(&mut d, &[byte]));
    }
    assert_eq!(
        events,
        [
            started("codex"),
            Transition::Idle,
            Transition::Working,
            Transition::CodexDone,
            Transition::Working,
            Transition::CodexDone,
        ]
    );
    assert!(d.link.display.lock().unwrap().key.is_none());
}

#[test]
fn codex_final_state_requires_a_native_turn_and_yields_to_hooks() {
    let link = AgentLink::new();
    let mut d = timed_with(link.clone());
    let state = |s: &str| osc(&format!("7501;state={s}:app=codex"));
    for final_state in ["done", "error"] {
        assert!(run(&mut d, &state(final_state)).is_empty());
        assert!(!link.is_armed());
    }
    run(&mut d, &state("working"));
    assert!(run(&mut d, &osc("7501;state=done:app=other")).is_empty());
    assert_eq!(run(&mut d, &state("error")), [Transition::Error]);
    assert!(run(&mut d, &state("error")).is_empty());
    run(&mut d, &state("working"));
    run(&mut d, &osc("133;D;0"));
    assert!(run(&mut d, &state("done")).is_empty());
    run(&mut d, &state("working"));
    link.apply_hook("codex", HookIntent::Attention);
    for s in ["done", "error", "idle"] {
        assert!(run(&mut d, &state(s)).is_empty());
    }
    link.apply_hook("codex", HookIntent::Finished);
    assert!(run(&mut d, &state("working")).is_empty());
}

#[test]
fn codex_native_status_outranks_generic_terminal_notifications() {
    for final_state in ["done", "error"] {
        for notice in [
            "9;Done",
            "99;;Done",
            "777;notify;app;Done",
            "777;notify;Terax;codex;attention",
        ] {
            let mut d = AgentDetector::new();
            run(&mut d, &osc("7501;state=working:app=codex"));
            run(&mut d, &osc(&format!("7501;state={final_state}:app=codex")));
            assert!(run_all(&mut d, &osc(notice)).is_empty());
            assert_eq!(
                run(&mut d, &osc("7501;state=blocked:app=codex:kind=permission")),
                [Transition::Approval]
            );
            assert_eq!(
                run(&mut d, &osc("7501;state=blocked:app=codex")),
                [Transition::Attention]
            );
            run(&mut d, &osc("133;D;0"));
            run(&mut d, &osc("133;C;codex"));
            assert_eq!(run(&mut d, &osc(notice)), [Transition::Attention]);
        }
    }
}

#[test]
fn codex_native_state_is_pane_local_and_never_uses_an_osc_id() {
    let mut d = AgentDetector::new();
    assert_eq!(run(&mut d, &osc("133;C;codex")), vec![started("codex")]);
    let state = |s: &str| osc(&format!("7501;state={s}:app=codex"));
    assert_eq!(run(&mut d, &state("idle")), vec![Transition::Idle]);
    assert_eq!(run(&mut d, &state("working")), vec![Transition::Working]);
    assert_eq!(
        run(
            &mut d,
            &osc("7501;state=blocked:app=codex:kind=permission:id=ignored")
        ),
        vec![Transition::Approval]
    );
    assert_eq!(run(&mut d, &state("blocked")), vec![Transition::Attention]);
    assert_eq!(run(&mut d, &state("idle")), vec![Transition::Idle]);
    assert!(run(&mut d, &state("future")).is_empty());
    assert_eq!(run(&mut d, &osc("133;D")), vec![Transition::Exited]);
    assert_eq!(run(&mut d, &osc("133;C;claude")), vec![started("claude")]);
    assert!(run(&mut d, &state("idle")).is_empty());
}

#[test]
fn typed_agents_name_their_own_tab_without_discovery() {
    use terax_state::agents::{
        reducer::{ModelEvent, SignalKind},
        WindowAgents,
    };
    for (provider, osc) in [
        ("claude", "✳ Parser fixture"),
        ("codex", "⠋ Parser fixture | project"),
    ] {
        let mut detector = AgentDetector::new();
        detector.set_cwd("/fixture/project");
        let mut model = WindowAgents::default();
        model.open(1, Some(2), Some(3));
        let input = format!("\x1b]133;C;{provider}\x07\x1b[?2004h\x1b]0;{osc}\x07");
        let mut projection = None;
        for byte in input.bytes() {
            detector.process(&[byte], |signal| match signal {
                Signal::Transition(Transition::Started { agent }) => {
                    model.apply(
                        1,
                        ModelEvent::Signal {
                            id: 1,
                            kind: SignalKind::Started,
                            agent: Some(&agent),
                            at: 1,
                        },
                        1,
                    );
                }
                Signal::Title(title) => {
                    projection = model.set_title(1, title).entities.upsert.remove("1");
                }
                _ => {}
            })
        }
        let entity = projection.unwrap();
        assert_eq!(entity["title"], "Parser fixture");
        assert_eq!(entity["tabId"], 3);
        assert_eq!(entity["session"]["agent"], provider);
    }
}

#[test]
fn exact_resume_is_scoped_to_the_run_and_resets_on_codex_new() {
    let id = "11111111-2222-4333-a444-555555555555";
    for cmd in [
        "codex resume",
        "codex --remote unix:// resume",
        "codex --remote unix:// --no-alt-screen resume",
        "codex --no-daemon --no-alt-screen resume",
        "claude --session-id",
        "claude --resume",
        "claude -r",
    ] {
        let mut detector = AgentDetector::new();
        detector.set_cwd("/fixture/project");
        run(&mut detector, &osc(&format!("133;C;{cmd} {id}")));
        let provider = cmd.split_whitespace().next().unwrap();
        assert_eq!(
            detector.link.display.lock().unwrap().key,
            Some(format!("{provider}:{id}"))
        );
        if provider == "codex" {
            run(&mut detector, b"\x1b[?2004h");
            assert_eq!(
                run_all(&mut detector, &osc("0;Fixture test | project")),
                vec![Signal::Title("Fixture test".into())]
            );
            run(&mut detector, &osc("7501;state=idle:app=codex"));
            assert_eq!(
                run_all(&mut detector, &osc("0;project")),
                vec![Signal::Title(String::new())]
            );
            assert!(detector.link.display.lock().unwrap().key.is_none());
        }
        run(&mut detector, &osc("133;D"));
        assert!(detector.link.display.lock().unwrap().key.is_none());
    }
    for cmd in [
        "codex fork",
        "codex resume --last",
        "echo codex resume",
        "claude --resume --fork-session",
        "codex --remote ws://other resume",
        "codex --no-daemon --remote unix:// resume",
        "codex --no-daemon fork",
    ] {
        assert!(resume_key(format!("{cmd} {id}").as_bytes()).is_none());
    }
    assert!(resume_key(b"codex resume some-title").is_none());
}

#[test]
fn a_direct_launch_arms_without_shell_or_hooks_and_native_titles_survive_self_arm() {
    let mut detector = AgentDetector::new();
    detector.link.display.lock().unwrap().key =
        Some("claude:11111111-2222-4333-a444-555555555555".into());
    detector.start_bound(&|event| assert_eq!(event, started("claude")));
    assert!(detector.link.is_armed());
    let mut detector = AgentDetector::new();
    detector.set_cwd("/fixture/project");
    run(&mut detector, &osc("7501;state=idle:app=codex"));
    assert_eq!(
        run_all(&mut detector, &osc("0;⠋ Fixture test | project")),
        vec![Signal::Title("Fixture test".into())]
    );
    assert!(detector.link.display.lock().unwrap().key.is_none());
}

#[test]
fn codex_display_name_needs_the_foreground_tui_and_an_uncut_title() {
    let mut d = AgentDetector::new();
    d.set_cwd("/fixture/project");
    let name = osc("0;Read Terax project guidance | project");
    let evidence = |d: &AgentDetector| d.link.display.lock().unwrap().codex_title.clone();
    d.foreground_codex = Box::new(|| Some(18));
    run(&mut d, b"\x1b[?2004h");
    run(&mut d, &osc("133;C;codex"));
    run(&mut d, &name);
    assert_eq!(evidence(&d), None, "shell preexec");
    run(&mut d, b"\x1b[?2004h\x1b[?1004h");
    d.foreground_codex = Box::new(|| None);
    run(&mut d, &name);
    assert_eq!(evidence(&d), None, "other foreground executable");
    d.foreground_codex = Box::new(|| Some(18));
    for rejected in [
        "⣿ Read Terax project guidance | project",
        "Read Terax project guidance | other",
        "Read Terax project guidance | project | project",
        "Read Terax project guidance... | project",
        "Read Terax project guidance…",
        "Read Terax project guidance\u{202e}",
        "  Read Terax project guidance",
        "codex",
        "",
        &"a".repeat(49),
        &"a".repeat(OSC_MAX + 1),
    ] {
        run(&mut d, &name);
        assert_eq!(
            evidence(&d),
            Some((18, "Read Terax project guidance".into()))
        );
        run(&mut d, &osc(&format!("2;{rejected}")));
        assert_eq!(evidence(&d), None, "{rejected}");
    }
    run(&mut d, &osc("0;Changed | project"));
    assert_eq!(evidence(&d), Some((18, "Changed".into())));
    run(&mut d, &osc("0;project"));
    assert_eq!(evidence(&d), None, "/new");
    run(&mut d, &name);
    run(&mut d, b"\x1b[?1004l\x1b[?2004l");
    assert_eq!(evidence(&d), None, "left the screen");
    run(&mut d, b"\x1b[?1004h");
    run(&mut d, &name);
    run(&mut d, &osc("133;D;0"));
    assert_eq!(evidence(&d), None, "exit");
}

#[test]
fn native_codex_title_can_precede_status_only_in_the_same_foreground_process() {
    for foreground in [Some(18), Some(19), None] {
        let mut d = AgentDetector::new();
        d.set_cwd("/fixture/project");
        d.foreground_codex = Box::new(|| Some(18));
        for b in b"\x1b[?2004h\x1b[?1004h\x1b]0;project\x07\x1b]0;Read Terax project guidance | project\x07" {
            assert!(run_all(&mut d,&[*b]).is_empty());
        }
        d.foreground_codex = Box::new(move || foreground);
        let events = run_all(&mut d, &osc("7501;state=idle:app=codex"));
        let hints = d.link.display.lock().unwrap();
        assert_eq!(hints.key, None);
        assert_eq!(hints.codex_title.is_some(), foreground == Some(18));
        assert_eq!(
            events.contains(&Signal::Title("Read Terax project guidance".into())),
            foreground == Some(18)
        );
    }
}

#[test]
fn codex_late_name_survives_work_approval_and_idle() {
    let mut d = AgentDetector::new();
    d.set_cwd("/fixture/project");
    d.foreground_codex = Box::new(|| Some(18));
    run(&mut d, b"\x1b[?2004h\x1b[?1004h");
    run(&mut d, &osc("0;project"));
    run(&mut d, &osc("7501;state=idle:app=codex"));
    for (state, title) in [
        ("idle", "Fixture title | project"),
        ("working", "⠹ Fixture title | project"),
        ("blocked", "[ ! ] Action Required | Fixture title | project"),
        ("blocked", "[ . ] Action Required | Fixture title | project"),
        ("working", "⠏ Fixture title | project"),
        ("idle", "Fixture title | project"),
    ] {
        run(&mut d, &osc(&format!("7501;state={state}:app=codex")));
        let events = run_all(&mut d, &osc(&format!("0;{title}")));
        assert_eq!(
            d.link.display.lock().unwrap().codex_title,
            Some((18, "Fixture title".into()))
        );
        assert!(events
            .iter()
            .all(|e| !matches!(e, Signal::Title(t) if t != "Fixture title")));
    }
}
