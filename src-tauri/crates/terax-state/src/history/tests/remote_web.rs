use super::*;

const GITHUB: &str = "git@github.com:owner/repo.git";
const GITLAB: &str = "git@gitlab.com:group/proj.git";
const BITBUCKET: &str = "https://bitbucket.org/team/app.git";

fn expected_github() -> RemoteWebInfo {
    RemoteWebInfo {
        host: RemoteWebHost::Github,
        hostname: "github.com".into(),
        owner: "owner".into(),
        repo: "repo".into(),
        base_url: "https://github.com/owner/repo".into(),
    }
}

#[test]
fn parses_scp_github_remote() {
    assert_eq!(parse_remote_web_url(Some(GITHUB)), Some(expected_github()));
}

#[test]
fn parses_https_github_remote() {
    assert_eq!(
        parse_remote_web_url(Some("https://github.com/owner/repo.git")),
        Some(expected_github())
    );
}

#[test]
fn recognizes_gitlab_and_bitbucket() {
    assert_eq!(
        parse_remote_web_url(Some(GITLAB)).unwrap().host,
        RemoteWebHost::Gitlab
    );
    assert_eq!(
        parse_remote_web_url(Some(BITBUCKET)).unwrap().host,
        RemoteWebHost::Bitbucket
    );
}

#[test]
fn strips_optional_git_suffix_and_leading_slash() {
    for raw in ["https://github.com/owner/repo", "git@github.com:owner/repo"] {
        assert_eq!(parse_remote_web_url(Some(raw)).unwrap().repo, "repo");
    }
}

#[test]
fn trims_surrounding_whitespace() {
    let info = parse_remote_web_url(Some("  git@github.com:owner/repo.git  ")).unwrap();
    assert_eq!(info.owner, "owner");
}

#[test]
fn lowercases_hostname_and_preserves_owner_and_repo_case() {
    let info = parse_remote_web_url(Some("git@GitHub.com:Owner/Repo.git")).unwrap();
    assert_eq!(info.hostname, "github.com");
    assert_eq!(info.owner, "Owner");
    assert_eq!(info.repo, "Repo");
}

#[test]
fn accepts_www_host_prefix() {
    let info = parse_remote_web_url(Some("https://www.github.com/o/r.git")).unwrap();
    assert_eq!(info.host, RemoteWebHost::Github);
}

#[test]
fn rejects_unsupported_hosts() {
    assert_eq!(
        parse_remote_web_url(Some("https://example.com/o/r.git")),
        None
    );
}

#[test]
fn requires_owner_and_repo_in_path() {
    assert_eq!(
        parse_remote_web_url(Some("https://github.com/onlyowner")),
        None
    );
}

#[test]
fn rejects_empty_or_missing_input() {
    for raw in [Some(""), Some("   "), None] {
        assert_eq!(parse_remote_web_url(raw), None);
    }
}

#[test]
fn builds_host_specific_commit_paths() {
    for (raw, url) in [
        (GITHUB, "https://github.com/owner/repo/commit/abc123"),
        (GITLAB, "https://gitlab.com/group/proj/-/commit/abc123"),
        (BITBUCKET, "https://bitbucket.org/team/app/commits/abc123"),
    ] {
        assert_eq!(
            parse_remote_web_url(Some(raw))
                .unwrap()
                .commit_web_url("abc123"),
            url
        );
    }
}

#[test]
fn names_each_supported_host() {
    for (raw, label) in [
        (GITHUB, "View on GitHub"),
        (GITLAB, "View on GitLab"),
        (BITBUCKET, "View on Bitbucket"),
    ] {
        assert_eq!(parse_remote_web_url(Some(raw)).unwrap().host_label(), label);
    }
}

#[test]
fn parses_ssh_urls_with_or_without_a_port() {
    for remote in [
        "ssh://git@github.com/owner/repo.git",
        "ssh://git@GitHub.com:22/owner/repo.git",
    ] {
        assert_eq!(parse_remote_web_url(Some(remote)), Some(expected_github()));
    }
}

#[test]
fn parses_the_git_protocol() {
    assert_eq!(
        parse_remote_web_url(Some("git://github.com/owner/repo.git")),
        Some(expected_github())
    );
}

#[test]
fn keeps_the_full_gitlab_namespace() {
    let info = parse_remote_web_url(Some("git@gitlab.com:group/subgroup/project.git")).unwrap();
    assert_eq!(info.owner, "group/subgroup");
    assert_eq!(info.repo, "project");
    assert_eq!(
        info.commit_web_url("abc"),
        "https://gitlab.com/group/subgroup/project/-/commit/abc",
    );
}
