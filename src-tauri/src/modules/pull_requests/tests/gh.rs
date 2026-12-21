use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::process;
use std::time::Duration;

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let command = match (&*args[0], &*args[1]) {
        ("auth", "status") => "auth",
        ("pr", name @ ("create" | "list" | "view")) => name,
        ("api", "graphql") if args.iter().any(|a| a == "--paginate") => {
            assert!(args.iter().any(|a| a == "--slurp"));
            assert!(args.iter().any(|a| a.contains("object(oid: $oid)")));
            assert!(args
                .iter()
                .any(|a| a.contains("pullRequest(number: $number) { headRefOid }")));
            assert!(args
                .windows(2)
                .any(|p| p[0] == "-F" && p[1].starts_with("number=")));
            "checks"
        }
        ("api", "graphql") => {
            assert!(args.windows(2).any(|p| p == ["--input", "-"]));
            let mut input = String::new();
            io::stdin().read_to_string(&mut input).unwrap();
            let name = if input.contains("CreatePullRequestInput") {
                "mutation"
            } else {
                "repos"
            };
            fs::write(format!(".git/{name}.json"), input).unwrap();
            name
        }
        _ => panic!("unexpected command"),
    };
    assert_eq!(env::var("GH_PROMPT_DISABLED").unwrap(), "1");
    assert_eq!(env::var("NO_COLOR").unwrap(), "1");
    assert_eq!(env::var("GH_PAGER").unwrap(), "cat");
    assert_eq!(env::var("GIT_TERMINAL_PROMPT").unwrap(), "0");
    assert!(!args.iter().any(|arg| arg == "--show-token"));
    if command == "auth" {
        assert!(args.iter().any(|arg| arg == "--no-refresh"));
        assert!(args.iter().any(|arg| arg == "--jq"));
        if let Ok(oid) = fs::read_to_string(".git/fetch-during-auth") {
            fs::write(".git/refs/remotes/origin/main", oid).unwrap();
        }
    }
    if args[0] != "api" && command != "create" {
        assert!(args.iter().any(|arg| arg == "--json"));
    }
    let mut log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(".git/calls")
        .unwrap();
    writeln!(log, "{command}").unwrap();
    fs::write(format!(".git/{command}.args"), args.join("\0")).unwrap();
    let response = fs::read_to_string(format!(".git/{command}.out")).unwrap();
    if matches!(command, "auth" | "list" | "view")
        && fs::rename(
            format!(".git/hold-{command}"),
            format!(".git/{command}-started"),
        )
        .is_ok()
    {
        let release = format!(".git/release-{command}");
        let start = std::time::Instant::now();
        while !std::path::Path::new(&release).exists() {
            assert!(start.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    if command == "auth" {
        if let Ok(next) = fs::read_to_string(".git/switch-after-auth") {
            assert!(!args.iter().any(|arg| arg == "--active"));
            fs::write(".git/auth.out", next).unwrap();
        }
    }
    if response == "hang" {
        std::thread::sleep(Duration::from_secs(60));
    }
    if command == "create" {
        assert!(args.windows(2).any(|p| p == ["--body-file", "-"]));
        assert!(args.iter().any(|arg| arg == "--head"));
        let mut bytes = vec![];
        io::stdin().read_to_end(&mut bytes).unwrap();
        fs::write(".git/body", bytes).unwrap();
    }
    if response == "huge" {
        io::stdout()
            .write_all(&vec![b' '; 5 * 1024 * 1024])
            .unwrap();
    } else {
        print!("{response}");
    }
    if let Ok(code) = fs::read_to_string(format!(".git/{command}.code")) {
        eprintln!("diagnostics that must stay out of IPC");
        process::exit(code.parse().unwrap());
    }
}
