use std::cmp::Reverse;
use std::collections::HashSet;

use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization};
use nucleo_matcher::{chars, Config, Matcher, Utf32Str};

use super::history::HistorySnapshot;
use super::{FileTarget, PaletteCommand, PaletteFileHit, PaletteTheme};

pub(super) fn rank_commands(
    mut commands: Vec<PaletteCommand>,
    term: &str,
    history: &HistorySnapshot,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<String>> {
    let mut seen = HashSet::new();
    let mut matcher = (!term.is_empty()).then(|| PaletteMatcher::new(term));
    let mut scored = Vec::new();
    for (index, item) in commands.iter().enumerate() {
        if cancelled() {
            return None;
        }
        if !seen.insert(item.id.as_str()) {
            continue;
        }
        let score = if let Some(matcher) = &mut matcher {
            let Some(score) = matcher.best(
                [item.title.as_str(), item.group.as_str()]
                    .into_iter()
                    .chain(item.keywords.iter().map(String::as_str)),
            ) else {
                continue;
            };
            score
        } else {
            0
        };
        scored.push((Reverse((score, history.mru_rank(&item.id))), index));
    }
    if cancelled() {
        return None;
    }
    scored.sort_unstable();
    Some(
        scored
            .into_iter()
            .map(|(_, index)| std::mem::take(&mut commands[index].id))
            .collect(),
    )
}

pub(super) fn rank_themes(themes: Vec<PaletteTheme>, term: &str) -> Vec<PaletteTheme> {
    if term.is_empty() {
        return themes;
    }
    let mut matcher = PaletteMatcher::new(term);
    let mut scored: Vec<_> = themes
        .into_iter()
        .filter_map(|theme| {
            let score = matcher.best([theme.name.as_str(), theme.id.as_str()])?;
            Some((Reverse(score), theme))
        })
        .collect();
    scored.sort_by_key(|(key, _)| *key);
    scored.into_iter().map(|(_, theme)| theme).collect()
}

pub(super) struct PaletteMatcher {
    query: Vec<char>,
    atom: Atom,
    matcher: Matcher,
    target_buf: Vec<char>,
    indices: Vec<u32>,
}

impl PaletteMatcher {
    pub(super) fn new(term: &str) -> Self {
        Self {
            query: chars::graphemes(term).collect(),
            // Palette sigils are handled by plan(). The remaining query is
            // literal, including blanks and Nucleo pattern operators.
            atom: Atom::new(
                term,
                CaseMatching::Ignore,
                Normalization::Never,
                AtomKind::Fuzzy,
                false,
            ),
            matcher: Matcher::new(Config::DEFAULT),
            target_buf: Vec::new(),
            indices: Vec::new(),
        }
    }

    pub(super) fn best<'a>(&mut self, fields: impl IntoIterator<Item = &'a str>) -> Option<u32> {
        fields
            .into_iter()
            .filter_map(|target| self.score(target))
            .max()
    }

    pub(super) fn score(&mut self, target: &str) -> Option<u32> {
        const START_BONUS: u32 = 8;
        const PREFIX_BONUS: u32 = 8;
        const EXACT_BONUS: u32 = 8;

        if self.query.is_empty() {
            return Some(0);
        }
        let target = if target.is_ascii() {
            Utf32Str::Ascii(target.as_bytes())
        } else {
            self.target_buf.clear();
            self.target_buf.extend(chars::graphemes(target));
            Utf32Str::Unicode(&self.target_buf)
        };
        self.indices.clear();
        let fuzzy = self
            .atom
            .indices(target, &mut self.matcher, &mut self.indices)?;
        let mut score = u32::from(fuzzy);
        score += self
            .indices
            .iter()
            .zip(&self.query)
            .filter(|&(&index, &query_ch)| target.get(index) == query_ch)
            .count() as u32;
        if self.indices.first() == Some(&0) {
            score += START_BONUS;
            // A sequence of distinct increasing offsets from 0 through
            // query.len() - 1 matched every character of the prefix.
            if self.indices.last().copied() == Some(self.query.len() as u32 - 1) {
                score += PREFIX_BONUS;
                if target.len() == self.query.len() {
                    score += EXACT_BONUS;
                }
            }
        }
        Some(score)
    }
}

