use super::*;
use icu_normalizer::DecomposingNormalizer;
use icu_properties::{
    props::{GeneralCategory, GeneralCategoryGroup},
    CodePointMapData,
};

const LIMIT: usize = 50;

#[derive(Default, Serialize, Type)]
pub struct FoundSearch {
    pub sessions: Vec<FoundSession>,
    pub total: usize,
}

fn fold(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    let category = CodePointMapData::<GeneralCategory>::new();
    let mut result = String::new();
    for c in DecomposingNormalizer::new_nfd()
        .normalize_iter(value.chars())
        .flat_map(char::to_lowercase)
    {
        if GeneralCategoryGroup::Mark.contains(category.get(c)) {
            continue;
        }
        match c {
            'ł' => result.push('l'),
            'ø' => result.push('o'),
            'ß' => result.push_str("ss"),
            'ς' => result.push('σ'),
            _ => result.push(c),
        }
    }
    result
}

// The discovery thread builds this from eligible metadata before pagination.
// No prompt, transcript, query, result history or disk cache.
#[derive(Default)]
pub(super) struct Index(Vec<(FoundSession, String)>);

impl Index {
    pub fn build(scan: &Scan) -> Self {
        Self(
            scan.rows
                .values()
                .filter(|r| r.eligible())
                .map(|r| {
                    let project = Path::new(r.project_root.as_deref().unwrap_or_default())
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default();
                    let text = fold(
                        &[
                            r.name.as_deref().unwrap_or_default(),
                            project,
                            r.branch.as_deref().unwrap_or_default(),
                        ]
                        .join("\n"),
                    );
                    (r.clone(), text)
                })
                .collect(),
        )
    }

    pub fn same_terms(&self, other: &Self) -> bool {
        self.0.len() == other.0.len()
            && self.0.iter().zip(&other.0).all(|((a, x), (b, y))| {
                // Off-page saved hits come only from the search reply,
                // including their casing and position in the newest 50.
                if a.presence == FoundPresence::Saved {
                    return a == b;
                }
                a.key == b.key
                    && x == y
                    && a.project_root == b.project_root
                    && a.action == b.action
                    && a.unavailable == b.unavailable
                    && a.presence == b.presence
            })
    }

    pub fn get(&self, key: &str) -> Option<&FoundSession> {
        let i = self
            .0
            .binary_search_by(|(r, _)| r.key.as_str().cmp(key))
            .ok()?;
        Some(&self.0[i].0)
    }

    pub fn find(&self, query: &str, cancelled: impl Fn() -> bool) -> Option<FoundSearch> {
        let normalized = fold(query);
        let words: Vec<_> = normalized.split_whitespace().collect();
        if words.is_empty() {
            return Some(FoundSearch::default());
        }
        let mut hits = Vec::new();
        for (row, text) in &self.0 {
            if cancelled() {
                return None;
            }
            if words.iter().all(|word| text.contains(word)) {
                hits.push(row);
            }
        }
        let total = hits.len();
        let newest = |a: &&FoundSession, b: &&FoundSession| {
            b.last_active_at
                .cmp(&a.last_active_at)
                .then_with(|| a.key.cmp(&b.key))
        };
        if total > LIMIT {
            hits.select_nth_unstable_by(LIMIT, newest);
            hits.truncate(LIMIT);
        }
        hits.sort_unstable_by(newest);
        (!cancelled()).then(|| FoundSearch {
            total,
            sessions: hits.into_iter().cloned().collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Scan {
        let home = tempfile::tempdir().unwrap();
        let repo = home.path().join("Café");
        fs::create_dir_all(repo.join(".git")).unwrap();
        let project = Project::new(home.path()).unwrap();
        let mut scan = Scan::default();
        for n in 0..1000 {
            let id = format!("{n:08x}-3333-4444-aaaa-111111111111");
            let mut r = project.row("codex", &id, repo.to_str().unwrap()).unwrap();
            r.name = Some(format!("Résumé of review {n}"));
            r.branch = Some("fix/Łódź".into());
            r.last_active_at = n;
            scan.rows.insert(r.key.clone(), r);
        }
        scan
    }

    #[test]
    fn history_ignores_pages_accents_and_word_order_but_never_searches_other_fields() {
        let mut scan = fixture();
        scan.rows.values_mut().next_back().unwrap().unanswered = true;
        let index = Index::build(&scan);
        let search = |q| index.find(q, || false).unwrap();
        let hits = search("LODZ    cafe REsume");
        assert_eq!(hits.total, 999);
        assert_eq!(hits.sessions.len(), 50);
        assert_eq!(hits.sessions[0].last_active_at, 998);
        assert_eq!(hits.sessions[49].last_active_at, 949);
        assert_eq!(search("997 ŁÓDŹ CAFE\u{301}").total, 1);
        assert_eq!(search("3333-4444").total, 0);
        assert_eq!(search("codex").total, 0);
        assert_eq!(search("   ").total, 0);
        let row = scan.rows.values_mut().next().unwrap();
        row.last_active_at = 2000;
        let updated = Index::build(&scan);
        assert!(!index.same_terms(&updated));
        assert_eq!(
            updated.find("resume", || false).unwrap().sessions[0].last_active_at,
            2000
        );
        let page = scan.clone().snapshot(String::new(), PAGE, MONTH * 2);
        assert!(page.sessions.is_empty());
        // One put away is always sent and takes nothing from the page.
        let key = scan.rows.keys().next().unwrap().clone();
        let hidden = BTreeMap::from([(key.clone(), 1.0)]);
        let none = BTreeMap::new();
        let page = scan.page(String::new(), PAGE, &none, &hidden, MONTH * 2);
        assert_eq!(page.sessions.len(), 1);
        assert_eq!(page.sessions[0].key, key);
        assert_eq!(
            page.chats_more + page.projects.iter().map(|p| p.more).sum::<u32>(),
            998
        );
        let checks = std::cell::Cell::new(0);
        assert!(index
            .find("resume", || {
                checks.set(checks.get() + 1);
                checks.get() > 10
            })
            .is_none());
        assert_eq!(checks.get(), 11);
    }

    #[test]
    #[ignore = "release timing with synthetic metadata"]
    fn measure_history_search() {
        let scan = fixture();
        let index = Index::build(&scan);
        let mut times = Vec::new();
        for _ in 0..200 {
            let start = std::time::Instant::now();
            let hits = index.find("LODZ café RESUME", || false).unwrap();
            assert_eq!(hits.total, 1000);
            std::hint::black_box(serde_json::to_vec(&hits).unwrap());
            times.push(start.elapsed());
        }
        times.sort();
        println!(
            "1000 rows, 50 hits including JSON median {:?}, p95 {:?}, max {:?}",
            times[100], times[189], times[199]
        );
    }
}
