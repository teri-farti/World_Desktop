"""Regenerate the Flutter bridge from the repository root with FRB 2.11.1."""
from pathlib import Path
import os
import subprocess

root = Path(__file__).resolve().parents[1]
subprocess.run(["flutter_rust_bridge_codegen", "generate"], cwd=root / "app", check=True,
               env=dict(os.environ, RUSTC_BOOTSTRAP="wd_ffi"))
file = root / "core/wd-ffi/src/frb_generated.rs"
src = file.read_text(encoding="utf-8")
# The generator emits a panic for Rust -> Dart serialization of the sink itself.
# Our stream sink is an input handle only. Remove that unused implementation so
# any future attempt to return a sink is a compile-time error.
start = src.find("impl SseEncode for StreamSink<")
if start >= 0:
    end = src.index("\n}\n", start) + 3
    if "unimplemented!" not in src[start:end]:
        raise RuntimeError("Review updated StreamSink codec before modifying it")
    src = src[:start] + src[end:]
    file.write_text(src, encoding="utf-8")
subprocess.run(["cargo", "fmt", "--package", "wd-ffi"], cwd=root, check=True)
