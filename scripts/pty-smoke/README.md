# PTY transport smoke

The macOS runner remains `python3 scripts/pty-smoke/run.py`. The two drivers have different fixtures. Compare like runs.

## Windows

Use a disposable Windows VM with a clean user account, WebView2, Python 3.11+, Node 24, pnpm and the Terax Windows build prerequisites. The account matters because Windows may consult the registry even when the child receives a clean environment. Keep the checkout and temporary directory on the same local drive and install the locked dependencies with pnpm. Run from the repository root.

```powershell
python -B scripts/pty-smoke/windows.py --run
```

This opt-in command builds an isolated Rust library test with embedded assets. It uses a fresh Tauri identifier, app directories and WebView2 profile. The host waits until it belongs to a private Windows job. It opens only the synthetic Node child through the real PTY hub. No user shell or installed Terax instance is needed. Leave the window visible until it closes. The runner allows five minutes for the live scenarios after the build.

### Integrated WebView2 and ConPTY checks

The Windows test counts acknowledgements from the loopback frame at the Rust protocol handler. All ten requests must arrive, yield no readable response in the frame and leave the hub counters unchanged. A browser error before delivery fails the run. The parser also rejects any unfinished record at exit, even after the expected final message.

The host uses the adapted byte transport. The report measures 60 writes from JavaScript to the matching output record in the WebView, including IPC and the child. It also checks an idle keepalive and subsequent echo, resize, exit after final output, the existing admission checks, reload and cleanup. After reload the page verifies that the old queue closed, reaps the orphan and reuses its pane with a new PTY ID. A late close of the old ID must leave the new terminal able to echo.

Each of ten children pauses after 25 numbered records. The test host checks the class the hub used to send each PTY’s last payload against its current class, including window occlusion. The validator matches these classes to the initial host classes by PTY ID and pane. Pane 3 must be focused and panes 4 through 12 hidden at both checkpoints. This samples the adapted byte transport once during the overlap. It does not measure native model output or rendered frames.

The flood requires all 65,536 numbered records, 64 ASCII bytes each, in order. ConPTY can add cursor and screen updates. Those bytes are outside the 4 MiB payload and included in a separate hub-to-WebView byte count. The report includes the peak observed queue and in-flight counts. A run without a sample during active delivery fails. The host waits on the original child handles after every batch, including the terminal left open across reload. All 15 children must exit before the host shuts down.

### Deterministic native delivery checks

Run these separate library tests on a Windows build runner with the default `native-vt` feature.

```powershell
cargo test --manifest-path src-tauri/Cargo.toml -p terax --lib --locked modules::pty::windows_smoke::delivery::
```

The tests attach ten native queues to the real hub core and feed distinct markers to all ten libghostty models. After acknowledging the initial frames, a second marker must reach every model. Only the focused ID may produce a new dirty notice and a native row update at the acknowledged offset. The negative control forces all ten focused and requires all ten updates. Promoting the nine hidden IDs on the same stream must produce their reset and dirty notices without reattachment. The tests also check window occlusion, the focused deadline, the immediate burst threshold and a resized frame that cannot finish until credit returns. These checks run in memory without WebView2, ConPTY or a renderer.

## Fixture checks

These tests exercise the parser, report checks, profile layout and Windows job cleanup without launching Terax or building Rust.

```powershell
node --test scripts/pty-smoke/windows.test.ts
python -B scripts/pty-smoke/test_windows.py
```
