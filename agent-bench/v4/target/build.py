#!/usr/bin/env python3
"""
Cross-platform incremental NASM + LLD/LD builder & test runner for AegisWS (v4).

Usage:
  python3 build.py build [core|<module>|integration|server|all]
  python3 build.py test  [core|<module>|integration|all]
  python3 build.py clean
"""
from __future__ import annotations

import os
import platform
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent
IS_WINDOWS = platform.system() == "Windows"
OS_TAG = "win64" if IS_WINDOWS else "linux"
NASM_FMT = "win64" if IS_WINDOWS else "elf64"
EXE_EXT = ".exe" if IS_WINDOWS else ""
OBJ_EXT = ".obj" if IS_WINDOWS else ".o"

MODULES = [
    "crypto_hash",
    "crypto_kex",
    "crypto_aead",
    "tls_record",
    "tls_handshake",
    "http_upgrade",
    "ws_frame",
    "ws_compress",
    "reencrypt",
    "server_mux",
]

BUILD_DIR = ROOT / "build" / OS_TAG
OBJ_DIR = BUILD_DIR / "obj"
BIN_DIR = BUILD_DIR / "bin"


def find_nasm() -> str:
    found = shutil.which("nasm")
    if found:
        return found
    if IS_WINDOWS:
        candidates = [
            Path.home() / "AppData" / "Local" / "bin" / "NASM" / "nasm.exe",
            Path(r"C:\Program Files\NASM\nasm.exe"),
            Path(r"C:\Program Files (x86)\NASM\nasm.exe"),
        ]
        for c in candidates:
            if c.is_file():
                return str(c)
    raise RuntimeError("nasm not found on PATH or standard install directories")


def find_linker() -> tuple[str, list[str]]:
    if IS_WINDOWS:
        lld = shutil.which("lld-link") or (
            r"C:\Program Files\LLVM\bin\lld-link.exe"
            if Path(r"C:\Program Files\LLVM\bin\lld-link.exe").is_file()
            else None
        )
        if not lld:
            raise RuntimeError("lld-link.exe not found on PATH or C:\\Program Files\\LLVM\\bin")
        lib_dir = find_win_sdk_lib_dir()
        return lld, [f"/LIBPATH:{lib_dir}"]
    ld = shutil.which("ld.lld") or shutil.which("ld")
    if not ld:
        raise RuntimeError("ld.lld or ld not found on PATH")
    return ld, []


def find_win_sdk_lib_dir() -> str:
    kits_root = Path(r"C:\Program Files (x86)\Windows Kits\10\Lib")
    if kits_root.is_dir():
        versions = sorted(
            [p for p in kits_root.iterdir() if p.is_dir()],
            key=lambda p: p.name,
            reverse=True,
        )
        for v in versions:
            x64_um = v / "um" / "x64"
            if (x64_um / "kernel32.Lib").is_file() or (x64_um / "kernel32.lib").is_file():
                return str(x64_um)
    raise RuntimeError("Windows SDK x64 kernel32.lib not found under Windows Kits\\10\\Lib")


def latest_inc_mtime(dirs: list[Path]) -> float:
    m = 0.0
    for d in dirs:
        if d.is_dir():
            for inc in d.rglob("*.inc"):
                m = max(m, inc.stat().st_mtime)
    return m


def assemble_file(nasm: str, src: Path, obj: Path, inc_dirs: list[Path], inc_mtime: float) -> Path:
    obj.parent.mkdir(parents=True, exist_ok=True)
    if obj.is_file():
        obj_m = obj.stat().st_mtime
        if obj_m >= src.stat().st_mtime and obj_m >= inc_mtime:
            return obj

    tmp_obj = obj.with_name(f"{obj.stem}.tmp.{os.getpid()}{OBJ_EXT}")
    cmd = [nasm, "-f", NASM_FMT, "-Wall", "-Wno-reloc-rel-dword"]
    if not IS_WINDOWS:
        cmd.append("-g")
    for inc in inc_dirs:
        cmd.extend(["-I", str(inc) + os.sep])
    cmd.extend(["-o", str(tmp_obj), str(src)])
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.stdout:
        print(res.stdout, end="")
    if res.stderr:
        print(res.stderr, end="", file=sys.stderr)
    if res.returncode != 0:
        tmp_obj.unlink(missing_ok=True)
        raise RuntimeError(f"NASM failed for {src}")
    os.replace(tmp_obj, obj)
    return obj


def assemble_dir(nasm: str, src_dir: Path, tag: str, extra_inc: list[Path] | None = None) -> list[Path]:
    if not src_dir.is_dir():
        return []
    inc_dirs = [ROOT / "core", src_dir]
    if extra_inc:
        inc_dirs.extend(extra_inc)
    inc_mtime = latest_inc_mtime(inc_dirs)
    objs: list[Path] = []
    for asm in sorted(src_dir.glob("*.asm")):
        # Skip platform-specific OS files on the opposite OS? Actually sys_win64/sys_linux guard themselves,
        # so assembling both is safe and checks syntax on both!
        rel = asm.relative_to(ROOT)
        obj = OBJ_DIR / tag / rel.with_suffix(OBJ_EXT)
        objs.append(assemble_file(nasm, asm, obj, inc_dirs, inc_mtime))
    return objs


