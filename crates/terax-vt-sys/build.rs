use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

// Regenerate from the pinned source with bindgen-cli 0.72.1 (Clang with its
// platform SDK, e.g. `-isysroot "$(xcrun --show-sdk-path)"` on macOS).
// bindgen "$TERAX_GHOSTTY_SRC/include/ghostty/vt.h" --rust-target 1.85 --rust-edition 2024 \
//   --allowlist-item '([Gg]hostty|GHOSTTY).*' --no-prepend-enum-name \
//   --no-layout-tests --no-doc-comments --disable-header-comment \
//   --output crates/terax-vt-sys/src/bindings.rs -- \
//   -I"$TERAX_GHOSTTY_SRC/include" -DGHOSTTY_STATIC
const VERSION: &str = "1.0.2";
const ZIG_VERSION: &str = "0.17.1";

fn main() {
    for name in ["TERAX_GHOSTTY_SRC", "TERAX_GHOSTTY_DEPS", "TERAX_ZIG"] {
        println!("cargo:rerun-if-env-changed={name}");
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let tools = manifest_dir.join("../../.tools");
    let source = env_path("TERAX_GHOSTTY_SRC")
        .unwrap_or_else(|| tools.join(format!("src/libghostty-vt-{VERSION}")));
    let source = source
        .canonicalize()
        .unwrap_or_else(|err| panic!("Set TERAX_GHOSTTY_SRC: {}: {err}", source.display()));
    let version = fs::read_to_string(source.join("LIB_VERSION")).expect("read Ghostty LIB_VERSION");
    assert_eq!(version.trim(), VERSION, "unexpected libghostty-vt version");
    println!("cargo:rerun-if-changed={}", source.display());

    let deps_name = format!("libghostty-vt-{VERSION}-deps");
    let source_tools = source.parent().and_then(Path::parent).unwrap_or(&tools);
    let deps = env_path("TERAX_GHOSTTY_DEPS")
        .unwrap_or_else(|| source_tools.join(format!("dl/{deps_name}.tar.gz")));
    let deps = deps
        .canonicalize()
        .unwrap_or_else(|err| panic!("Set TERAX_GHOSTTY_DEPS: {}: {err}", deps.display()));
    println!("cargo:rerun-if-changed={}", deps.display());

    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let system = if deps.is_dir() {
        deps
    } else {
        let unpacked = out.join("ghostty-deps");
        if unpacked.exists() {
            fs::remove_dir_all(&unpacked).expect("remove previous Ghostty dependency extraction");
        }
        fs::create_dir(&unpacked).expect("create Ghostty dependency directory");
        run(Command::new("tar")
            .arg("-xzf")
            .arg(deps)
            .arg("-C")
            .arg(&unpacked));
        unpacked.join(deps_name)
    };

    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap();
    let abi = env::var("CARGO_CFG_TARGET_ENV").unwrap();
    let target = match (arch.as_str(), os.as_str(), abi.as_str()) {
        ("aarch64" | "x86_64", "macos", _) => format!("{arch}-macos"),
        ("aarch64" | "x86_64", "linux", "gnu" | "musl") => format!("{arch}-linux-{abi}"),
        ("aarch64" | "x86_64", "windows", "msvc") => format!("{arch}-windows-msvc"),
        _ => panic!(
            "unsupported libghostty-vt target {}",
            env::var("TARGET").unwrap()
        ),
    };
    let zig = env_path("TERAX_ZIG").unwrap_or_else(|| local_zig(source_tools));
    if zig.is_absolute() {
        println!("cargo:rerun-if-changed={}", zig.display());
    }

    let prefix = out.join("ghostty");
    let local_cache = out.join("zig-local-cache");
    let global_cache = out.join("zig-global-cache");
    run(Command::new(zig)
        .current_dir(source)
        .env_remove("DESTDIR")
        .env("ZIG_LOCAL_CACHE_DIR", &local_cache)
        .env("ZIG_GLOBAL_CACHE_DIR", &global_cache)
        .args([
            "build",
            "-Demit-lib-vt",
            "-Doptimize=ReleaseFast",
            "-Dcpu=baseline",
        ])
        .arg(format!("-Dtarget={target}"))
        .arg("--system")
        .arg(system)
        .arg("--prefix")
        .arg(&prefix));

    let lib = prefix.join("lib");
    println!("cargo:rustc-link-search=native={}", lib.display());
    match os.as_str() {
        "windows" => {
            // Rust's MSVC target supplies its selected CRT. Use the MSVC ABI,
            // and link the two Win32 libraries required by upstream's archive.
            assert!(lib.join("ghostty-vt-static.lib").is_file());
            println!("cargo:rustc-link-lib=static=ghostty-vt-static");
            println!("cargo:rustc-link-lib=ntdll");
            println!("cargo:rustc-link-lib=kernel32");
        }
        "linux" => {
            assert!(lib.join("libghostty-vt.a").is_file());
            println!("cargo:rustc-link-lib=static=ghostty-vt");
            println!("cargo:rustc-link-lib=m");
            if abi == "gnu" {
                // Older glibc provides shm_open and shm_unlink in librt.
                println!("cargo:rustc-link-lib=rt");
            }
        }
        _ => {
            assert!(lib.join("libghostty-vt.a").is_file());
            println!("cargo:rustc-link-lib=static=ghostty-vt");
        }
    }
}

fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name).map(PathBuf::from)
}

fn local_zig(tools: &Path) -> PathBuf {
    let host = env::var("HOST").unwrap();
    let arch = host.split('-').next().unwrap();
    let (os, file) = if host.ends_with("-apple-darwin") {
        ("macos", "zig")
    } else if host.contains("-windows-") {
        ("windows", "zig.exe")
    } else {
        ("linux", "zig")
    };
    let path = tools.join(format!("zig-{arch}-{os}-{ZIG_VERSION}/{file}"));
    if path.is_file() {
        path
    } else {
        PathBuf::from(file)
    }
}

fn run(command: &mut Command) {
    let status = command.status().unwrap_or_else(|err| {
        let program: &OsStr = command.get_program();
        panic!("could not run {}: {err}", program.to_string_lossy());
    });
    assert!(status.success(), "{command:?} failed with {status}");
}
