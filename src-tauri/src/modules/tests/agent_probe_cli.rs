use std::io::{self, Read};

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    assert_eq!(args.len(), 1);
    assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
    match args[0].as_str() {
        "--version" => println!("codex-cli 1.2.3"),
        "--help" => println!("Options:\n  -m, --model <MODEL>"),
        _ => panic!("unexpected probe"),
    }
}
