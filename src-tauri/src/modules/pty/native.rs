use serde::Deserialize;

#[cfg_attr(not(feature = "native-vt"), allow(dead_code))]
#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BufferPoint {
    line: u32,
    column: u16,
}

#[cfg_attr(not(feature = "native-vt"), allow(dead_code))]
#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BufferSelection {
    anchor: BufferPoint,
    focus: BufferPoint,
    rectangular: bool,
}

#[cfg_attr(not(feature = "native-vt"), allow(dead_code))]
#[derive(Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SearchDirection {
    Next,
    Previous,
}

#[cfg_attr(not(feature = "native-vt"), allow(dead_code))]
#[derive(Deserialize, specta::Type)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum NativeIntent {
    ScrollBy {
        lines: i32,
    },
    ScrollTo {
        offset: u32,
    },
    Clear,
    Cursor {
        style: String,
        blinking: bool,
    },
    PixelSize {
        width_px: u32,
        height_px: u32,
    },
    Search {
        query: String,
    },
    SearchSelect {
        direction: SearchDirection,
    },
    Selection {
        selection: Option<BufferSelection>,
        seq: u32,
    },
    Text {
        anchor: BufferPoint,
        focus: BufferPoint,
        rectangular: Option<bool>,
    },
    MarkerText {
        start_marker: u32,
        end_marker: Option<u32>,
    },
    Lines {
        first: u32,
        last: u32,
    },
    Tail {
        lines: u32,
    },
    Markers {
        enabled: bool,
    },
    Scrollback {
        lines: u32,
    },
}

#[cfg(feature = "native-vt")]
mod model;

#[cfg(feature = "native-vt")]
pub(super) use model::NativeModel;

#[cfg(feature = "native-vt")]
#[derive(Debug)]
pub(super) enum NativeFailure {
    Request(String),
    Fault(String),
}

#[cfg(feature = "native-vt")]
impl NativeFailure {
    pub(super) fn request(error: &str) -> Self {
        Self::Request(error.into())
    }

    pub(super) fn fault(error: impl std::fmt::Display) -> Self {
        Self::Fault(error.to_string())
    }

    /// A view may refer to a range removed by a resize or scrollback prune.
    pub(super) fn view(error: terax_vt::Error) -> Self {
        if error.is_invalid_value() {
            Self::Request(error.to_string())
        } else {
            Self::fault(error)
        }
    }
}

#[cfg(feature = "native-vt")]
static CLIPBOARD_WRITES: std::sync::Mutex<bool> = std::sync::Mutex::new(true);

#[cfg(feature = "native-vt")]
pub(crate) fn stop_clipboard_writes() {
    *CLIPBOARD_WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = false;
}

#[cfg(feature = "native-vt")]
pub(super) fn write_clipboard(app: &tauri::AppHandle, owner: &str, text: &str) -> bool {
    use tauri::Manager;
    use tauri_plugin_clipboard_manager::Clipboard;

    if text.is_empty() || text.len() > 1024 * 1024 {
        return false;
    }
    let accepting = CLIPBOARD_WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *accepting
        && app.get_webview_window(owner).is_some()
        && app
            .try_state::<Clipboard<tauri::Wry>>()
            .is_some_and(|clipboard| clipboard.write_text(text).is_ok())
}

#[cfg(feature = "native-vt")]
impl From<BufferPoint> for terax_vt::Cell {
    fn from(value: BufferPoint) -> Self {
        Self {
            row: value.line,
            col: value.column,
        }
    }
}
