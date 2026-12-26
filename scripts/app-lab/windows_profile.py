"""Disposable account, release build and per-launch directories for the Windows lab."""

from contextlib import contextmanager
import ctypes
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import uuid

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TAURI = REPO / "src-tauri"
IDENTIFIER = "app.crynta.terax.app-lab"
ACCOUNT_ERROR = "Use an empty TeraxLab account in a disposable Windows VM or Windows Sandbox."


def executable(name):
    for directory in os.get_exec_path():
        base = Path(directory)
        if not base.is_absolute():
            continue
        item = (base / name).resolve()
        if item.name.lower() == name and item.is_file() and not item.is_relative_to(REPO):
            return item
    raise RuntimeError(f"Expected a trusted {name} outside the checkout")


def real_directory(path):
    if not path.is_absolute() or path.drive.startswith("\\"):
        raise RuntimeError(ACCOUNT_ERROR)
    for part in (path, *path.parents):
        metadata = part.lstat()
        if (not stat.S_ISDIR(metadata.st_mode)
                or getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT):
            raise RuntimeError(ACCOUNT_ERROR)


def known_folders():
    name = ctypes.create_unicode_buffer(257)
    size = ctypes.c_uint(len(name))
    if not ctypes.windll.advapi32.GetUserNameW(name, ctypes.byref(size)):
        raise RuntimeError(ACCOUNT_ERROR)
    if name.value not in ("TeraxLab", "WDAGUtilityAccount"):
        raise RuntimeError(ACCOUNT_ERROR)

    def folder(csidl):
        path = ctypes.create_unicode_buffer(260)
        if ctypes.windll.shell32.SHGetFolderPathW(None, csidl, None, 0, path) != 0:
            raise RuntimeError(ACCOUNT_ERROR)
        return Path(path.value)

    return name.value, folder(0x28), folder(0x1C), folder(0x1A), folder(5)


def verify_profile(name, home, local, roaming, documents):
    if (name not in ("TeraxLab", "WDAGUtilityAccount") or name != home.name
            or local != home / "AppData/Local" or roaming != home / "AppData/Roaming"
            or documents != home / "Documents"):
        raise RuntimeError(ACCOUNT_ERROR)
    for folder in (home, local, roaming, documents):
        real_directory(folder)
    lab = home / "TeraxAppLab"
    forbidden = [folder / "app.crynta.terax" for folder in (local, roaming)]
    forbidden += [local / "terax/control.json", documents / "WindowsPowerShell", documents / "PowerShell"]
    synthetic = [home / ".cache/terax", local / "terax",
                 roaming / "Microsoft/Windows/PowerShell/PSReadLine",
                 roaming / "Microsoft/PowerShell/PSReadLine"]
    if lab.exists():
        real_directory(lab)
        if not (lab / ".lab").is_file():
            raise RuntimeError(ACCOUNT_ERROR)
        for directory in synthetic:
            if directory.exists():
                real_directory(directory)
    else:
        forbidden += synthetic
    if any(os.path.lexists(item) for item in forbidden):
        raise RuntimeError(ACCOUNT_ERROR)
    if not lab.exists():
        lab.mkdir()
        (lab / ".lab").touch(exist_ok=False)
    return lab


@contextmanager
def exclusive_lab():
    import msvcrt

    lab = verify_profile(*known_folders())
    with (lab / ".lab").open("r+b") as lock:
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        try:
            yield lab
        finally:
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)


def revision(git):
    def read(*args):
        return subprocess.check_output([git, *args], cwd=REPO, timeout=30, text=True).strip()

    head = read("rev-parse", "HEAD")
    if not re.fullmatch("[0-9a-f]{40}", head) or read("status", "--porcelain"):
        raise RuntimeError("Run the Windows lab from a clean, reviewed checkout")
    return head


