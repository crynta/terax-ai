//! Short lists: the person's open pull requests, and what a search finds.

use serde_json::Value;

use super::gh::Variable;
use super::item::{rollup_state, state_of, text};
use super::*;

const MINE: u32 = 50;
const HITS: u32 = 8;
const MAX_WORDS: usize = 200;

const LIST: &str = "query($search:String!,$first:Int!){\
search(type:ISSUE,first:$first,query:$search){nodes{__typename \
...on Issue{number title state stateReason repository{nameWithOwner}} \
...on PullRequest{number title state isDraft headRefName repository{nameWithOwner} \
commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

fn read(node: &Value) -> Option<GithubFound> {
    Some(GithubFound {
        number: node["number"].as_u64()?.try_into().ok()?,
        title: text(&node["title"]),
        state: state_of(node),
        branch: node["headRefName"].as_str().map(str::to_owned),
        checks: rollup_state(&node["commits"]["nodes"][0]["commit"]["statusCheckRollup"]["state"]),
    })
}

impl Github {
    fn list(
        &self,
        repo: &GithubRepo,
        kind: &str,
        search: &str,
        first: u32,
    ) -> Result<Vec<GithubFound>> {
        self.admit(repo)?;
        let name = format!("{}/{}", repo.owner, repo.name);
        let ticket = self.ask(kind);
        let answer = self.query(
            &repo.host,
            LIST,
            &[
                ("search", Variable::Text(&format!("repo:{name} {search}"))),
                ("first", Variable::Number(first)),
            ],
            Some(&ticket),
        )?;
        Ok(answer["search"]["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            // Words may name another repository. A number means nothing there.
            .filter(|node| {
                node["repository"]["nameWithOwner"]
                    .as_str()
                    .is_some_and(|found| found.eq_ignore_ascii_case(&name))
            })
            .filter_map(read)
            .collect())
    }

    /// The person's own open pull requests, newest first.
    pub fn mine(&self, repo: &GithubRepo) -> Result<Vec<GithubFound>> {
        let kind = format!("mine {}/{}", repo.owner, repo.name);
        self.list(
            repo,
            &kind,
            "is:pr is:open author:@me sort:created-desc",
            MINE,
        )
    }

    pub fn search(&self, repo: &GithubRepo, words: &str) -> Result<Vec<GithubFound>> {
        let words: String = words
            .chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_WORDS)
            .collect();
        if words.trim().is_empty() {
            return Ok(Vec::new());
        }
        self.list(repo, "search", words.trim(), HITS)
    }
}
