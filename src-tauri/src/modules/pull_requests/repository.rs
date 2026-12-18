use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

use crate::modules::git::refs::is_plausible_ref_name;

use super::process::Cli;
use super::types::{
    PullRequestError, PullRequestErrorKind as Error, PullRequestRepository as Repository,
    PullRequestStatus as Status, Result,
};

#[derive(Deserialize)]
struct Auth {
    hosts: BTreeMap<String, Vec<Account>>,
}

#[derive(Deserialize)]
struct Account {
    active: bool,
    state: String,
    login: String,
    #[serde(rename = "tokenSource")]
    token_source: Option<String>,
    #[serde(default)]
    refreshable: bool,
    #[serde(rename = "expiresAt")]
    expires_at: Option<String>,
}

impl Account {
    fn uses_environment(&self) -> bool {
        matches!(
            self.token_source.as_deref(),
            Some("GH_TOKEN" | "GITHUB_TOKEN" | "GH_ENTERPRISE_TOKEN" | "GITHUB_ENTERPRISE_TOKEN")
        )
    }

    fn needs_refresh(&self, now: OffsetDateTime) -> bool {
        // gh can rotate its shared credential ten minutes early. Keep the whole
        // request outside that window so even a hard cancellation is safe.
        self.refreshable
            && self
                .expires_at
                .as_deref()
                .and_then(|s| OffsetDateTime::parse(s, &Rfc3339).ok())
                .is_none_or(|expiry| expiry <= now + time::Duration::minutes(11))
    }
}

pub(super) struct RepositorySet {
    pub base: Repository,
    pub login: String,
    remotes: Vec<(String, Repository)>,
    conflicts: HashSet<String>,
}

impl Repository {
    pub(super) fn slug(&self) -> String {
        format!("{}/{}/{}", self.host, self.owner, self.name)
    }

