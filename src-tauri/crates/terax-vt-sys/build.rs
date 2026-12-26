use std::{
    env,
    ffi::OsStr,
    fs,
    path::{self, Path, PathBuf},
    process::Command,
};

// Regenerate from the pinned source with bindgen-cli 0.72.1 (Clang with its
// platform SDK, e.g. `-isysroot "$(xcrun --show-sdk-path)"` on macOS).
// bindgen "$TERAX_GHOSTTY_SRC/include/ghostty/vt.h" --rust-target 1.85 --rust-edition 2024 \
//   --allowlist-item '([Gg]hostty|GHOSTTY).*' --no-prepend-enum-name \
//   --no-layout-tests --no-doc-comments --disable-header-comment \
//   --output src-tauri/crates/terax-vt-sys/src/bindings.rs -- \
//   -I"$TERAX_GHOSTTY_SRC/include" -DGHOSTTY_STATIC
const VERSION: &str = "1.1.0";
/// Of Ghostty itself, from its build.zig.zon. Without it the build asks Git and
/// takes a release tag of Terax for its own.
const GHOSTTY_VERSION: &str = "1.4.1-dev";
const ZIG_VERSION: &str = "0.17.1";

fn main() {
    for name in [
        "TERAX_VT_TOOLS",
        "TERAX_VT_ARCHIVE_DIR",
        "TERAX_GHOSTTY_SRC",
        "TERAX_GHOSTTY_DEPS",
        "TERAX_ZIG",
    ] {
        println!("cargo:rerun-if-env-changed={name}");
    }

    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let tools = env_path("TERAX_VT_TOOLS").unwrap_or_else(|| manifest_dir.join("../../../.tools"));
    let tools = path::absolute(tools).expect("resolve native VT tools directory");
    let source = env_path("TERAX_GHOSTTY_SRC")
        .unwrap_or_else(|| tools.join(format!("src/libghostty-vt-{VERSION}")));
    let source = path::absolute(source).expect("resolve Ghostty source directory");
    let version = fs::read_to_string(source.join("LIB_VERSION")).unwrap_or_else(|err| {
        panic!(
            "read Ghostty LIB_VERSION at {}: {err}; run scripts/provision-native-vt.py or set TERAX_VT_TOOLS",
            source.display()
        )
    });
    assert_eq!(version.trim(), VERSION, "unexpected libghostty-vt version");
    println!("cargo:rerun-if-changed={}", source.display());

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
    let archive_name = match os.as_str() {
        "windows" => "ghostty-vt-static.lib",
        _ => "libghostty-vt.a",
    };
    // CI supplies a fresh exact-match directory keyed by the verified inputs
    // and the Rust target. Local builds use Cargo's own output directory.
    let archive_dir = env_path("TERAX_VT_ARCHIVE_DIR")
        .map(|dir| path::absolute(dir).expect("resolve native VT archive cache"))
        .map(|dir| dir.join(format!("libghostty-vt-{VERSION}")))
        .map(|dir| dir.join(env::var("TARGET").unwrap()));
    if let Some(dir) = &archive_dir {
        let archive = dir.join(archive_name);
        if archive.is_file() {
            println!("cargo:rerun-if-changed={}", archive.display());
            link(dir, &os, &abi);
            return;
        }
    }

    let deps_name = format!("libghostty-vt-{VERSION}-deps");
    let source_tools = source.parent().and_then(Path::parent).unwrap_or(&tools);
    let deps = env_path("TERAX_GHOSTTY_DEPS")
        .unwrap_or_else(|| source_tools.join(format!("dl/{deps_name}.tar.gz")));
    let deps = path::absolute(deps).expect("resolve Ghostty dependency archive");
    assert!(deps.exists(), "Set TERAX_GHOSTTY_DEPS: {}", deps.display());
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

    let zig = env_path("TERAX_ZIG")
        .map(|zig| {
            if zig.components().count() > 1 {
                path::absolute(zig).expect("resolve Zig executable")
            } else {
                zig
            }
        })
        .unwrap_or_else(|| local_zig(source_tools));
    if zig.is_absolute() {
        println!("cargo:rerun-if-changed={}", zig.display());
    }

    let zig_version = Command::new(&zig)
        .arg("version")
        .output()
        .expect("run zig version; use scripts/provision-native-vt.py to install Zig");
    assert!(zig_version.status.success(), "zig version failed");
    assert_eq!(
        String::from_utf8_lossy(&zig_version.stdout).trim(),
        ZIG_VERSION,
        "unexpected Zig version"
    );

    let prefix = out.join("ghostty");
    let local_cache = out.join("zig-local-cache");
    let global_cache = out.join("zig-global-cache");
    let mut build = Command::new(&zig);
    build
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
        .arg(format!("-Dversion-string={GHOSTTY_VERSION}"))
        .arg("--system")
        .arg(system)
        .arg("--prefix")
        .arg(&prefix);
    build.current_dir(&source);
    if os == "windows" {
        // The standalone translator uses Zig's native Windows SDK discovery.
        // Give the C compiler the SDK selected by the MSVC developer shell.
        if let Some(libc_file) = msvc_libc(&arch, &out) {
            build.env("ZIG_LIBC", libc_file);
        }
    }
    run(&mut build);

    let lib = prefix.join("lib");
    let archive = lib.join(archive_name);
    assert!(archive.is_file(), "{} missing", archive.display());
    if let Some(dir) = &archive_dir {
        fs::create_dir_all(dir).expect("create native VT archive cache");
        let staging = dir.join(format!("{archive_name}.{}.tmp", std::process::id()));
        fs::copy(&archive, &staging).expect("stage native VT archive");
        let cached = dir.join(archive_name);
        fs::rename(staging, &cached).expect("publish native VT archive");
        println!("cargo:rerun-if-changed={}", cached.display());
    }
    link(archive_dir.as_deref().unwrap_or(&lib), &os, &abi);
}

