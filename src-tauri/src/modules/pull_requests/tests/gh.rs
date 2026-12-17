use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::process;
use std::time::Duration;

fn main() {
    let args: Vec<_> = env::args().skip(1).collect();
    let command = match (&*args[0], &*args[1]) {
        ("auth", "status") => "auth",
        ("pr", name @ ("create" | "list" | "view" | "checks")) => name,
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
    }
    if command != "create" {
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
