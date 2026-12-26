use super::tracker::Doing;
use super::*;
use crate::modules::git::review_page::{self, PageScope};
use crate::modules::git::testutil::TestRepo;

fn began(key: &str, agent: &str, at: u64) -> Edge {
    Edge::Began {
        key: key.into(),
        who: Seen {
            agent: agent.into(),
            name: None,
            cwd: None,
            leaf: None,
            doing: Doing::Working,
            turn: 1,
        },
        at,
    }
}

fn ended(key: &str, at: u64) -> Edge {
    Edge::Ended {
        key: key.into(),
        at,
    }
}

struct Folders {
    repo: TestRepo,
    turns: Turns,
}

impl Folders {
    fn new() -> Self {
        Self {
            repo: TestRepo::new(),
            turns: Turns::default(),
        }
    }

    fn happen(&self, edges: Vec<Edge>) -> Vec<TurnView> {
        let outcome = self
            .turns
            .write_down(&self.repo.registry, &self.repo.path(), edges)
            .unwrap();
        let mut inner = self.turns.lock();
        let folder = inner.folders.entry(outcome.root).or_default();
        if let Some(book) = outcome.book {
            folder.book = book;
        }
        let topic = inner.topic();
        topic.folders.into_values().next().unwrap().turns
    }
}

#[test]
fn a_turn_runs_then_ends_with_its_files() {
    let at = turn_marks::now_ms();
    let folder = Folders::new();
    let turns = folder.happen(vec![began("a", "claude", at)]);
    assert!(turns[0].running && !turns[0].open_ended);
    folder.repo.write("a.txt", "1\n");
    let turns = folder.happen(vec![ended("a", at + 10)]);
    assert_eq!((turns[0].files, turns[0].running), (1, false));
    assert_eq!(turns[0].ended_at, Some(at + 10));
}

#[test]
fn a_turn_without_changes_is_forgotten() {
    let at = turn_marks::now_ms();
    let folder = Folders::new();
    folder.happen(vec![began("a", "claude", at)]);
    assert!(folder.happen(vec![ended("a", at + 10)]).is_empty());
}

#[test]
fn agents_that_share_a_folder_are_named_on_each_others_turns() {
    let at = turn_marks::now_ms();
    let folder = Folders::new();
    folder.happen(vec![began("a", "claude", at)]);
    folder.happen(vec![began("b", "codex", at + 5)]);
    folder.repo.write("a.txt", "1\n");
    folder.happen(vec![ended("a", at + 10)]);
    folder.repo.write("b.txt", "1\n");
    folder.happen(vec![ended("b", at + 20)]);
    folder.happen(vec![began("a", "claude", at + 30)]);
    folder.repo.write("c.txt", "1\n");
    let turns = folder.happen(vec![ended("a", at + 40)]);
    let others: Vec<&[String]> = turns.iter().map(|t| t.others.as_slice()).collect();
    assert_eq!(
        others,
        [&["Codex".to_string()][..], &["Claude".into()], &[]]
    );
}

#[test]
fn a_turn_cut_short_by_a_restart_is_open_ended() {
    let at = turn_marks::now_ms();
    let folder = Folders::new();
    folder.happen(vec![began("a", "claude", at)]);
    let restarted = Folders {
        repo: folder.repo,
        turns: Turns::default(),
    };
    let turns = restarted.happen(vec![began("b", "codex", at + 10)]);
    assert!(turns[0].open_ended && !turns[1].open_ended);
    // Nobody knows how long it ran, so it is not said to have shared anything.
    assert!(turns[1].others.is_empty());
}

#[test]
fn a_turn_ends_in_the_folder_it_began_in() {
    let mut inner = Inner::default();
    let mut edge = began("a", "claude", 0);
    if let Edge::Began { who, .. } = &mut edge {
        who.cwd = Some("/one".into());
    }
    assert_eq!(inner.file(edge).as_deref(), Some("/one"));
    assert_eq!(inner.file(ended("a", 1)), None);
    assert_eq!(inner.waiting["/one"].len(), 2);
}

#[test]
fn a_folder_is_one_folder_for_its_turns_and_its_review() {
    let folder = Folders::new();
    folder.happen(vec![began("a", "claude", turn_marks::now_ms())]);
    let (registry, root) = (&folder.repo.registry, folder.repo.path());
    let (page, book) = review_page::page(
        registry,
        &root,
        &PageScope::Uncommitted,
        &WorkspaceEnv::Local,
    )
    .unwrap();
    let shown = folder.turns.remember(&page.root, book);
    assert_eq!(shown.working, ["Claude"]);
    assert!(shown.turns[0].running);
    assert_eq!(folder.turns.lock().folders.len(), 1);
    assert_eq!(folder.turns.working(registry, &root), ["Claude"]);
}