    fn from_remote(raw: &str) -> Option<Self> {
        let (host, path) = if raw.contains("://") {
            let url = tauri::Url::parse(raw).ok()?;
            if !matches!(url.scheme(), "https" | "http" | "ssh" | "git")
                || !(url.username().is_empty()
                    || (url.scheme() == "ssh" && url.username() == "git"))
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return None;
            }
            let mut host = url.host_str()?.to_ascii_lowercase();
            if matches!(url.scheme(), "http" | "https") {
                if let Some(port) = url.port() {
                    host.push_str(&format!(":{port}"));
                }
            }
            (host, url.path().strip_prefix('/')?.to_owned())
        } else {
            let (host, path) = raw.strip_prefix("git@").unwrap_or(raw).split_once(':')?;
            (host.to_ascii_lowercase(), path.to_owned())
        };
        let host = match host.as_str() {
            "ssh.github.com" | "www.github.com" => "github.com".into(),
            _ => host,
        };
        let path = path.trim_end_matches('/').to_ascii_lowercase();
        let (owner, name) = path.strip_suffix(".git").unwrap_or(&path).split_once('/')?;
        let valid = |s: &str| {
            !matches!(s, "" | "." | "..")
                && !s.starts_with('-')
                && s.len() <= 255
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
        };
        if !valid(owner) || !valid(name) || !valid(host.split(':').next()?) {
            return None;
        }
        Some(Self {
            host,
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    fn github_host(&self, auth: &Auth) -> bool {
        self.host == "github.com"
            || self.host.ends_with(".ghe.com")
            || self.host.starts_with("github.")
            || auth.hosts.contains_key(&self.host)
    }
}

// Exclude private rewrite targets before Git writes any config keys. Git
// can negate its value filter but not its key filter. Of the targets with
// userinfo, only git@ and ssh://git@ are public SSH addresses.
fn private_rewrites() -> String {
    // All lengths except those of "git" and "ssh://git", then names of
    // either length differing in at least one position.
    let mut names = vec![String::from(".{0,2}|.{4,8}|.{10,}")];
    for public in ["git", "ssh://git"] {
        for (i, c) in public.char_indices() {
            let rest = public.len() - i - 1;
            names.push(format!("{}[^{c}].{{{rest}}}", &public[..i]));
        }
    }
    format!(
        r"^url\.(.*[?#]|.*@.*@|({})@).*\.insteadof$",
        names.join("|")
    )
}

fn shadowed(cli: &Cli<'_>, keys: &str, url: &str, winner: &str) -> Result<bool> {
    // A private rule can only win if its prefix extends or ties the best
    // public one. Match all those prefixes in one query, e.g. ^x(y(z)?)?$.
    // Bound the expression even for malformed or unusually long URLs.
    if url.len() > 1024 {
        return Err(Error::TooLarge.into());
    }
    let rest = &url[winner.len()..];
    let mut pattern = format!("^{}", regex::escape(winner));
    for c in rest.chars() {
        pattern.push('(');
        pattern.push_str(&regex::escape(&c.to_string()));
    }
    pattern.push_str(&")?".repeat(rest.chars().count()));
    pattern.push('$');
    cli.has_config(keys, &pattern)
}

fn remote_urls(cli: &Cli<'_>) -> Result<Vec<(String, Option<Repository>)>> {
    let config = cli.git(&[
        "config",
        "--null",
        "--get-regexp",
        r"^(remote\..*\.url|url\.(git@|ssh://git@)?[^@?#]*\.insteadof)$",
        r"^(git@|ssh://git@)?[^@?#]*$",
    ])?;
    // Git rejects a bare "url" key. Don't silently fall through to a
    // second URL when the fetch configuration itself is invalid.
    let entries = config
        .split_terminator('\0')
        .map(|entry| entry.split_once('\n').ok_or(Error::Git));
    // Git groups rules by target even across includes. The first target
    // in the config wins if two groups have the same longest prefix.
    let mut order = BTreeMap::new();
    let mut rewrites = Vec::new();
    for entry in entries.clone() {
        let (key, prefix) = entry?;
        if let Some(base) = key
            .strip_prefix("url.")
            .and_then(|k| k.strip_suffix(".insteadof"))
        {
            let first = *order.entry(base).or_insert(rewrites.len());
            rewrites.push((prefix, base, first));
        }
    }
    let private = private_rewrites();
    let has_private = cli.has_config(&private, r"^(git@|ssh://git@)?[^@?#]*$")?;
    let mut urls = Vec::new();
    for entry in entries {
        let (key, url) = entry?;
        let Some(remote) = key
            .strip_prefix("remote.")
            .and_then(|k| k.strip_suffix(".url"))
        else {
            continue;
        };
        // Git applies the longest matching insteadOf prefix once.
        let (prefix, base, _) = rewrites
            .iter()
            .filter(|(prefix, ..)| url.starts_with(prefix))
            .max_by_key(|(prefix, _, first)| (prefix.len(), std::cmp::Reverse(*first)))
            .copied()
            .unwrap_or(("", "", 0));
        let mut repo = Repository::from_remote(&format!("{base}{}", &url[prefix.len()..]));
        if repo.is_some() && has_private && shadowed(cli, &private, url, prefix)? {
            repo = None;
        }
        urls.push((remote.to_owned(), repo));
    }

    // Only the name may cross the process boundary for a private URL.
    let filtered = cli.git(&[
        "config",
        "--null",
        "--name-only",
        "--get-regexp",
        r"^remote\..*\.url$",
        r"!^(git@|ssh://git@)?[^@?#]*$",
    ])?;
    for key in filtered.split_terminator('\0') {
        if let Some(name) = key
            .strip_prefix("remote.")
            .and_then(|k| k.strip_suffix(".url"))
        {
            urls.push((name.to_owned(), None));
        }
    }
    Ok(urls)
}

fn conflicting_urls() -> PullRequestError {
    PullRequestError {
        message: "Check the conflicting fetch URLs on the remote.",
        ..Error::UpstreamChanged.into()
    }
}

impl RepositorySet {
    pub fn resolve(cli: &Cli<'_>, selected: Option<&Repository>) -> Result<Self> {
        let urls = remote_urls(cli)?;
        let mut conflicts = HashSet::new();
        let mut seen = BTreeMap::new();
        for (name, repo) in &urls {
            if seen.insert(name, repo).is_some_and(|prev| prev != repo) {
                conflicts.insert(name.clone());
            }
        }
        let mut remotes: Vec<_> = urls
            .into_iter()
            .filter_map(|(name, repo)| {
                if conflicts.contains(&name) {
                    return None;
                }
                Some((name, repo?))
            })
            .collect();
        if remotes.is_empty() && !conflicts.is_empty() {
            return Err(conflicting_urls());
        }
        if remotes.is_empty() {
            return Err(Error::NoGithubRemote.into());
        }

        let host = &remotes[0].1.host;
        let mut args = vec![
            "auth",
            "status",
            "--no-refresh",
            "--jq",
            "{hosts: (.hosts | with_entries(.value |= map({active, state, tokenSource, login: (.login // \"\"), refreshable: (.refreshable // false), expiresAt: .tokenExpiresAt})))}",
        ];
        if remotes.iter().all(|(_, repo)| &repo.host == host) {
            args.extend(["--hostname", host]);
        }
        let auth: Auth = cli.json(&args, "hosts")?;
        remotes.retain(|(_, repo)| repo.github_host(&auth));
        let mut seen = HashSet::new();
        let choices: Vec<_> = remotes
            .iter()
            .map(|(_, repo)| repo)
            .filter(|repo| seen.insert(*repo))
            .cloned()
            .collect();
        let base = match (selected, choices.as_slice()) {
            (_, []) => return Err(Error::NoGithubRemote.into()),
            (None, [repo]) => repo,
            (Some(repo), _) if choices.contains(repo) => repo,
            _ => {
                return Err(PullRequestError {
                    choices,
                    ..Error::ChooseRepository.into()
                })
            }
        };
        let accounts = auth.hosts.get(&base.host).ok_or(Error::SignedOut)?;
        let account = accounts.iter().find(|a| a.active).ok_or(Error::SignedOut)?;
        // Another terminal can switch accounts between gh processes, except
        // when an environment variable pins the account for this host.
        let pinned = account.uses_environment();
        let now = OffsetDateTime::now_utc();
        match account.state.as_str() {
            "success"
                if accounts
                    .iter()
                    .any(|a| (a.active || !pinned) && a.needs_refresh(now)) =>
            {
                return Err(Error::RefreshRequired.into())
            }
            "success" if !account.login.is_empty() => (),
            "timeout" => return Err(Error::TimedOut.into()),
            "error" | "refresh_expired" => return Err(Error::SignedOut.into()),
            _ => return Err(Error::InvalidJson.into()),
        }
        Ok(Self {
            base: base.clone(),
            login: account.login.clone(),
            remotes,
            conflicts,
        })
    }

    pub fn status(result: Result<Self>) -> Result<Status> {
        match result {
            Ok(set) => Ok(Status::Ready {
                repository: set.base,
            }),
            Err(e) => Ok(match e.kind {
                Error::Missing => Status::Missing,
                Error::TooOld => Status::TooOld,
                Error::SignedOut => Status::SignedOut,
                Error::RefreshRequired => Status::RefreshRequired,
                Error::NoGithubRemote => Status::NoGithubRemote,
                Error::ChooseRepository => Status::ChooseRepository { choices: e.choices },
                _ => return Err(e),
            }),
        }
    }

    pub fn head(&self, remote: &str) -> Result<&Repository> {
        if self.conflicts.contains(remote) {
            return Err(conflicting_urls());
        }
        let (_, head) = self
            .remotes
            .iter()
            .find(|(name, _)| name == remote)
            .ok_or(Error::NoGithubRemote)?;
        if head.host != self.base.host {
            return Err(Error::WrongHost.into());
        }
        Ok(head)
    }
}

#[derive(PartialEq)]
pub(super) struct Branch {
    pub name: String,
    pub commit: String,
    pub remote: String,
    pub remote_branch: String,
    pub tracking_ref: String,
}

pub(super) fn branches(cli: &Cli<'_>, names: &[String]) -> Result<Vec<Branch>> {
    let patterns: Vec<_> = names
        .iter()
        .map(|name| format!("refs/heads/{name}"))
        .collect();
    let mut args = vec![
        "for-each-ref",
        "--format=%(refname:strip=2)%00%(objectname)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(upstream)",
    ];
    args.extend(patterns.iter().map(String::as_str));
    let refs = cli.git(&args)?;
    refs.lines()
        .map(|line| {
            let mut fields = line.split('\0');
            let mut next = || fields.next().ok_or(Error::Git);
            let name = next()?.to_owned();
            let commit = next()?.to_owned();
            let remote = next()?.to_owned();
            let remote_branch = next()?
                .strip_prefix("refs/heads/")
                .unwrap_or_default()
                .to_owned();
            let tracking_ref = next()?.to_owned();
            Ok(Branch {
                name,
                commit,
                remote,
                remote_branch,
                tracking_ref,
            })
        })
        .collect()
}

impl Branch {
    pub fn current(cli: &Cli<'_>) -> Result<Option<Self>> {
        let head = cli.git(&["symbolic-ref", "--quiet", "HEAD"])?;
        let name = head
            .trim_end_matches(['\r', '\n'])
            .strip_prefix("refs/heads/")
            .ok_or(Error::DetachedHead)?;
        if !is_plausible_ref_name(name) {
            return Err(Error::InvalidInput.into());
        }
        Ok(branches(cli, &[name.to_owned()])?
            .into_iter()
            .find(|b| b.name == name))
    }

    pub fn tracked(&self) -> bool {
        !self.remote.is_empty()
            && self.remote != "."
            && is_plausible_ref_name(&self.remote_branch)
            && self.tracking_ref.starts_with("refs/")
    }

    pub fn upstream_matches(&self, cli: &Cli<'_>) -> Result<bool> {
        let upstream = cli.git(&[
            "for-each-ref",
            "--format=%(refname)%00%(objectname)",
            &self.tracking_ref,
        ])?;
        let Some((_, oid)) = upstream
            .lines()
            .filter_map(|s| s.split_once('\0'))
            .find(|(name, _)| *name == self.tracking_ref)
        else {
            return Ok(false);
        };
        if oid == self.commit {
            return Ok(true);
        }
        let range = format!("{oid}..{}", self.commit);
        if cli
            .git(&["rev-list", "--max-count=1", &range, "--"])?
            .is_empty()
        {
            return Err(Error::UpstreamChanged.into());
        }
        Ok(false)
    }
}