pub(super) fn parse_file_target(term: &str) -> FileTarget {
    let query = term.trim().trim_end_matches(':').trim();
    let (query, line, column) = match position_suffix(query) {
        Some((prefix, last)) => match position_suffix(prefix) {
            Some((path, line)) => (path, Some(line), Some(last)),
            None => (prefix, Some(last), None),
        },
        None => (query, None, None),
    };
    FileTarget {
        query: query.trim().into(),
        line,
        column,
    }
}

fn position_suffix(term: &str) -> Option<(&str, u32)> {
    const MAX_POSITION: u32 = 9_999_999;
    let (path, digits) = term.rsplit_once(':')?;
    if digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || path.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
    {
        return None;
    }
    Some((
        path,
        digits
            .parse::<u32>()
            .unwrap_or(MAX_POSITION)
            .clamp(1, MAX_POSITION),
    ))
}

pub(super) fn boost_recent(hits: &mut [PaletteFileHit], recent: &[String]) {
    if hits.len() < 2 || recent.is_empty() {
        return;
    }
    // All totals have the same denominator (10 * recent.len()).
    let span = recent.len() as u64;
    let best = u64::from(hits.iter().map(|hit| hit.score).max().unwrap_or_default());
    hits.sort_by_cached_key(|hit| {
        let bonus = recent
            .iter()
            .position(|path| path == &hit.path)
            .map_or(0, |rank| best * 3 * (span - rank as u64));
        Reverse(u64::from(hit.score) * 10 * span + bonus)
    });
}

pub(super) fn relative_to(root: &str, path: &str) -> String {
    let root = root.trim_end_matches('/');
    match path
        .strip_prefix(root)
        .and_then(|rest| rest.strip_prefix('/'))
    {
        Some(relative) if !root.is_empty() => relative.to_owned(),
        _ => path.to_owned(),
    }
}

pub(super) fn recent_to_hits(
    root: &str,
    recent: &[String],
    limit: usize,
    windows_paths: bool,
) -> Vec<PaletteFileHit> {
    let normalize = |path: &str| path.replace('\\', "/");
    let normalized_root = windows_paths.then(|| normalize(root));
    let root = normalized_root.as_deref().unwrap_or(root);
    recent
        .iter()
        .take(limit)
        .map(|path| {
            let normalized_path = windows_paths.then(|| normalize(path));
            let rel = relative_to(root, normalized_path.as_deref().unwrap_or(path));
            let name = rel.rsplit('/').next().unwrap_or(&rel).to_owned();
            PaletteFileHit {
                path: path.clone(),
                rel,
                name,
                score: 0,
                indices: Vec::new(),
            }
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
pub struct PathSegment {
    pub text: String,
    pub hit: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub struct PathParts {
    pub dir: Vec<PathSegment>,
    pub name: Vec<PathSegment>,
}

pub fn path_parts(path: &str, indices: &[u32]) -> PathParts {
    let marks: HashSet<_> = indices.iter().copied().collect();
    let slash = path.rfind('/');
    let mut dir: Vec<PathSegment> = Vec::new();
    let mut name: Vec<PathSegment> = Vec::new();
    for (index, (offset, ch)) in path.char_indices().enumerate() {
        let parts = match slash {
            Some(slash) if offset < slash => &mut dir,
            Some(slash) if offset == slash => continue,
            _ => &mut name,
        };
        let hit = marks.contains(&(index as u32));
        if let Some(last) = parts.last_mut().filter(|last| last.hit == hit) {
            last.text.push(ch);
        } else {
            parts.push(PathSegment {
                text: ch.into(),
                hit,
            });
        }
    }
    PathParts { dir, name }
}
