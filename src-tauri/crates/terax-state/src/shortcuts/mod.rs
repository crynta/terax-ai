use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Type)]
pub enum ShortcutId {
    #[serde(rename = "terminal.clear")]
    TerminalClear,
    #[serde(rename = "commandPalette.open")]
    CommandPaletteOpen,
    #[serde(rename = "commandPalette.files")]
    CommandPaletteFiles,
    #[serde(rename = "commandPalette.content")]
    CommandPaletteContent,
    #[serde(rename = "settings.open")]
    SettingsOpen,
    #[serde(rename = "tab.new")]
    TabNew,
    #[serde(rename = "tab.newBlock")]
    TabNewBlock,
    #[serde(rename = "tab.newPrivate")]
    TabNewPrivate,
    #[serde(rename = "tab.newPreview")]
    TabNewPreview,
    #[serde(rename = "tab.newEditor")]
    TabNewEditor,
    #[serde(rename = "tab.close")]
    TabClose,
    #[serde(rename = "pane.splitRight")]
    PaneSplitRight,
    #[serde(rename = "pane.splitDown")]
    PaneSplitDown,
    #[serde(rename = "pane.focusNext")]
    PaneFocusNext,
    #[serde(rename = "pane.focusPrev")]
    PaneFocusPrev,
    #[serde(rename = "pane.swapLeft")]
    PaneSwapLeft,
    #[serde(rename = "pane.swapRight")]
    PaneSwapRight,
    #[serde(rename = "pane.swapUp")]
    PaneSwapUp,
    #[serde(rename = "pane.swapDown")]
    PaneSwapDown,
    #[serde(rename = "pane.source")]
    PaneSource,
    #[serde(rename = "voice.toggle")]
    VoiceToggle,
    #[serde(rename = "agents.focus")]
    AgentsFocus,
    #[serde(rename = "review.toggle")]
    ReviewToggle,
    #[serde(rename = "terminal.toggleInput")]
    TerminalToggleInput,
    #[serde(rename = "blocks.prev")]
    BlocksPrev,
    #[serde(rename = "blocks.next")]
    BlocksNext,
    #[serde(rename = "tab.next")]
    TabNext,
    #[serde(rename = "tab.prev")]
    TabPrev,
    #[serde(rename = "tab.selectByIndex")]
    TabSelectByIndex,
    #[serde(rename = "space.next")]
    SpaceNext,
    #[serde(rename = "space.prev")]
    SpacePrev,
    #[serde(rename = "space.overview")]
    SpaceOverview,
    #[serde(rename = "explorer.search")]
    ExplorerSearch,
    #[serde(rename = "search.focus")]
    SearchFocus,
    #[serde(rename = "ai.toggle")]
    AiToggle,
    #[serde(rename = "ai.toggleMini")]
    AiToggleMini,
    #[serde(rename = "ai.askSelection")]
    AiAskSelection,
    #[serde(rename = "agent.focusAttention")]
    AgentFocusAttention,
    #[serde(rename = "sidebar.toggle")]
    SidebarToggle,
    #[serde(rename = "explorer.focus")]
    ExplorerFocus,
    #[serde(rename = "explorer.toggleHidden")]
    ExplorerToggleHidden,
    #[serde(rename = "view.zoomIn")]
    ViewZoomIn,
    #[serde(rename = "view.zoomOut")]
    ViewZoomOut,
    #[serde(rename = "view.zoomReset")]
    ViewZoomReset,
    #[serde(rename = "view.zenMode")]
    ViewZenMode,
    #[serde(rename = "editor.undo")]
    EditorUndo,
    #[serde(rename = "editor.redo")]
    EditorRedo,
    #[serde(rename = "editor.save")]
    EditorSave,
    #[serde(rename = "editor.aiComplete")]
    EditorAiComplete,
    #[serde(rename = "editor.codeComplete")]
    EditorCodeComplete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct KeyBinding {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ctrl: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<bool>,
}

pub type ShortcutBindings = BTreeMap<ShortcutId, Vec<KeyBinding>>;

#[derive(Clone, PartialEq, Eq, Hash)]
struct Chord {
    key: String,
    ctrl: bool,
    shift: bool,
    alt: bool,
    meta: bool,
}

impl From<&KeyBinding> for Chord {
    fn from(binding: &KeyBinding) -> Self {
        Self {
            key: binding.key.to_lowercase(),
            ctrl: binding.ctrl.unwrap_or(false),
            shift: binding.shift.unwrap_or(false),
            alt: binding.alt.unwrap_or(false),
            meta: binding.meta.unwrap_or(false),
        }
    }
}

impl Chord {
    fn can_record(&self, key: &str) -> bool {
        if self.key.is_empty()
            || self.key.chars().any(char::is_control)
            || matches!(
                self.key.as_str(),
                "escape" | "control" | "shift" | "alt" | "altgraph" | "meta" | "dead"
            )
        {
            return false;
        }
        self.ctrl
            || self.alt
            || self.meta
            || (self.shift && self.key != "tab" && key.encode_utf16().count() > 1)
    }

    fn is_numbered_tab(&self, mac: bool) -> bool {
        const DIGITS: &str = "123456789";
        // Shifted tab jumps use the physical digit. Include its US logical keys.
        const SHIFTED_DIGITS: &str = "!@#$%^&*(";
        if self.alt || self.key.len() != 1 {
            return false;
        }
        if mac {
            self.meta && !self.ctrl && !self.shift && DIGITS.contains(&self.key)
        } else {
            !self.meta
                && self.ctrl
                && self.shift
                && (DIGITS.contains(&self.key) || SHIFTED_DIGITS.contains(&self.key))
        }
    }

