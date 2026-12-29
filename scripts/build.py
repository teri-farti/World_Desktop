"""Common release entry point for PowerShell and Bash."""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import zipfile

ROOT = Path(__file__).resolve().parents[1]
APP = ROOT / "app"
DIST = ROOT / "dist"
VERSION = next(line.split()[1].split("+")[0] for line in
               (APP / "pubspec.yaml").read_text().splitlines() if line.startswith("version:"))
if os.getenv("WD_VERSION", VERSION) != VERSION:
    raise ValueError("Release tag does not match pubspec.yaml")


def run(*args, cwd=ROOT):
    subprocess.run(args, cwd=cwd, check=True)


def flutter(*args):
    run(shutil.which("flutter") or "flutter", *args, cwd=APP)


def windows_runner(build):
    # Flutter writes the runner configuration before checking for VS's
    # bundled CMake. A standalone CMake can drive the same project.
    result = subprocess.run([shutil.which("flutter"), "build", "windows", "--release", "--no-pub"],
                            cwd=APP, stderr=subprocess.PIPE, text=True, errors="replace")
    if "Unable to find suitable Visual Studio toolchain" not in result.stderr:
        sys.stderr.write(result.stderr)
        result.check_returncode()
        return
    print("Using standalone CMake with Visual Studio 2022")
    run("cmake", "-S", APP / "windows", "-B", build, "-G", "Visual Studio 17 2022",
        "-A", "x64", "-DFLUTTER_TARGET_PLATFORM=windows-x64")
    run("cmake", "--build", build, "--config", "Release", "--target", "INSTALL")


def windows_bundle(bundle, release):
    # Use the redistributable DLLs from the installed Visual Studio toolchain.
    vs = Path(os.environ["ProgramFiles"]) / "Microsoft Visual Studio"
    crt = os.getenv("WD_CRT_DIR") or max(vs.glob("*/*/VC/Redist/MSVC/*/x64/*.CRT"),
                                        key=lambda p: p.parents[1].name)
    for dll in Path(crt).glob("*.dll"):
        shutil.copy2(dll, bundle)
    ffmpeg = bundle / "ffmpeg.exe"
    shutil.copy2(os.getenv("WD_FFMPEG") or shutil.which("ffmpeg.exe") or "ffmpeg.exe", ffmpeg)
    if ffmpeg.stat().st_size < 1_000_000:
        raise RuntimeError("Set WD_FFMPEG to a standalone executable, not a package manager shim")
    run(ffmpeg, "-hide_banner", "-version", cwd=bundle)
    shutil.copy2(release / "wd-doctor.exe", bundle)
    shutil.copy2(ROOT / "packaging/windows/download.ps1", bundle)
    if (bundle / "extras").exists():
        raise RuntimeError("Use a clean release directory without runtime downloads")
    for required in ("vcruntime140.dll", "msvcp140.dll", "vcruntime140_1.dll",
                     "flutter_windows.dll", "wd_ffi.dll", "ffmpeg.exe", "data/app.so"):
        if not (bundle / required).is_file():
            raise FileNotFoundError(bundle / required)
    if (bundle / "wd_ffi.dll").read_bytes() != (release / "wd_ffi.dll").read_bytes():
        raise RuntimeError("Stale Rust DLL")
    run(bundle / "wd-doctor.exe", "--check-runtime", cwd=bundle)
    shutil.make_archive(str(DIST / f"WorldDesktop-{VERSION}-windows-x64-portable"), "zip", bundle)
    compiler = shutil.which("iscc") or next(
        p for base in (Path(os.environ["ProgramFiles(x86)"]), Path(os.environ["LOCALAPPDATA"]) / "Programs")
        if (p := base / "Inno Setup 6/ISCC.exe").exists())
    # Keep the last working setup until Inno finishes updating PE resources.
    with tempfile.TemporaryDirectory(dir=ROOT / "target") as staging:
        run(compiler, "/Q", "/O" + staging, "/DVersion=" + VERSION, ROOT / "packaging/windows/setup.iss")
        setup = Path(staging) / f"WorldDesktop-{VERSION}-windows-x64-setup.exe"
        setup.replace(DIST / setup.name)


