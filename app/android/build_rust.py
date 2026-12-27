"""Build the Android arm64 client library with the NDK selected by Gradle."""
import os
from pathlib import Path
import shutil
import subprocess
import sys


def build(ndk, profile):
    root = Path(__file__).resolve().parents[2]
    host = {"win32": "windows", "linux": "linux", "darwin": "darwin"}[sys.platform]
    tools = Path(ndk) / "toolchains" / "llvm" / "prebuilt" / (host + "-x86_64") / "bin"
    target = "aarch64-linux-android"
    suffix = ".cmd" if host == "windows" else ""
    cc = str(tools / (target + "30-clang" + suffix))
    env = dict(os.environ, ANDROID_NDK_HOME=str(ndk), ANDROID_PLATFORM="30",
               CMAKE_GENERATOR="Ninja", CC_aarch64_linux_android=cc,
               CXX_aarch64_linux_android=str(tools / (target + "30-clang++" + suffix)),
               AR_aarch64_linux_android=str(tools / ("llvm-ar.exe" if host == "windows" else "llvm-ar")),
               CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=cc)
    sdk = Path(os.environ.get("ANDROID_HOME", Path(ndk).parent.parent))
    cmakes = sorted((sdk / "cmake").glob("*/bin"))
    if cmakes:
        env["PATH"] = str(cmakes[-1]) + os.pathsep + env["PATH"]
    cmd = ["cargo", "build", "--locked", "-p", "wd-ffi", "--target", target,
           "--target-dir", str(root / "target")]
    if profile == "release":
        cmd.append("--release")
    subprocess.run(cmd, check=True, env=env, cwd=root)
    dest = root / "app" / "android" / "app" / "src" / "main" / "jniLibs" / "arm64-v8a"
    dest.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(root / "target" / target / profile / "libwd_ffi.so", dest / "libwd_ffi.so")


if __name__ == "__main__":
    build(sys.argv[1], sys.argv[2])
