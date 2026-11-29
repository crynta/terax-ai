#[cfg_attr(not(feature = "native-vt"), allow(dead_code))]
#[derive(Debug, serde::Deserialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NativeInput {
    Key {
        key: u16,
        action: u8,
        mods: u16,
        utf8: Option<String>,
        unshifted_codepoint: Option<u32>,
        fallback: Option<String>,
    },
    Paste {
        text: String,
    },
    Submit {
        text: String,
    },
    Focus {
        focused: bool,
    },
    Arrows {
        up: bool,
        times: u8,
    },
    Mouse {
        button: u8,
        col: u16,
        row: u16,
        release: bool,
        modifiers: u8,
        times: u8,
    },
}

#[cfg(feature = "native-vt")]
use super::native::NativeFailure;

#[cfg(feature = "native-vt")]
pub(super) fn encode(
    input: NativeInput,
    terminal: &mut terax_vt::Terminal,
) -> Result<Vec<u8>, NativeFailure> {
    let mode = |n| terminal.mode(n, false).map_err(NativeFailure::fault);
    let submit = matches!(&input, NativeInput::Submit { .. });
    match input {
        NativeInput::Key {
            key,
            action,
            mods,
            utf8,
            unshifted_codepoint,
            fallback,
        } => {
            if key > 174
                || action > 2
                || unshifted_codepoint.is_some_and(|base| char::from_u32(base).is_none())
                || mods > 63
                || utf8.as_ref().is_some_and(|s| s.len() > 128)
                || fallback.as_ref().is_some_and(|s| s.len() > 128)
            {
                return Err(NativeFailure::request("invalid key event"));
            }
            // vt-1.0.2 inserted Fn between F25 and FnLock in its C key enum.
            let key = u32::from(key) + u32::from(key >= 146);
            let bytes = terminal
                .encode_input_key(
                    key,
                    action.into(),
                    mods,
                    utf8.as_deref().unwrap_or(""),
                    unshifted_codepoint.unwrap_or(0),
                )
                .map_err(NativeFailure::fault)?;
            Ok(if bytes.is_empty() && action != 0 {
                fallback.unwrap_or_default().into_bytes()
            } else {
                bytes
            })
        }
        NativeInput::Paste { text } | NativeInput::Submit { text } => {
            if text.len() > 8 * 1024 * 1024 {
                return Err(NativeFailure::request("paste exceeds 8 MiB"));
            }
            let text = text.replace("\r\n", "\r").replace('\n', "\r");
            let mut bytes = if (!submit || text.contains(['\r', '\x1b'])) && mode(2004)? {
                format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "␛")).into_bytes()
            } else {
                text.into_bytes()
            };
            if submit {
                bytes.push(b'\r');
            }
            Ok(bytes)
        }
        NativeInput::Focus { focused } => Ok(if mode(1004)? {
            if focused {
                b"\x1b[I".to_vec()
            } else {
                b"\x1b[O".to_vec()
            }
        } else {
            Vec::new()
        }),
        NativeInput::Arrows { up, times } => {
            if times > 10 {
                return Err(NativeFailure::request("invalid wheel count"));
            }
            if !terminal.alternate_screen().map_err(NativeFailure::fault)? || !mode(1007)? {
                return Ok(Vec::new());
            }
            Ok([
                27,
                if mode(1)? { b'O' } else { b'[' },
                if up { b'A' } else { b'B' },
            ]
            .repeat(times.into()))
        }
        NativeInput::Mouse {
            button,
            col,
            row,
            release,
            modifiers,
            times,
        } => {
            if !matches!(button,0..=2|32..=35|64..=65)
                || modifiers & !28 != 0
                || times > 10
                || col == 0
                || row == 0
            {
                return Err(NativeFailure::request("invalid mouse report"));
            }
            let x10 = mode(9)?;
            if !(x10 || mode(1000)? || mode(1002)? || mode(1003)?) || (release && x10) {
                return Ok(Vec::new());
            }
            if (32..=35).contains(&button) && !(mode(1003)? || (button != 35 && mode(1002)?)) {
                return Ok(Vec::new());
            }
            let mods = if x10 { 0 } else { modifiers };
            let report = if mode(1006)? {
                format!(
                    "\x1b[<{};{col};{row}{}",
                    button + mods,
                    if release { 'm' } else { 'M' }
                )
                .into_bytes()
            } else {
                let button = (if release { 3 } else { button }) + mods + 32;
                let mut bytes = vec![27, 91, 77, button];
                for value in [col, row] {
                    let code = u32::from(value) + 32;
                    if mode(1005)? {
                        bytes.extend_from_slice(
                            char::from_u32(code.min(2047))
                                .unwrap()
                                .encode_utf8(&mut [0; 4])
                                .as_bytes(),
                        );
                    } else {
                        bytes.push(code.min(255) as u8);
                    }
                }
                bytes
            };
            Ok(report.repeat(times.into()))
        }
    }
}

#[cfg(all(test, feature = "native-vt"))]
#[path = "tests/native_input.rs"]
mod tests;
