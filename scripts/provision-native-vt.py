#!/usr/bin/env python3
"""Fetch and verify the pinned native VT inputs (Python 3.12+ and minisign)."""

import argparse
import hashlib
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[1]
GHOSTTY_VERSION = "1.1.0"
GHOSTTY_BASE = f"https://release.files.ghostty.org/libghostty-vt/{GHOSTTY_VERSION}/"
GHOSTTY_KEY = "RWQlAjJC23149WL2sEpT/l0QKy7hMIFhYdQOFy0Z7z7PbneUgvlsnYcV"
GHOSTTY = {
    f"libghostty-vt-{GHOSTTY_VERSION}.tar.gz": "e6bc7f1299b57c74c61fbf8d8a05cc102974d0a848731dae568bb7a362eee570",
    f"libghostty-vt-{GHOSTTY_VERSION}-deps.tar.gz": "a4165a3ad16193a0740eb77d1b1379d43cfd90f42d42a89bf74ce21794eb5ac8",
}
GHOSTTY_WASM = {
    f"ghostty-vt-{GHOSTTY_VERSION}.wasm": "9f8d64ca39a1a74391dcf3bfff0eb4f6899c51a613b499581b5566ba64120acf",
    f"ghostty-vt-{GHOSTTY_VERSION}-small.wasm": "88a0576be140e0e2202b8308973f72dc4a218a0802f3223593fadcb816a2101b",
}
ZIG_VERSION = "0.17.1"
ZIG_BASE = f"https://ziglang.org/download/{ZIG_VERSION}/"
ZIG_KEY = "RWSGOq2NVecA2UPNdBUZykf1CCb147pkmdtYxgb3Ti+JO/wCYvhbAb/U"
ZIG = {
    "x86_64-macos": "9af07b20319fbd0c92ee46ad23e81d6a782b1aaea2cfb8dcbff35f1d2c7ddbb7",
    "aarch64-macos": "75f1bc7a1e9852f17ec9a0c1895f767c4ec56d46bc8a834920eece1d0359dd8d",
    "x86_64-linux": "3581863e3cbcfd0fce0efc682ce7e9e93da96668a977791d356a26d2a7e9b17a",
    "aarch64-linux": "a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795",
    "x86_64-windows": "b03f477a1943673e02aca0f570e8030dffd536ce1f45cbc4d3326ec31159562e",
    "aarch64-windows": "4789895bdb1e312a2ea73b2a7c0a0cc8d2ab62ba6976e834a7c54cf443377c15",
}


def get_verified(downloads, name, base, digest, key, offline):
    archive = downloads / name
    signature = downloads / f"{name}.minisig"
    # Download into a temporary directory and publish the files after both
    # checks pass. Existing downloads must pass the same checks.
    with tempfile.TemporaryDirectory(dir=downloads) as staging:
        paths = []
        for destination in (archive, signature):
            if destination.is_file():
                paths.append(destination)
                continue
            if offline:
                raise SystemExit(f"Missing offline input {destination}")
            fresh = Path(staging) / destination.name
            request = urllib.request.Request(
                base + destination.name, headers={"User-Agent": "terax-provision/1"}
            )
            with urllib.request.urlopen(request, timeout=60) as response:
                with fresh.open("wb") as output:
                    shutil.copyfileobj(response, output)
            paths.append(fresh)

        with paths[0].open("rb") as data:
            if hashlib.file_digest(data, "sha256").hexdigest() != digest:
                raise SystemExit(f"SHA-256 mismatch for {paths[0]}")
        subprocess.run(
            ["minisign", "-Vm", paths[0], "-x", paths[1], "-P", key],
            check=True,
        )
        for path, destination in zip(paths, (archive, signature)):
            if path != destination:
                path.replace(destination)
    return archive


def unpack(archive, parent, name, digest):
    parent.mkdir(parents=True, exist_ok=True)
    destination = parent / name
    marker = ".terax-archive-sha256"
    if (destination / marker).is_file() and (destination / marker).read_text() == digest:
        return
    with tempfile.TemporaryDirectory(dir=parent) as staging:
        if archive.suffix == ".zip":
            with zipfile.ZipFile(archive) as contents:
                contents.extractall(staging)
        else:
            with tarfile.open(archive) as contents:
                contents.extractall(staging, filter="data")
        verified = Path(staging) / name
        (verified / marker).write_text(digest)
        if destination.exists():
            shutil.rmtree(destination)
        verified.rename(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tools", type=Path, default=ROOT / ".tools")
    parser.add_argument("--offline", action="store_true", help="Verify and unpack local archives only")
    parser.add_argument("--wasm", action="store_true", help="Also verify upstream WASM reference artifacts")
    parser.add_argument("--zig-sha256", help="Confirm the CI runner checksum pin")
    args = parser.parse_args()
    machine = platform.machine().lower()
    arch = {"arm64": "aarch64", "amd64": "x86_64"}.get(machine, machine)
    os_name = {"Darwin": "macos", "Linux": "linux", "Windows": "windows"}.get(platform.system())
    host = f"{arch}-{os_name}"
    if host not in ZIG:
        raise SystemExit(f"Unsupported Zig host {host}")
    if args.zig_sha256 is not None and args.zig_sha256 != ZIG[host]:
        raise SystemExit(f"CI Zig checksum pin differs from local provisioning for {host}")

    downloads = args.tools / "dl"
    downloads.mkdir(parents=True, exist_ok=True)
    for name, digest in GHOSTTY.items():
        archive = get_verified(downloads, name, GHOSTTY_BASE, digest, GHOSTTY_KEY, args.offline)
        if name == f"libghostty-vt-{GHOSTTY_VERSION}.tar.gz":
            unpack(archive, args.tools / "src", name.removesuffix(".tar.gz"), digest)
    if args.wasm:
        for name, digest in GHOSTTY_WASM.items():
            get_verified(downloads, name, GHOSTTY_BASE, digest, GHOSTTY_KEY, args.offline)

    zig_name = f"zig-{host}-{ZIG_VERSION}"
    suffix = "zip" if os_name == "windows" else "tar.xz"
    archive = get_verified(
        downloads, f"{zig_name}.{suffix}", ZIG_BASE, ZIG[host], ZIG_KEY, args.offline
    )
    unpack(archive, args.tools, zig_name, ZIG[host])
    print(f"Verified native VT inputs in {args.tools.resolve()}")


if __name__ == "__main__":
    main()
