//! Puts the AutoItX library beside `motus.exe`: it travels with Motus (vendor/autoitx/README.md).

use std::path::PathBuf;

fn main() {
    let name = "AutoItX3_x64.dll";
    let from = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/autoitx")
        .join(name);
    println!("cargo:rerun-if-changed={}", from.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // OUT_DIR is under <target>/<profile>/build/, at a depth that differs between Cargo versions;
    // the program is written in the folder that holds `build`.
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    let profile = out
        .ancestors()
        .find(|folder| folder.file_name().is_some_and(|name| name == "build"))
        .and_then(std::path::Path::parent)
        .expect("OUT_DIR is under <profile>/build");
    let beside = profile.join(name);
    std::fs::copy(&from, &beside)
        .unwrap_or_else(|error| panic!("copy {} to {}: {error}", from.display(), beside.display()));
}
