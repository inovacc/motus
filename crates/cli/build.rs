//! Puts the AutoItX library beside `motus.exe`: it travels with Motus (vendor/autoitx/README.md).
//! And gives `motus.exe` a version resource named "Motus": Windows names the sender of the tray's
//! notification by its FileDescription, and by the file name, `motus.exe`, without one (M-44).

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
    version_resource(&out);
}

/// Writes and links the version resource: FileDescription and ProductName "Motus", the package's
/// version. Without the Windows SDK's resource compiler the program is still built, with a
/// warning, and its notifications are sent as `motus.exe`.
fn version_resource(out: &std::path::Path) {
    let part = |name: &str| std::env::var(name).unwrap_or_else(|_| "0".into());
    let (major, minor, patch) = (
        part("CARGO_PKG_VERSION_MAJOR"),
        part("CARGO_PKG_VERSION_MINOR"),
        part("CARGO_PKG_VERSION_PATCH"),
    );
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let rc = out.join("motus.rc");
    let text = format!(
        "1 VERSIONINFO\n\
         FILEVERSION {major},{minor},{patch},0\n\
         PRODUCTVERSION {major},{minor},{patch},0\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         BEGIN\n\
         \x20 BLOCK \"StringFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   BLOCK \"040904B0\"\n\
         \x20   BEGIN\n\
         \x20     VALUE \"CompanyName\", \"Inovacc\"\n\
         \x20     VALUE \"FileDescription\", \"Motus\"\n\
         \x20     VALUE \"FileVersion\", \"{version}\"\n\
         \x20     VALUE \"InternalName\", \"motus\"\n\
         \x20     VALUE \"OriginalFilename\", \"motus.exe\"\n\
         \x20     VALUE \"ProductName\", \"Motus\"\n\
         \x20     VALUE \"ProductVersion\", \"{version}\"\n\
         \x20   END\n\
         \x20 END\n\
         \x20 BLOCK \"VarFileInfo\"\n\
         \x20 BEGIN\n\
         \x20   VALUE \"Translation\", 0x409, 1200\n\
         \x20 END\n\
         END\n"
    );
    std::fs::write(&rc, text).unwrap_or_else(|error| panic!("write {}: {error}", rc.display()));
    match embed_resource::compile(&rc, embed_resource::NONE) {
        embed_resource::CompilationResult::Failed(why) => {
            panic!("the version resource did not compile: {why}")
        }
        embed_resource::CompilationResult::NotAttempted(why) => {
            println!(
                "cargo:warning=motus.exe has no version resource ({why}); its notifications say motus.exe"
            );
        }
        _ => {}
    }
}
