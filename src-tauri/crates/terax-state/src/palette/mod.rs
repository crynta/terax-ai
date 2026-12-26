pub mod history;
mod ranking;

pub use ranking::{path_parts, PathParts, PathSegment};

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use specta::Type;

use self::history::HistorySnapshot;
use self::ranking::{boost_recent, rank_commands, rank_themes, recent_to_hits};

const FILE_RESULT_LIMIT: usize = 50;
const RECENT_DISPLAY_LIMIT: usize = 12;
const CONTENT_SEARCH_MIN_QUERY: usize = 2;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PaletteBase {
    #[default]
    Commands,
    Files,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, Type)]
#[serde(rename_all = "snake_case")]
pub enum PalettePage {
    #[default]
    Root,
    Themes,
}

#[derive(Debug, Default, Deserialize, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct PaletteQuery {
    pub query: String,
    #[serde(default)]
    pub base: PaletteBase,
    #[serde(default)]
    pub page: PalettePage,
    /// Actions, including space and tab navigation, in catalogue order.
    #[serde(default)]
    pub commands: Vec<PaletteCommand>,
    #[serde(default)]
    pub themes: Vec<PaletteTheme>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, Type)]
pub struct PaletteCommand {
    /// Action IDs share one namespace across all command groups.
    pub id: String,
    pub title: String,
    pub group: String,
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, Type)]
pub struct PaletteTheme {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct FileTarget {
    pub query: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct PaletteFileHit {
    pub path: String,
    pub rel: String,
    pub name: String,
    pub score: u32,
    /// Matched scalar offsets in the relative path.
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Type)]
pub struct PaletteContentHit {
    pub path: String,
    pub rel: String,
    pub line: u64,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PalettePlan {
    Commands { term: String },
    Themes { term: String },
    Files { target: FileTarget, lookup: bool },
    Content { term: String, lookup: bool },
    History { term: String },
    Help,
}

pub struct PaletteSources<'a> {
    pub root: Option<&'a str>,
    pub workspace: &'a str,
    pub history: &'a HistorySnapshot,
    pub files: Vec<PaletteFileHit>,
    pub content: Vec<PaletteContentHit>,
    pub shell_history: Vec<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum PaletteRows {
    Commands {
        rows: Vec<String>,
    },
    Themes {
        rows: Vec<String>,
    },
    Files {
        target: FileTarget,
        rows: Vec<PaletteFileHit>,
    },
    Content {
        rows: Vec<PaletteContentHit>,
    },
    History {
        rows: Vec<String>,
    },
    Help {
        hints: Vec<PaletteHint>,
    },
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
pub struct PaletteHint {
    pub sigil: &'static str,
    pub label: &'static str,
}

impl PaletteQuery {
    pub fn plan(&self, has_root: bool) -> PalettePlan {
        let query = self.query.as_str();
        if self.page == PalettePage::Themes {
            return PalettePlan::Themes {
                term: query.trim().to_lowercase(),
            };
        }
        if let Some(term) = query.strip_prefix('>') {
            return PalettePlan::History {
                term: term.trim().into(),
            };
        }
        if let Some(term) = query.strip_prefix('#') {
            let term = term.trim();
            return PalettePlan::Content {
                term: term.into(),
                lookup: has_root && term.encode_utf16().count() >= CONTENT_SEARCH_MIN_QUERY,
            };
        }
        if query.starts_with('?') {
            return PalettePlan::Help;
        }
        let file_query = match self.base {
            PaletteBase::Files => Some(query),
            PaletteBase::Commands => query.strip_prefix('/'),
        };
        if let Some(query) = file_query {
            let target = ranking::parse_file_target(query);
            return PalettePlan::Files {
                lookup: has_root && !target.query.is_empty(),
                target,
            };
        }
        PalettePlan::Commands {
            term: query.trim().into(),
        }
    }

    pub fn rank(
        self,
        plan: PalettePlan,
        sources: PaletteSources<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<PaletteRows> {
        if cancelled() {
            return None;
        }
        let rows = match plan {
            PalettePlan::Commands { term } => PaletteRows::Commands {
                rows: rank_commands(self.commands, &term, sources.history, cancelled)?,
            },
            PalettePlan::Themes { term } => PaletteRows::Themes {
                rows: rank_themes(self.themes, &term)
                    .into_iter()
                    .map(|theme| theme.id)
                    .collect(),
            },
            PalettePlan::Files { target, .. } => {
                let rows = sources.root.map_or_else(Vec::new, |root| {
                    let recent = sources.history.recent_files(root, sources.workspace);
                    if target.query.is_empty() {
                        recent_to_hits(
                            root,
                            recent,
                            RECENT_DISPLAY_LIMIT,
                            cfg!(windows) && sources.workspace == "local",
                        )
                    } else {
                        let mut rows = sources.files;
                        boost_recent(&mut rows, recent);
                        rows.truncate(FILE_RESULT_LIMIT);
                        rows
                    }
                });
                PaletteRows::Files { target, rows }
            }
            PalettePlan::Content { lookup, .. } => PaletteRows::Content {
                rows: if lookup { sources.content } else { Vec::new() },
            },
            PalettePlan::History { .. } => {
                let mut rows = sources.shell_history;
                let mut seen = HashSet::new();
                rows.retain(|command| seen.insert(command.clone()));
                PaletteRows::History { rows }
            }
            PalettePlan::Help => PaletteRows::Help {
                hints: mode_hints(self.base),
            },
        };
        (!cancelled()).then_some(rows)
    }
}

pub fn mode_hints(base: PaletteBase) -> Vec<PaletteHint> {
    let mut hints = Vec::with_capacity(3);
    if base == PaletteBase::Commands {
        hints.push(PaletteHint {
            sigil: "/",
            label: "Go to file",
        });
    }
    hints.extend([
        PaletteHint {
            sigil: ">",
            label: "Search command history",
        },
        PaletteHint {
            sigil: "#",
            label: "Find text in files",
        },
    ]);
    hints
}

#[cfg(test)]
#[path = "tests/query.rs"]
mod tests;
