"""Build both ARM libraries using Gradle's NDK. Opus links statically."""
import hashlib
import os
import shutil
import urllib.request
import zipfile
from pathlib import Path
import subprocess
import sys

root = Path(__file__).resolve().parents[2]
ndk, profile = sys.argv[1:]
sdk = Path(os.environ.get("ANDROID_HOME", Path(ndk).parent.parent))
env = dict(os.environ, ANDROID_NDK_HOME=ndk, ANDROID_PLATFORM="30",
           CMAKE_GENERATOR="Ninja")
cmakes = sorted((sdk / "cmake").glob("*/bin"))
if cmakes:
    env["PATH"] = str(cmakes[-1]) + os.pathsep + env["PATH"]
dest = root / "app/android/app/src/main/jniLibs"
cmd = ["cargo", "ndk", "--platform", "30", "-t", "armeabi-v7a", "-t", "arm64-v8a",
       "-o", str(dest), "build", "--locked", "-p", "wd-ffi", "-p", "wd-doctor"]
if profile == "release":
    cmd.append("--release")
subprocess.run(cmd, check=True, env=env, cwd=root)

# Oboe is published as Prefab, so copying the AAR as a normal Java dependency
# would omit its shared libraries. Pin the archive before unpacking any code.
archive = root / "target/oboe-1.9.3.aar"
archive.parent.mkdir(exist_ok=True)
digest = "5125d71f037e187c61d1b214eff9422723496d78136552fe90198f9077e0ae3b"
if not archive.exists():
    urllib.request.urlretrieve(
        "https://dl.google.com/dl/android/maven2/com/google/oboe/oboe/1.9.3/oboe-1.9.3.aar",
        archive)
if hashlib.sha256(archive.read_bytes()).hexdigest() != digest:
    raise ValueError(f"Invalid Oboe archive, remove {archive} and retry")
sysroot = next(Path(ndk).glob("toolchains/llvm/prebuilt/*/sysroot/usr/lib"))
with zipfile.ZipFile(archive) as aar:
    for abi, triple in (("arm64-v8a", "aarch64-linux-android"),
                        ("armeabi-v7a", "arm-linux-androideabi")):
        lib = f"prefab/modules/oboe/libs/android.{abi}/liboboe.so"
        (dest / abi / "liboboe.so").write_bytes(aar.read(lib))
        shutil.copy2(sysroot / triple / "libc++_shared.so", dest / abi)
