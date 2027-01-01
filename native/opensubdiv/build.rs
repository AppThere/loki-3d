//! Compiles OpenSubdiv's CPU refiner (Sdc, Vtr and Far from vendor/) and the C binding in src/capi.cpp into one static
//! library, with the target's own C++ compiler: the host's on the desktops, the NDK's (through cargo-ndk, or the
//! wrappers scripts/build-android.sh makes) for Android. No CMake, no GPU back ends, no code generation.

use std::path::Path;
use std::{env, fs};

fn sources(dir: &Path, into: &mut Vec<std::path::PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "cpp") {
            into.push(path);
        }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let vendor = Path::new("vendor/opensubdiv");
    let mut files = vec![vendor.join("version.cpp"), Path::new("src/capi.cpp").to_path_buf()];
    for part in ["sdc", "vtr", "far"] {
        sources(&vendor.join(part), &mut files)?;
    }
    files.sort();

    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let mut build = cc::Build::new();
    build.cpp(true).std("c++14").include("vendor").files(&files).warnings(false).cpp_link_stdlib(None);
    if target_env == "msvc" {
        build.define("_CRT_SECURE_NO_WARNINGS", None).define("NOMINMAX", None).define("_USE_MATH_DEFINES", None);
    }
    build.compile("l3d_opensubdiv");

    // The C++ runtime, linked the way each platform ships it. Android links it statically, so the APK needs no
    // libc++_shared.so beside the engine.
    match (os.as_str(), target_env.as_str()) {
        ("android", _) => {
            println!("cargo:rustc-link-lib=c++_static");
            println!("cargo:rustc-link-lib=c++abi");
        }
        ("macos" | "ios" | "freebsd" | "openbsd", _) => println!("cargo:rustc-link-lib=c++"),
        (_, "msvc") => {}
        _ => println!("cargo:rustc-link-lib=stdc++"),
    }
    println!("cargo:rerun-if-changed=src/capi.cpp");
    println!("cargo:rerun-if-changed=vendor");
    Ok(())
}
