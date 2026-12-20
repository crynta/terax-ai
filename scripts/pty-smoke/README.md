# PTY transport smoke

The macOS runner remains `python3 scripts/pty-smoke/run.py`. The two drivers have different fixtures. Compare like runs.

## Windows

Use a disposable Windows VM with a clean user account, WebView2, Python 3.11+, Node 24, pnpm and the Terax Windows build prerequisites. The account matters because Windows may consult the registry even when the child receives a clean environment. Keep the checkout and temporary directory on the same local drive and install the locked dependencies with pnpm. Run from the repository root.

```powershell
python -B scripts/pty-smoke/windows.py --run
```

This opt-in command builds an isolated Rust library test with embedded assets. It uses a fresh Tauri identifier, app directories and WebView2 profile. The host waits until it belongs to a private Windows job. It opens only the synthetic Node child through the real PTY hub. No user shell or installed Terax instance is needed. Leave the window visible until it closes. The runner allows five minutes for the live scenarios after the build.

### Integrated WebView2 and ConPTY checks

The host uses the adapted byte transport. The report measures 60 writes from JavaScript to the matching output record in the WebView, including IPC and the child. It also checks an idle keepalive and subsequent echo, resize, exit after final output, the existing admission checks, reload and cleanup. After reload the page verifies that the old queue closed, reaps the orphan and reuses its pane with a new PTY ID. A late close of the old ID must leave the new terminal able to echo.

Each of ten children pauses after 25 numbered records. One diagnostics snapshot must contain all ten live queues before the page asks for records 26 through 50. The validator matches each pane and PTY ID to the initial class the Rust host registered at open. Pane 3 must be focused and panes 4 through 12 hidden. The report shows these initial classes and the shared midpoint. It cannot observe later changes to the hub's effective class, native model output or rendered frames.

The flood requires all 65,536 numbered records, 64 ASCII bytes each, in order. ConPTY can add cursor and screen updates. Those bytes are outside the 4 MiB payload and included in a separate hub-to-WebView byte count. The report includes the peak observed queue and in-flight counts. A run without a sample during active delivery fails. The host waits on the original child handles after every batch, including the terminal left open across reload. All 15 children must exit before the host shuts down.

### Deterministic native delivery checks

Run these separate library tests on a Windows build runner with the default `native-vt` feature.

```powershell
cargo test --manifest-path src-tauri/Cargo.toml -p terax --lib --locked modules::pty::windows_smoke::delivery::
```

The tests attach ten native queues to the real hub core, then change presentation and feed a distinct marker to each libghostty model. All ten models must parse their marker. Only the focused ID may produce reset, dirty and native payload frames. The negative control forces all ten focused after attachment and must produce all ten IDs. The tests also check the focused deadline, immediate burst threshold and a resized frame that cannot finish until credit returns. These checks run in memory without WebView2, ConPTY or a renderer.

## Fixture checks

These tests exercise the parser, report checks, profile layout and Windows job cleanup without launching Terax or building Rust.

```powershell
node --test scripts/pty-smoke/windows.test.ts
python -B scripts/pty-smoke/test_windows.py
```
