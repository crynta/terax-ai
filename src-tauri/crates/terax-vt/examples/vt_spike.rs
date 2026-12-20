use std::error::Error;
use std::hint::black_box;
use std::io::{self, Read, Write};
use std::time::Instant;

// Exercise the application's actual PTY envelope without linking Tauri into the harness.
#[allow(dead_code)]
#[path = "../../../src/modules/pty/wire.rs"]
mod wire;

use serde_json::json;
use terax_vt::{RenderBridge, Terminal};

fn cpu_us() -> Result<u64, io::Error> {
    #[cfg(unix)]
    {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
        // SAFETY: getrusage writes the struct on success and retains no pointer.
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the preceding call succeeded.
        let usage = unsafe { usage.assume_init() };
        fn micros(time: libc::timeval) -> u64 {
            time.tv_sec as u64 * 1_000_000 + time.tv_usec as u64
        }
        Ok(micros(usage.ru_utime) + micros(usage.ru_stime))
    }
    #[cfg(not(unix))]
    {
        Err(io::Error::other("CPU measurement requires getrusage"))
    }
}

fn rss_bytes() -> Result<u64, Box<dyn Error>> {
    #[cfg(target_os = "macos")]
    #[allow(deprecated)] // libc's Mach bindings work without another dependency.
    {
        let mut info = std::mem::MaybeUninit::<libc::mach_task_basic_info>::uninit();
        let mut count = libc::MACH_TASK_BASIC_INFO_COUNT;
        // SAFETY: the destination and count match the requested Mach info flavor.
        let result = unsafe {
            libc::task_info(
                libc::mach_task_self(),
                libc::MACH_TASK_BASIC_INFO,
                info.as_mut_ptr().cast(),
                &mut count,
            )
        };
        if result != libc::KERN_SUCCESS || count != libc::MACH_TASK_BASIC_INFO_COUNT {
            return Err(io::Error::other(format!("Mach task_info returned {result}")).into());
        }
        // SAFETY: task_info succeeded and returned the complete structure.
        Ok(unsafe { info.assume_init() }.resident_size)
    }
    #[cfg(target_os = "linux")]
    {
        let statm = std::fs::read_to_string("/proc/self/statm")?;
        let pages: u64 = statm
            .split_whitespace()
            .nth(1)
            .ok_or("invalid statm")?
            .parse()?;
        // SAFETY: sysconf receives a valid constant and no pointers.
        let page_size = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) })?;
        Ok(pages * page_size)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(io::Error::other("Resident memory measurement requires macOS or Linux").into())
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let kind = args.next().ok_or("missing mode")?;
    let count: usize = args.next().ok_or("missing terminal count")?.parse()?;
    let cols = args.next().ok_or("missing column count")?.parse()?;
    let rows = args.next().ok_or("missing row count")?.parse()?;
    let history_lines = args.next().ok_or("missing history line limit")?.parse()?;
    let history_bytes = args.next().ok_or("missing history byte limit")?.parse()?;
    let warmup = args.next().ok_or("missing warmup tick count")?.parse()?;

    let mut packed = Vec::new();
    io::stdin().read_to_end(&mut packed)?;
    let mut remaining = packed.as_slice();
    let mut ticks = Vec::new();
    while !remaining.is_empty() {
        let (length, rest) = remaining.split_at_checked(4).ok_or("missing tick header")?;
        let len = u32::from_le_bytes(length.try_into()?) as usize;
        let (tick, rest) = rest.split_at_checked(len).ok_or("truncated tick")?;
        ticks.push(tick);
        remaining = rest;
    }

    let baseline = if kind == "history" { rss_bytes()? } else { 0 };
    let mut terminals = Vec::with_capacity(count);
    for _ in 0..count {
        let mut terminal = Terminal::new(cols, rows, history_lines)?;
        terminal.set_scrollback_limits(history_bytes, history_lines)?;
        terminals.push((terminal, RenderBridge::new()?));
    }

    if kind == "wire" {
        let (terminal, bridge) = &mut terminals[0];
        let mut packet = Vec::new();
        let mut offset = 0u64;
        let mut out = io::BufWriter::new(io::stdout().lock());
        for tick in ticks {
            terminal.write(tick);
            let mut frame = bridge.capture(terminal)?;
            frame.encode(&mut packet)?;
            let mut pixels = Vec::new();
            while frame.uploads.remaining() != 0 {
                assert!(frame.uploads.read(
                    terminal,
                    &mut pixels,
                    terax_vt::frame::PTY_CHUNK_BYTES
                )?);
                packet.extend_from_slice(&pixels);
            }
            for chunk in terax_vt::frame::pty_chunks(&packet) {
                let mut response = wire::ResponseBuilder::new();
                response
                    .push_native_with(1, chunk.len(), |body, room| {
                        let len = chunk.len().min(room);
                        body.extend_from_slice(&chunk[..len]);
                        Some((offset, len))
                    })
                    .ok_or("no frame room")?;
                let response = response.into_body();
                out.write_all(&(response.len() as u32).to_le_bytes())?;
                out.write_all(&response)?;
                offset += chunk.len() as u64;
            }
        }
        return Ok(());
    }

    if kind == "snapshot" {
        let (terminal, bridge) = &mut terminals[0];
        let stdout = io::stdout().lock();
        let mut out = io::BufWriter::new(stdout);
        for tick in ticks {
            if !tick.is_empty() {
                terminal.write(tick);
            }
            let frame = bridge.capture(terminal)?;
            let glyphs: Vec<u32> = frame
                .glyphs
                .iter()
                .enumerate()
                .flat_map(|(index, glyph)| {
                    [index as u32 + 1, glyph.style, glyph.codepoints.len() as u32]
                        .into_iter()
                        .chain(glyph.codepoints.iter().copied())
                })
                .collect();
            let links: Vec<_> = frame
                .link_ids
                .iter()
                .enumerate()
                .filter_map(|(index, &id)| {
                    let link = frame.links.get(id.checked_sub(1)? as usize)?;
                    Some((index, String::from_utf8_lossy(link)))
                })
                .collect();
            let snapshot = json!({
                "cols": frame.cols,
                "rows": frame.rows,
                "words": frame.records.as_flattened(),
                "epoch": frame.epoch,
                "glyphs": glyphs,
                "dirtyRows": frame.damaged_rows,
                "fullDamage": frame.full_damage,
                "blinkingCells": frame.blinking_cells,
                "cursor": [u32::from(frame.cursor.col), u32::from(frame.cursor.row),
                           u32::from(frame.cursor.visible), u32::from(frame.cursor.blinking),
                           u32::from(frame.cursor.style)],
                "wrapped": frame.row_metadata.iter().map(|row| row.wrapped).collect::<Vec<_>>(),
                "links": links,
            });
            serde_json::to_writer(&mut out, &snapshot)?;
            writeln!(out)?;
        }
        return Ok(());
    }

    if kind == "history" {
        let mut retained_rows = Vec::new();
        for (terminal, bridge) in &mut terminals {
            for tick in &ticks {
                terminal.write(tick);
            }
            black_box(bridge.capture(terminal)?);
            retained_rows.push(terminal.scrollback_rows()?);
        }
        println!(
            "{}",
            json!({
                "rssBytes": rss_bytes()? as i64 - baseline as i64,
                "retainedRows": retained_rows,
            })
        );
        return Ok(());
    }

    let mut packet = Vec::new();
    let encode = kind != "bridge";
    let echo = kind == "echo";
    let (warmup_ticks, measured_ticks) = ticks.split_at(warmup);
    let mut process_ticks = |ticks: &[&[u8]]| -> Result<_, Box<dyn Error>> {
        let mut latencies = Vec::with_capacity(if echo { count * ticks.len() } else { 0 });
        let mut frame_times = Vec::with_capacity(if echo { 0 } else { ticks.len() });
        let mut input_bytes = 0;
        let mut wire_bytes = 0;
        let cpu_start = cpu_us()?;
        for tick in ticks {
            let (reset, input) = tick.split_at(usize::from(echo));
            let tick_start = (!echo).then(Instant::now);
            for (terminal, bridge) in &mut terminals {
                if echo {
                    terminal.write(reset);
                }
                let echo_start = echo.then(Instant::now);
                if !input.is_empty() {
                    terminal.write(input);
                }
                let frame = bridge.capture(terminal)?;
                if encode {
                    frame.encode(&mut packet)?;
                    black_box(packet.as_slice());
                    wire_bytes += packet.len();
                } else {
                    black_box(frame);
                }
                if let Some(start) = echo_start {
                    latencies.push(start.elapsed().as_secs_f64() * 1_000_000.0);
                }
            }
            if let Some(start) = tick_start {
                frame_times.push(start.elapsed().as_secs_f64() * 1_000_000.0);
            }
            input_bytes += input.len() * count;
        }
        Ok((
            cpu_us()? - cpu_start,
            input_bytes,
            wire_bytes,
            latencies,
            frame_times,
        ))
    };

    process_ticks(warmup_ticks)?;
    let (cpu_us, input_bytes, wire_bytes, latencies, frame_times) = process_ticks(measured_ticks)?;
    println!(
        "{}",
        json!({
            "cpuUs": cpu_us,
            "inputBytes": input_bytes,
            "wireBytes": wire_bytes,
            "latencies": latencies,
            "frameTimes": frame_times,
        })
    );
    Ok(())
}
