fn main() {
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap();
    println!("cargo:rustc-check-cfg=cfg(native_pipewire)");
    if os == "linux" {
        println!("cargo:rerun-if-changed=src/pipewire.c");
        println!("cargo:rerun-if-env-changed=WD_PIPEWIRE_INCLUDE");
        let mut build = cc::Build::new();
        if let Some(dir) = std::env::var_os("WD_PIPEWIRE_INCLUDE") {
            let dir = std::path::PathBuf::from(dir);
            build
                .include(dir.join("pipewire-0.3"))
                .include(dir.join("spa-0.2"));
            println!("cargo:rustc-link-lib=pipewire-0.3");
        } else if let Ok(pw) = pkg_config::Config::new()
            .atleast_version("0.3.50")
            .probe("libpipewire-0.3")
        {
            build.includes(pw.include_paths);
        } else {
            println!("cargo:warning=PipeWire development headers unavailable, using pw-cat/pacat");
            return;
        }
        build
            .file("src/pipewire.c")
            .std("gnu11")
            .compile("wd_pipewire");
        println!("cargo:rustc-cfg=native_pipewire");
    }
    if os == "windows" || os == "android" {
        let cpp = os == "windows";
        let file = if cpp {
            "src/windows.cpp"
        } else {
            "src/android.c"
        };
        println!("cargo:rerun-if-changed={file}");
        cc::Build::new()
            .cpp(cpp)
            .std(if cpp { "c++17" } else { "c11" })
            .file(file)
            .compile("wd_device");
        if os == "windows" {
            for lib in [
                "ole32",
                "runtimeobject",
                "mmdevapi",
                "user32",
                "uuid",
                "ksuser",
            ] {
                println!("cargo:rustc-link-lib={lib}");
            }
        } else {
            println!("cargo:rustc-link-lib=aaudio");
        }
    }
}