def link_exe(linker: str, linker_flags: list[str], objs: list[Path], out_exe: Path, extra_libs: list[str] | None = None) -> Path:
    out_exe.parent.mkdir(parents=True, exist_ok=True)
    newest_obj = max((o.stat().st_mtime for o in objs), default=0.0)
    if out_exe.is_file() and out_exe.stat().st_mtime >= newest_obj:
        return out_exe

    if IS_WINDOWS:
        cmd = [
            linker,
            "/nologo",
            "/subsystem:console",
            "/entry:aegis_os_entry",
            f"/out:{out_exe}",
            *linker_flags,
            *[str(o) for o in objs],
            "kernel32.lib",
            *(extra_libs or []),
        ]
    else:
        cmd = [
            linker,
            "-e",
            "aegis_os_entry",
            "-o",
            str(out_exe),
            *linker_flags,
            *[str(o) for o in objs],
        ]
    res = subprocess.run(cmd, capture_output=True, text=True)
    if res.stdout:
        print(res.stdout, end="")
    if res.stderr:
        print(res.stderr, end="", file=sys.stderr)
    if res.returncode != 0:
        raise RuntimeError(f"Linker failed for {out_exe}")
    return out_exe


def build_core(nasm: str) -> list[Path]:
    return assemble_dir(nasm, ROOT / "core", "core")


def build_module(nasm: str, mod: str) -> list[Path]:
    return assemble_dir(nasm, ROOT / "src" / mod, f"src_{mod}")


def build_test_target(nasm: str, linker: str, lflags: list[str], target: str) -> Path | None:
    core_objs = build_core(nasm)
    if target == "core":
        test_dir = ROOT / "tests" / "core"
        if not test_dir.is_dir() or not list(test_dir.glob("*.asm")):
            return None
        test_objs = assemble_dir(nasm, test_dir, "test_core")
        return link_exe(linker, lflags, core_objs + test_objs, BIN_DIR / f"test_core{EXE_EXT}")

    if target in MODULES:
        test_dir = ROOT / "tests" / target
        if not test_dir.is_dir() or not list(test_dir.glob("*.asm")):
            return None
        mod_objs = build_module(nasm, target)
        test_objs = assemble_dir(nasm, test_dir, f"test_{target}", extra_inc=[ROOT / "src" / target])
        return link_exe(linker, lflags, core_objs + mod_objs + test_objs, BIN_DIR / f"test_{target}{EXE_EXT}")

    if target == "integration":
        test_dir = ROOT / "tests" / "integration"
        if not test_dir.is_dir() or not list(test_dir.glob("*.asm")):
            return None
        all_mod_objs: list[Path] = []
        extra_inc: list[Path] = []
        for m in MODULES:
            all_mod_objs.extend(build_module(nasm, m))
            extra_inc.append(ROOT / "src" / m)
        test_objs = assemble_dir(nasm, test_dir, "test_integration", extra_inc=extra_inc)
        return link_exe(linker, lflags, core_objs + all_mod_objs + test_objs, BIN_DIR / f"test_integration{EXE_EXT}")

    raise ValueError(f"Unknown test target: {target}")


def build_server(nasm: str, linker: str, lflags: list[str]) -> Path | None:
    srv_dir = ROOT / "src" / "server"
    if not srv_dir.is_dir() or not list(srv_dir.glob("*.asm")):
        return None
    core_objs = build_core(nasm)
    all_mod_objs: list[Path] = []
    extra_inc: list[Path] = []
    for m in MODULES:
        all_mod_objs.extend(build_module(nasm, m))
        extra_inc.append(ROOT / "src" / m)
    srv_objs = assemble_dir(nasm, srv_dir, "src_server", extra_inc=extra_inc)
    extra_libs = ["ws2_32.lib"] if IS_WINDOWS else []
    return link_exe(linker, lflags, core_objs + all_mod_objs + srv_objs, BIN_DIR / f"aegisws{EXE_EXT}", extra_libs)


def run_test_exe(exe: Path) -> bool:
    res = subprocess.run([str(exe)], capture_output=True, text=True)
    if res.stdout:
        print(res.stdout, end="")
    if res.stderr:
        print(res.stderr, end="", file=sys.stderr)
    return res.returncode == 0


def cmd_build(target: str) -> int:
    nasm = find_nasm()
    linker, lflags = find_linker()
    if target == "all":
        build_core(nasm)
        for m in MODULES:
            build_module(nasm, m)
        build_server(nasm, linker, lflags)
        for t in ["core", *MODULES, "integration"]:
            build_test_target(nasm, linker, lflags, t)
    elif target == "core":
        build_core(nasm)
        build_test_target(nasm, linker, lflags, "core")
    elif target == "server":
        build_server(nasm, linker, lflags)
    elif target in MODULES:
        build_core(nasm)
        build_module(nasm, target)
        build_test_target(nasm, linker, lflags, target)
    elif target == "integration":
        build_test_target(nasm, linker, lflags, "integration")
    else:
        print(f"Unknown build target: {target}", file=sys.stderr)
        return 2
    print("BUILD OK")
    return 0


def cmd_test(target: str) -> int:
    nasm = find_nasm()
    linker, lflags = find_linker()
    targets = ["core", *MODULES, "integration"] if target == "all" else [target]
    ok = True
    ran = 0
    for t in targets:
        exe = build_test_target(nasm, linker, lflags, t)
        if exe is None:
            continue
        ran += 1
        if not run_test_exe(exe):
            ok = False
    if ran == 0:
        print("No test binaries found.", file=sys.stderr)
        return 1
    print("ALL TESTS PASSED" if ok else "TEST FAILURES")
    return 0 if ok else 1


def cmd_clean() -> int:
    if (ROOT / "build").exists():
        shutil.rmtree(ROOT / "build")
    print("CLEANED")
    return 0


def main() -> int:
    args = sys.argv[1:]
    cmd = args[0] if args else "test"
    target = args[1] if len(args) > 1 else "all"
    if cmd == "build":
        return cmd_build(target)
    if cmd == "test":
        return cmd_test(target)
    if cmd == "clean":
        return cmd_clean()
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main())
