use std::env;
use std::path::PathBuf;
use std::process::Command;

fn find_clang() -> PathBuf {
    for candidate in [
        r"C:\Program Files\LLVM\bin\clang.exe",
        r"C:\Users\alfid\AppData\Local\Programs\Swift\Toolchains\6.4.1+Asserts\usr\bin\clang.exe",
        "clang",
        "clang.exe",
    ] {
        let p = PathBuf::from(candidate);
        if p.is_file() {
            return p;
        }
        if Command::new(candidate).arg("--version").output().is_ok() {
            return PathBuf::from(candidate);
        }
    }
    panic!("clang not found; needed to compile the firmware C parser host");
}

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let firmware_main = manifest.join("../firmware/main");
    let tests_c = manifest.join("c");
    let exe = out_dir.join(if cfg!(windows) {
        "host_parser.exe"
    } else {
        "host_parser"
    });

    let clang = find_clang();
    let status = Command::new(&clang)
        .args([
            "-std=c11",
            "-O0",
            "-Wall",
            "-Wextra",
            "-Wno-unused-parameter",
        ])
        .arg("-I")
        .arg(tests_c.join("include"))
        .arg("-I")
        .arg(&tests_c)
        .arg("-I")
        .arg(&firmware_main)
        .arg("-o")
        .arg(&exe)
        .arg(firmware_main.join("stream_proto.c"))
        .arg(firmware_main.join("stream_rx.c"))
        .arg(tests_c.join("host_light_model.c"))
        .arg(tests_c.join("freertos_stub.c"))
        .arg(tests_c.join("host_main.c"))
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn {}: {e}", clang.display()));

    if !status.success() {
        panic!("clang failed to compile firmware host parser");
    }

    println!("cargo:rerun-if-changed=c");
    println!("cargo:rerun-if-changed=../firmware/main/stream_proto.c");
    println!("cargo:rerun-if-changed=../firmware/main/stream_proto.h");
    println!("cargo:rerun-if-changed=../firmware/main/stream_rx.c");
    println!("cargo:rerun-if-changed=../firmware/main/stream_rx.h");
    println!("cargo:rustc-env=HOST_PARSER_EXE={}", exe.display());
}
