use std::collections::{BTreeMap, BTreeSet};

use super::{ApplySelection, DiffHunk, HunkSelection, LineKind};

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct HunkPicks {
    // An entry without line indices denotes a whole hunk.
    picks: BTreeMap<String, Option<BTreeSet<usize>>>,
}

impl HunkPicks {
    pub fn toggle_hunk(&mut self, hunk: &DiffHunk) {
        if self.picks.get(&hunk.id) == Some(&None) {
            self.picks.remove(&hunk.id);
        } else {
            self.picks.insert(hunk.id.clone(), None);
        }
    }

    pub fn toggle_line(&mut self, hunk: &DiffHunk, index: usize) {
        if !hunk
            .lines
            .get(index)
            .is_some_and(|line| line.kind != LineKind::Context)
        {
            return;
        }
        let mut lines = match self.picks.remove(&hunk.id) {
            Some(None) => hunk.changed_lines().collect(),
            other => other.flatten().unwrap_or_default(),
        };
        if !lines.remove(&index) {
            lines.insert(index);
        }
        if !lines.is_empty() {
            let partial = lines.len() < hunk.changed_lines().count();
            self.picks.insert(hunk.id.clone(), partial.then_some(lines));
        }
    }

    pub fn all(hunks: &[DiffHunk]) -> Self {
        Self {
            picks: hunks.iter().map(|hunk| (hunk.id.clone(), None)).collect(),
        }
    }

    pub fn prune(&mut self, hunks: &[DiffHunk]) {
        let live: BTreeSet<_> = hunks.iter().map(|h| h.id.as_str()).collect();
        self.picks.retain(|id, _| live.contains(id.as_str()));
    }

    pub fn apply_selection(&self, hunks: &[DiffHunk]) -> Option<ApplySelection> {
        let items: Vec<_> = hunks
            .iter()
            .filter_map(|hunk| {
                let lines = self.picks.get(&hunk.id)?;
                Some(HunkSelection {
                    id: hunk.id.clone(),
                    lines: lines
                        .as_ref()
                        .map(|set| set.iter().map(|&i| i as u32).collect()),
                })
            })
            .collect();
        (!items.is_empty()).then_some(ApplySelection::Hunks { items })
    }

    pub fn counts(&self, hunks: &[DiffHunk]) -> (usize, usize, usize) {
        let mut counts = (0, 0, 0);
        for hunk in hunks {
            let Some(lines) = self.picks.get(&hunk.id) else {
                continue;
            };
            counts.0 += 1;
            for i in hunk
                .changed_lines()
                .filter(|i| lines.as_ref().is_none_or(|set| set.contains(i)))
            {
                match hunk.lines[i].kind {
                    LineKind::Add => counts.1 += 1,
                    LineKind::Remove => counts.2 += 1,
                    LineKind::Context => {}
                }
            }
        }
        counts
    }
}
