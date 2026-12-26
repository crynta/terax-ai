use std::env;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{self, Command};
use std::time::Duration;

fn main() {
    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let args: Vec<_> = env::args().skip(1).collect();
    if args == ["worker"] {
        let lock = File::create(home.join("worker.lock")).unwrap();
        lock.lock().unwrap();
        fs::write(home.join("ready"), []).unwrap();
        std::thread::sleep(Duration::from_secs(30));
        return;
    }
    assert_eq!(args, ["usage", "--json"]);
    assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
    assert!(fs::read_dir(".").unwrap().next().is_none());
    assert_ne!(env::current_dir().unwrap(), home);
    assert!(env::var_os("CARGO_MANIFEST_DIR").is_none());
    #[cfg(windows)]
    assert_eq!(env::var_os("USERPROFILE").unwrap(), home.as_os_str());

    let response = fs::read_to_string(home.join("response")).unwrap();
    match response.as_str() {
        "offline" | "unsupported auth" | "signed out" => {
            eprintln!("private diagnostic: {response}");
            process::exit(1);
        }
        "stderr" => io::stderr().write_all(&[b'x'; 32768]).unwrap(),
        "hang" => {
            io::stdout().write_all(b"{").unwrap();
            io::stdout().flush().unwrap();
            let mut worker = Command::new(env::current_exe().unwrap())
                .arg("worker")
                .spawn()
                .unwrap();
            worker.wait().unwrap();
        }
        _ => print!("{response}"),
    }
}