def android_artifacts():
    out = APP / "build/app/outputs"
    targets = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
    bundle = out / "bundle/release/app-release.aab"
    libs = {"libflutter.so", "libapp.so", "libwd_ffi.so", "liboboe.so", "libc++_shared.so"}
    sdk = Path(os.environ["ANDROID_HOME"])
    signer = max((sdk / "build-tools").glob("*/apksigner.bat" if os.name == "nt" else "*/apksigner"))
    run("jarsigner", "-verify", bundle)
    with zipfile.ZipFile(bundle) as aab:
        if not any(n.startswith("META-INF/") and n.endswith((".RSA", ".DSA", ".EC"))
                   for n in aab.namelist()):
            raise RuntimeError("Unsigned AAB")
        for abi, triple in (("arm64-v8a", "aarch64-linux-android"),
                            ("armeabi-v7a", "armv7-linux-androideabi")):
            apk = out / f"flutter-apk/app-{abi}-release.apk"
            run(signer, "verify", apk)
            with zipfile.ZipFile(apk) as split:
                for lib in libs:
                    name = f"lib/{abi}/{lib}"
                    if not split.getinfo(name).file_size or not aab.getinfo("base/" + name).file_size:
                        raise RuntimeError(f"Empty {name}")
            shutil.copy2(apk, DIST / f"WorldDesktop-{VERSION}-android-{abi}.apk")
            shutil.copy2(targets / triple / "release/wd-doctor", DIST / f"wd-doctor-{abi}")
    shutil.copy2(bundle, DIST / f"WorldDesktop-{VERSION}-android.aab")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("target", choices=["windows", "linux", "android", "bridge", "server"])
    target = parser.parse_args().target
    DIST.mkdir(exist_ok=True)
    os.environ.pop("CARGO_BUILD_TARGET", None)
    if target == "server":
        run("cargo", "build", "--locked", "--release", "-p", "wd-signaling")
        return
    flutter("pub", "get", "--enforce-lockfile")
    # Release the reviewed, checked-in bindings on every platform.
    if target == "bridge":
        run(sys.executable, ROOT / "scripts/generate_bridge.py")
        return
    if target == "android":
        run("rustup", "target", "add", "aarch64-linux-android", "armv7-linux-androideabi")
        for kind in ("apk", "appbundle"):
            flutter("build", kind, "--release", "--no-pub", "--target-platform=android-arm,android-arm64",
                    *(["--split-per-abi"] if kind == "apk" else []))
        android_artifacts()
        return
    win = target == "windows"
    arm = platform.machine().lower() in ("arm64", "aarch64")
    if win and arm:
        raise SystemExit("Use an x64 Windows build host with the MSVC ARM64 tools for the optional check")
    arch = "aarch64" if arm else "x86_64"
    triple = arch + ("-pc-windows-msvc" if win else "-unknown-linux-gnu")
    packages = ["-p", "wd-ffi", "-p", "wd-doctor", "--locked", "--release"]
    if win and not arm:
        installed = subprocess.check_output(["rustup", "target", "list", "--installed"], text=True)
        if "aarch64-pc-windows-msvc" in installed:
            run("cargo", "check", "--target", "aarch64-pc-windows-msvc", *packages)
    run("cargo", "build", "--target", triple, "--target-dir", ROOT / "target", *packages)
    release = ROOT / "target" / triple / "release"
    lib = "wd_ffi.dll" if win else "libwd_ffi.so"
    os.environ["WD_FFI_LIBRARY"] = str(release / lib)
    build = APP / "build" / target / ("arm64" if arm else "x64")
    if win:
        windows_runner(build)
        windows_bundle(build / "runner/Release", release)
    else:
        flutter("build", target, "--release", "--no-pub")
        bundle = build / "release/bundle"
        shutil.copy2(release / "wd-doctor", bundle)
        run("bash", ROOT / "packaging/linux/package.sh", bundle)


if __name__ == "__main__":
    main()
