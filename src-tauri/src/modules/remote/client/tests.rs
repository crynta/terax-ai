use super::*;
use std::ffi::OsStr;

#[test]
fn accepts_single_destinations_and_preserves_alias_spelling() {
    for name in ["Dev_Box-1", "api.example.test.", "192.0.2.1", "2001:db8::1"] {
        assert_eq!(Destination::new(name.into()).unwrap().0, name);
    }
    for name in [
        "",
        " ",
        " host",
        "host ",
        "-v",
        "-oProxyCommand=x",
        "/bin/ssh",
        "a@b",
        "host:22",
        "[::1]:22",
        ":::",
        "host;echo",
        "host\nx",
        "host\0x",
        "a..b",
        "a.-option",
        "10.1",
        "0x7f000001",
        "0x7f.0.0.1",
        "999.1.1.1",
        "01.2.3.4",
        "ssh://example",
        "host%h",
        "*.example",
        &"a".repeat(64),
        &"abc.".repeat(65),
    ] {
        assert!(Destination::new(name.into()).is_err());
    }
}

#[test]
fn requires_an_existing_authorized_home_without_extending_the_registry() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    let local = |path: &Path| Client::local(&registry, path, None);
    assert_eq!(local(dir.path()).err().as_deref(), Some(NO_HOME));
    assert!(!registry.is_authorized(&dir.path().canonicalize().unwrap()));
    registry.authorize(dir.path()).unwrap();
    assert!(local(Path::new(".")).is_err());
    assert!(local(&dir.path().join("missing")).is_err());
    let client = local(dir.path()).unwrap();
    assert!(client.env.iter().all(|(key, _)| *key != "SSH_AUTH_SOCK"));
    assert_eq!(client.cwd, dir.path().canonicalize().unwrap());
    #[cfg(unix)]
    assert_eq!(client.program, Path::new("/usr/bin/ssh"));
    #[cfg(windows)]
    assert_eq!(
        client.program,
        system_directory().unwrap().join("OpenSSH").join("ssh.exe")
    );
}

#[test]
fn checks_the_host_and_preserves_local_agent_authentication() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dir.path()).unwrap();
    let socket = dir.path().join("agent.sock");
    let client = || Client::local(&registry, dir.path(), Some(socket.clone().into())).unwrap();
    let dest = Destination::new("Dev_Box".into()).unwrap();
    let selected = client().terminal(&dest, "/a folder").unwrap();
    let pty = client().terminal(&dest, "").unwrap();
    let (base, command) = selected.get_argv().split_at(pty.get_argv().len());
    assert_eq!(base, pty.get_argv());
    assert_eq!(command, [login("/a folder").unwrap().as_str()]);
    assert_eq!(pty.get_env("SSH_AUTH_SOCK"), Some(socket.as_os_str()));
    assert_eq!(
        pty.get_env("SSH_ASKPASS_REQUIRE"),
        Some(OsStr::new("never"))
    );
    assert_eq!(pty.get_env("TERM"), Some(OsStr::new("xterm-256color")));
    assert!(pty.iter_full_env_as_str().all(|(name, _)| matches!(
        name,
        "TERM" | "COLORTERM" | "SSH_AUTH_SOCK" | "SSH_ASKPASS_REQUIRE" | "PATH" | "SystemRoot"
    )));

    let args = &pty.get_argv()[1..];
    let (policy, tail) = args.split_at(OPTIONS.len());
    assert_eq!(tail, ["-tt", "-oSessionType=default", "--", "Dev_Box"]);
    for required in [
        "-oStrictHostKeyChecking=yes",
        "-oVerifyHostKeyDNS=no",
        "-oKnownHostsCommand=none",
        "-oCheckHostIP=no",
        "-oUpdateHostKeys=no",
        "-oBatchMode=yes",
        "-oIdentityAgent=SSH_AUTH_SOCK",
        "-oForwardAgent=no",
        "-oForwardX11=no",
        "-oClearAllForwardings=yes",
        "-oTunnel=no",
        "-oControlPath=none",
        "-oPermitLocalCommand=no",
        "-oProxyCommand=none",
        "-oRemoteCommand=none",
        "-oEscapeChar=none",
        "-oForkAfterAuthentication=no",
    ] {
        assert!(policy.iter().any(|arg| arg == required), "{required}");
    }
}

#[test]
fn selected_folder_is_a_single_quoted_word_and_an_encoded_osc7_argument() {
    for root in ["relative", "-option", "/bad\x1b]7", "/bad\n", "/bad\0"] {
        assert!(login(root).is_err());
    }
    assert_eq!(
        login("/repo/a'b é%$(x)").unwrap(),
        r#"cd '/repo/a'\''b é%$(x)' && printf '\033]7;file://remote%s\007' '/repo/a%27b%20%C3%A9%25%24%28x%29' && exec "$SHELL" -il"#
    );
}

#[cfg(unix)]
#[test]
fn shell_only_announces_the_folder_and_starts_after_cd_succeeds() {
    let dir = tempfile::Builder::new()
        .prefix("folder'; echo bad; #")
        .tempdir()
        .unwrap();
    let root = dir.path().to_str().unwrap();
    let run = |root: &str| {
        std::process::Command::new("/bin/sh")
            .env_clear()
            .env("SHELL", "/usr/bin/true")
            .args(["-c", &login(root).unwrap()])
            .output()
            .unwrap()
    };
    let ok = run(root);
    assert!(ok.status.success());
    let uri = ok
        .stdout
        .strip_prefix(b"\x1b]7;file://remote")
        .unwrap()
        .strip_suffix(b"\x07")
        .unwrap();
    assert!(percent_encoding::percent_decode(uri).eq(root.bytes()));
    let missing = run(&format!("{root}/missing"));
    assert!(!missing.status.success());
    assert!(missing.stdout.is_empty());
}