def digest(binary):
    with binary.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def build(lab, head, node):
    base = lab / head
    target = base / "target"
    dist = base / "dist"
    binary = target / "release/terax.exe"
    proof = base / "build.sha256"
    if base.exists():
        real_directory(binary.parent)
        if not proof.is_file() or digest(binary) != proof.read_text(encoding="ascii"):
            raise RuntimeError("Use a fresh lab for this revision")
        return binary
    if lab.drive != REPO.drive or shutil.disk_usage(lab).free < 12 * 1024**3:
        raise RuntimeError("Use the profile drive for the checkout and free 12 GiB before building")
    base.mkdir()
    cargo = executable("cargo.exe")
    config = {
        "productName": "Terax App Lab", "identifier": IDENTIFIER,
        "build": {"devUrl": None, "beforeBuildCommand": "", "frontendDist": os.path.relpath(dist, TAURI)},
        "bundle": {"active": False, "createUpdaterArtifacts": False},
    }
    env = {key: value for key, value in os.environ.items()
           if key.upper() not in ("TAURI_CONFIG", "CARGO_BUILD_TARGET", "TERAX_CLI_TARGET", "NODE_OPTIONS")}
    env.update(TERAX_BENCH="1", TERAX_BENCH_IDENTIFIER=IDENTIFIER, CARGO_TARGET_DIR=str(target))
    with (base / "build.log").open("xb") as log:
        def run(args, cwd=REPO):
            subprocess.run(args, cwd=cwd, env=env, check=True, timeout=3600,
                           stdin=subprocess.DEVNULL, stdout=log, stderr=log)

        run([node, REPO / "scripts/build-cli.mjs", "--release"])
        run([node, REPO / "node_modules/vite/bin/vite.js", "build", "web", "--outDir", dist])
        env["TAURI_CONFIG"] = json.dumps(config)
        run([cargo, "build", "--release", "--locked", "-p", "terax", "--bin", "terax",
             "--features", "bench,tauri/custom-protocol"], TAURI)
    proof.write_text(digest(binary), encoding="ascii")
    return binary


def new_run(lab, scenario):
    root = lab / uuid.uuid4().hex
    root.mkdir()
    for name in ("app", "webview2", "tmp", "project"):
        (root / name).mkdir()
    project = root / "project"
    shutil.copyfile(HERE / "agent-sim.mjs", project / "agent-sim.mjs")
    if scenario == "fs-churn":
        for folder in ("web", "web/src", "web/src/features", "web/src/features/explorer",
                       "src-tauri", "src-tauri/src", "target/debug/build", "node_modules/.cache", "dist/assets"):
            (project / folder).mkdir(parents=True, exist_ok=True)
            (project / folder / "fixture.ts").write_text("export const value = 42\n", encoding="ascii")
    return root


class Adapter(ctypes.Structure):
    """Prefix of IP_ADAPTER_ADDRESSES through OperStatus."""


Adapter._fields_ = [
    ("length", ctypes.c_uint32), ("index", ctypes.c_uint32),
    ("next", ctypes.POINTER(Adapter)), ("unused", ctypes.c_void_p * 8),
    ("physical", ctypes.c_ubyte * 8), ("physical_size", ctypes.c_uint32),
    ("flags", ctypes.c_uint32), ("mtu", ctypes.c_uint32),
    ("kind", ctypes.c_uint32), ("status", ctypes.c_uint32),
]


def require_loopback():
    size = ctypes.c_uint32(15 * 1024)
    query = ctypes.windll.iphlpapi.GetAdaptersAddresses
    for _ in range(2):
        buf = ctypes.create_string_buffer(size.value)
        code = query(0, 0x100, None, buf, ctypes.byref(size))  # Include interfaces without addresses.
        if code != 111 or size.value <= len(buf):  # ERROR_BUFFER_OVERFLOW
            break
    if code:
        raise RuntimeError("Could not verify the VM network interfaces")
    current = ctypes.cast(buf, ctypes.POINTER(Adapter))
    loopback = False
    while current:
        row = current.contents
        if row.length < ctypes.sizeof(Adapter):
            raise RuntimeError("Incomplete VM network information")
        if row.kind == 24:  # IF_TYPE_SOFTWARE_LOOPBACK
            loopback |= row.status == 1
        elif row.status not in (2, 7):  # Down or lower layer down.
            raise RuntimeError("Use a disposable VM with its network disconnected")
        current = row.next
    if not loopback:
        raise RuntimeError("The VM needs a loopback interface")


def environment(root, node, git, scenario, url):
    home = root.parent.parent
    system = Path(os.environ["SystemRoot"])
    system32 = system / "System32"
    ps = system32 / "WindowsPowerShell/v1.0"
    if not (ps / "powershell.exe").is_file():
        raise RuntimeError("Windows PowerShell is required")
    return {
        "TERAX_BENCH_ROOT": str(root), "TERAX_BENCH_ISOLATED": "1",
        "TERAX_BENCH_SCENARIO": json.dumps(scenario), "TERAX_BENCH_REPORT_URL": url,
        "WEBVIEW2_USER_DATA_FOLDER": str(root / "webview2"),
        "USERPROFILE": str(home), "HOME": str(home),
        "LOCALAPPDATA": str(home / "AppData/Local"), "APPDATA": str(home / "AppData/Roaming"),
        "TEMP": str(root / "tmp"), "TMP": str(root / "tmp"),
        "WINDIR": str(system), "SystemRoot": str(system), "COMSPEC": str(system32 / "cmd.exe"),
        "PATH": os.pathsep.join(map(str, (system32, ps, node.parent, git.parent))),
        "PATHEXT": ".COM;.EXE;.BAT;.CMD",
    }