fn link(lib: &Path, os: &str, abi: &str) {
    println!("cargo:rustc-link-search=native={}", lib.display());
    match os {
        "windows" => {
            // Rust's MSVC target supplies its selected CRT. Use the MSVC ABI,
            // and link the two Win32 libraries required by upstream's archive.
            println!("cargo:rustc-link-lib=static=ghostty-vt-static");
            println!("cargo:rustc-link-lib=ntdll");
            println!("cargo:rustc-link-lib=kernel32");
        }
        "linux" => {
            println!("cargo:rustc-link-lib=static=ghostty-vt");
            println!("cargo:rustc-link-lib=m");
            if abi == "gnu" {
                // Older glibc provides shm_open and shm_unlink in librt.
                println!("cargo:rustc-link-lib=rt");
            }
        }
        _ => {
            println!("cargo:rustc-link-lib=static=ghostty-vt");
        }
    }
}

fn msvc_libc(arch: &str, out: &Path) -> Option<PathBuf> {
    for var in ["VCToolsInstallDir", "WindowsSdkDir", "WindowsSDKVersion"] {
        println!("cargo:rerun-if-env-changed={var}");
    }
    // Outside a Visual Studio developer shell, leave SDK discovery to Zig.
    let msvc = env_path("VCToolsInstallDir")?;
    let sdk = env_path("WindowsSdkDir")?;
    let version = env::var("WindowsSDKVersion").ok()?;
    let version = version.trim_end_matches(['/', '\\']);
    let sdk_include = sdk.join("Include").join(version);
    let sdk_lib = sdk.join("Lib").join(version);
    let arch = if arch == "x86_64" { "x64" } else { "arm64" };

    let paths = [
        ("include_dir", sdk_include.join("ucrt")),
        ("sys_include_dir", msvc.join("include")),
        ("crt_dir", sdk_lib.join("ucrt").join(arch)),
        ("msvc_lib_dir", msvc.join("lib").join(arch)),
        ("kernel32_lib_dir", sdk_lib.join("um").join(arch)),
    ];
    let mut description = String::from("cc_dir=\ndarwin_sdk_dir=\n");
    for (name, path) in paths {
        assert!(path.is_dir(), "missing MSVC SDK path {}", path.display());
        description.push_str(&format!("{name}={}\n", path.display()));
    }
    let file = out.join("msvc-libc.txt");
    fs::write(&file, description).expect("write MSVC SDK description");
    Some(file)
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
