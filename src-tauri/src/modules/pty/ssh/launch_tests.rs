use super::*;
use std::ffi::OsStr;

const FIXTURE: [&str; 5] = [
    "--exact",
    "modules::pty::ssh::fixture::client",
    "--ignored",
    "--nocapture",
    "--",
];

pub(in super::super) fn direct_command(dir: &Path, scenario: &str) -> Launch {
    let registry = WorkspaceRegistry::default();
    registry.authorize(dir).unwrap();
    let mut launch = Destination::new("dev-box", Some("test.user"), Some(2202))
        .unwrap()
        .build(&registry, dir, &std::env::current_exe().unwrap())
        .unwrap();
    launch
        .command
        .get_argv_mut()
        .splice(1..1, FIXTURE.map(Into::into));
    launch.command.env("PTY_FIXTURE", scenario);
    launch
}

#[test]
fn arguments_are_separate_and_the_destination_is_last() {
    let dir = tempfile::Builder::new()
        .prefix("shell é ")
        .tempdir()
        .unwrap();
    let cmd = direct_command(dir.path(), "trusted").command;
    assert_eq!(
        &cmd.get_argv()[1 + FIXTURE.len()..],
        [
            "-a",
            "-x",
            "-S",
            "none",
            "-o",
            "ClearAllForwardings=yes",
            "-o",
            "IdentityAgent=none",
            "-o",
            "PermitLocalCommand=no",
            "-o",
            "RemoteCommand=none",
            "-o",
            "ForkAfterAuthentication=no",
            "-l",
            "test.user",
            "-p",
            "2202",
            "--",
            "dev-box"
        ]
    );
    assert_eq!(
        cmd.get_cwd().map(Path::new),
        Some(dir.path().canonicalize().unwrap().as_path())
    );
}

#[test]
fn host_spelling_survives_without_inventing_a_user_or_port() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dir.path()).unwrap();
    let client = std::env::current_exe().unwrap();
    for host in [
        "Dev_Box-1",
        "api.example.test.",
        "192.0.2.1",
        "2001:db8::1",
        "::1",
    ] {
        let launch = Destination::new(host, None, None)
            .unwrap()
            .build(&registry, dir.path(), &client)
            .unwrap();
        let args = launch.command.get_argv();
        assert_eq!(&args[args.len() - 2..], ["--", host]);
        assert!(!args.iter().any(|arg| arg == "-p" || arg == "-l"));
    }
}

#[test]
fn invalid_or_ambiguous_destinations_are_rejected_before_spawn() {
    for host in [
        "",
        " ",
        " host",
        "host ",
        "-v",
        "--",
        "-oProxyCommand=x",
        "/bin/ssh",
        "other@host",
        "name:2222",
        "[::1]:22",
        ":::",
        "host;echo",
        "host\nx",
        "host\0x",
        "a..b",
        ".",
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
    ] {
        assert_eq!(
            Destination::new(host, None, None).err(),
            Some(LaunchError::Host)
        );
    }
    for user in [
        "",
        "-o",
        "a@b",
        "a b",
        "a%r",
        "a\nb",
        "name;id",
        "n\0",
        "domain\\user",
        &"a".repeat(256),
    ] {
        assert_eq!(
            Destination::new("host", Some(user), None).err(),
            Some(LaunchError::Username)
        );
    }
    assert_eq!(
        Destination::new("host", None, Some(0)).err(),
        Some(LaunchError::Port)
    );
    assert!(Destination::new("host", None, Some(u16::MAX)).is_ok());
}

#[test]
fn host_directory_must_be_authorized_without_expanding_the_registry() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    let client = std::env::current_exe().unwrap();
    let destination = Destination::new("dev", None, None).unwrap();
    for path in [
        Path::new("."),
        dir.path(),
        dir.path().join("missing").as_path(),
    ] {
        assert_eq!(
            destination.build(&registry, path, &client).err(),
            Some(LaunchError::Directory)
        );
    }
    assert!(!registry.is_authorized(&dir.path().canonicalize().unwrap()));
}

#[test]
fn dedicated_launch_starts_with_a_minimal_environment() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dir.path()).unwrap();
    let cmd = Destination::new("dev", None, None)
        .unwrap()
        .build(&registry, dir.path(), &std::env::current_exe().unwrap())
        .unwrap()
        .command;
    for (name, _) in cmd.iter_full_env_as_str() {
        assert!(matches!(
            name,
            "TERM" | "COLORTERM" | "SSH_ASKPASS_REQUIRE" | "PATH" | "SystemRoot"
        ));
    }
    assert_eq!(
        cmd.get_env("SSH_ASKPASS_REQUIRE"),
        Some(OsStr::new("never"))
    );
    assert_eq!(cmd.get_env("TERM"), Some(OsStr::new("xterm-256color")));
    let mut paths = std::env::split_paths(cmd.get_env("PATH").unwrap());
    assert!(paths.all(|p| p.is_absolute() && !p.starts_with(dir.path())));
}

#[test]
fn a_missing_system_client_never_falls_back_to_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let registry = WorkspaceRegistry::default();
    registry.authorize(dir.path()).unwrap();
    let destination = Destination::new("dev", None, None).unwrap();
    let name = if cfg!(windows) { "ssh.exe" } else { "ssh" };
    std::fs::write(dir.path().join(name), []).unwrap();
    for client in [Path::new(name), dir.path(), &dir.path().join("missing")] {
        assert_eq!(
            destination.build(&registry, dir.path(), client).err(),
            Some(LaunchError::MissingClient)
        );
    }
    match destination.command(&registry, dir.path()) {
        Ok(launch) => {
            let client = Path::new(&launch.command.get_argv()[0]);
            #[cfg(windows)]
            assert_eq!(
                client,
                system_directory().unwrap().join("OpenSSH").join("ssh.exe")
            );
            #[cfg(unix)]
            assert_eq!(client, Path::new("/usr/bin/ssh"));
        }
        Err(error) => assert_eq!(error, LaunchError::MissingClient),
    }
}
