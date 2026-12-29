use serde::Serialize;
use specta::Type;
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "lowercase")]
pub enum RemoteWebHost {
    Github,
    Gitlab,
    Bitbucket,
}

#[derive(Debug, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct RemoteWebInfo {
    pub host: RemoteWebHost,
    pub hostname: String,
    pub owner: String,
    pub repo: String,
    pub base_url: String,
}

impl RemoteWebInfo {
    pub fn commit_web_url(&self, sha: &str) -> String {
        let path = match self.host {
            RemoteWebHost::Github => "/commit/",
            RemoteWebHost::Gitlab => "/-/commit/",
            RemoteWebHost::Bitbucket => "/commits/",
        };
        format!("{}{path}{sha}", self.base_url)
    }

    pub fn host_label(&self) -> &'static str {
        match self.host {
            RemoteWebHost::Github => "View on GitHub",
            RemoteWebHost::Gitlab => "View on GitLab",
            RemoteWebHost::Bitbucket => "View on Bitbucket",
        }
    }
}

pub fn parse_remote_web_url(raw: Option<&str>) -> Option<RemoteWebInfo> {
    let raw = raw?.trim();
    let (prefix, remainder) = raw.split_once(':')?;
    let (hostname, path) = if remainder.starts_with("//")
        && matches!(
            prefix.to_ascii_lowercase().as_str(),
            "http" | "https" | "ssh" | "git"
        ) {
        let url = Url::parse(raw).ok()?;
        (url.host_str()?.to_ascii_lowercase(), url.path().to_owned())
    } else {
        if raw.starts_with('/') || raw.contains(['\r', '\n']) {
            return None;
        }
        let (_, address) = raw
            .split_once('@')
            .filter(|(user, address)| !user.is_empty() && address.contains(':'))
            .unwrap_or(("", raw));
        let (hostname, path) = address.split_once(':')?;
        (hostname.to_ascii_lowercase(), path.to_owned())
    };
    let host = match hostname.as_str() {
        "github.com" | "www.github.com" => RemoteWebHost::Github,
        "gitlab.com" | "www.gitlab.com" => RemoteWebHost::Gitlab,
        "bitbucket.org" | "www.bitbucket.org" => RemoteWebHost::Bitbucket,
        _ => return None,
    };

    let path = path.trim_end_matches('/');
    let mut end = path.len();
    if path
        .get(end.saturating_sub(4)..)
        .is_some_and(|suffix| suffix.eq_ignore_ascii_case(".git"))
    {
        end -= 4;
    }
    let mut parts = path[..end].split('/').filter(|part| !part.is_empty());
    let first = parts.next()?;
    let second = parts.next()?;
    let mut owner = first.to_owned();
    let mut repo = second;
    if host == RemoteWebHost::Gitlab {
        for part in parts {
            owner.push('/');
            owner.push_str(repo);
            repo = part;
        }
    }
    let repo = repo.to_owned();
    let base_url = format!("https://{hostname}/{owner}/{repo}");
    Some(RemoteWebInfo {
        host,
        hostname,
        owner,
        repo,
        base_url,
    })
}

#[cfg(test)]
#[path = "tests/remote_web.rs"]
mod tests;