    fn scope(&self, id: ShortcutId) -> u8 {
        use ShortcutId::*;
        const EDITOR: u8 = 1;
        const TERMINAL_SURFACE: u8 = 2;
        const TERMINAL_CHROME: u8 = 4;
        const OTHER: u8 = 8;
        const ALL: u8 = EDITOR | TERMINAL_SURFACE | TERMINAL_CHROME | OTHER;

        match id {
            EditorUndo | EditorRedo | EditorSave | EditorAiComplete | EditorCodeComplete => EDITOR,
            TerminalClear => TERMINAL_SURFACE,
            TerminalToggleInput | BlocksPrev | BlocksNext | PaneSwapLeft | PaneSwapRight
            | PaneSwapUp | PaneSwapDown => TERMINAL_SURFACE | TERMINAL_CHROME,
            SidebarToggle if !self.shift => ALL & !TERMINAL_SURFACE,
            _ => ALL,
        }
    }

    fn shares_scope(&self, id: ShortcutId, other: ShortcutId) -> bool {
        use ShortcutId::{CommandPaletteOpen, TerminalClear};
        // The global dispatcher runs terminal clear first on the shared Command+K.
        let clear_and_palette = matches!(
            (id, other),
            (TerminalClear, CommandPaletteOpen) | (CommandPaletteOpen, TerminalClear)
        );
        if clear_and_palette
            && self.meta
            && !self.ctrl
            && !self.alt
            && !self.shift
            && self.key == "k"
        {
            return false;
        }
        self.scope(id) & self.scope(other) != 0
    }
}

fn parse_id(key: &str) -> Option<ShortcutId> {
    serde_json::from_value(Value::from(key)).ok()
}

fn parse_binding(raw: &Value) -> Result<KeyBinding, String> {
    let fields = raw.as_object().ok_or("must be a binding object")?;
    for key in ["ctrl", "shift", "alt", "meta"] {
        if fields.get(key).is_some_and(|value| !value.is_boolean()) {
            return Err(format!("{key} must be a boolean"));
        }
    }
    let binding: KeyBinding =
        serde_json::from_value(raw.clone()).map_err(|error| error.to_string())?;
    if !Chord::from(&binding).can_record(&binding.key) {
        return Err("must be a recordable keyboard chord".into());
    }
    Ok(binding)
}

pub fn parse_shortcuts(
    raw: &Value,
    current: &ShortcutBindings,
) -> Result<ShortcutBindings, String> {
    parse_shortcuts_for_platform(raw, current, cfg!(target_os = "macos"))
}

fn parse_shortcuts_for_platform(
    raw: &Value,
    current: &ShortcutBindings,
    mac: bool,
) -> Result<ShortcutBindings, String> {
    let raw = raw
        .as_object()
        .ok_or("must be an object keyed by shortcut action")?;
    let mut shortcuts = ShortcutBindings::new();
    let mut seen = HashMap::<Chord, Vec<(ShortcutId, &str, bool)>>::new();
    for (key, bindings) in raw {
        let id = parse_id(key).ok_or_else(|| format!("{key} is not a shortcut action"))?;
        if id == ShortcutId::TabSelectByIndex {
            return Err(format!("{key} is a fixed shortcut"));
        }
        let items = bindings
            .as_array()
            .ok_or_else(|| format!("{key} must be an array"))?;
        let mut bindings = Vec::with_capacity(items.len());
        let mut existing = HashMap::<Chord, usize>::new();
        for binding in current.get(&id).into_iter().flatten() {
            *existing.entry(Chord::from(binding)).or_default() += 1;
        }
        for (index, item) in items.iter().enumerate() {
            let binding = parse_binding(item).map_err(|error| format!("{key}[{index}] {error}"))?;
            let chord = Chord::from(&binding);
            let remaining = existing.entry(chord.clone()).or_default();
            let unchanged = *remaining > 0;
            *remaining = remaining.saturating_sub(1);
            if !unchanged && chord.is_numbered_tab(mac) {
                return Err(format!("{key}[{index}] conflicts with tab.selectByIndex"));
            }
            let owners = seen.entry(chord.clone()).or_default();
            if let Some((_, owner, _)) = owners
                .iter()
                .find(|(other, _, old)| (!unchanged || !old) && chord.shares_scope(id, *other))
            {
                return Err(format!("{key}[{index}] conflicts with {owner}"));
            }
            owners.push((id, key, unchanged));
            bindings.push(binding);
        }
        shortcuts.insert(id, bindings);
    }
    Ok(shortcuts)
}

pub fn load_shortcuts(raw: &Value) -> ShortcutBindings {
    let Some(raw) = raw.as_object() else {
        return ShortcutBindings::new();
    };
    // Earlier releases accepted overlaps and resolved them by registry order.
    // Keep those choices on read, and enforce collision rules on new edits.
    raw.iter()
        .filter_map(|(key, bindings)| {
            let id = parse_id(key)?;
            let items = bindings.as_array()?;
            let valid: Vec<_> = items
                .iter()
                .filter_map(|raw| KeyBinding::deserialize(raw).ok())
                .collect();
            (items.is_empty() || !valid.is_empty()).then_some((id, valid))
        })
        .collect()
}

#[cfg(test)]
#[path = "tests/validation.rs"]
mod tests;
