//! Facts about the machine that the rest of Motus asks for: free disk space, and which Windows
//! this is (M-56).

use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Globalization::{GetUserDefaultUILanguage, LCIDToLocaleName};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW};
use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{
    GetNativeSystemInfo, PROCESSOR_ARCHITECTURE_AMD64, PROCESSOR_ARCHITECTURE_ARM64,
    PROCESSOR_ARCHITECTURE_INTEL, SYSTEM_INFO,
};
use windows::core::{HSTRING, PCWSTR};

/// Which Windows this is, as Windows keeps it in the registry, read once with no network. Every
/// field is `None` when its value cannot be read. `product` is Windows's own name, which says
/// "Windows 10" on Windows 11 too: the build tells them apart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WindowsVersion {
    /// `ProductName`, for example "Windows 10 Pro".
    pub product: Option<String>,
    /// `DisplayVersion`, for example "24H2".
    pub display_version: Option<String>,
    /// `CurrentBuild`, for example 26100.
    pub build: Option<u32>,
    /// `UBR`, the update revision after the build.
    pub revision: Option<u32>,
    /// The machine's maker and model as its firmware gives them: a virtual machine names its
    /// hypervisor there.
    pub firmware_maker: Option<String>,
    pub firmware_model: Option<String>,
}

const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const BIOS: &str = r"HARDWARE\DESCRIPTION\System\BIOS";

/// Reads [`WindowsVersion`] from `HKEY_LOCAL_MACHINE`.
pub fn windows_version() -> WindowsVersion {
    WindowsVersion {
        product: machine_text(CURRENT_VERSION, "ProductName"),
        display_version: machine_text(CURRENT_VERSION, "DisplayVersion"),
        build: machine_text(CURRENT_VERSION, "CurrentBuild").and_then(|b| b.trim().parse().ok()),
        revision: machine_number(CURRENT_VERSION, "UBR"),
        firmware_maker: machine_text(BIOS, "SystemManufacturer"),
        firmware_model: machine_text(BIOS, "SystemProductName"),
    }
}

/// The machine's processor architecture as Windows gives it to every program, emulated or not:
/// "x86_64", "aarch64" or "x86"; `None` for any other.
pub fn native_architecture() -> Option<&'static str> {
    let mut info = SYSTEM_INFO::default();
    // SAFETY: `info` is a writable SYSTEM_INFO the call fills.
    unsafe { GetNativeSystemInfo(&mut info) };
    // SAFETY: the union's struct form is the one GetNativeSystemInfo documents and fills.
    let architecture = unsafe { info.Anonymous.Anonymous.wProcessorArchitecture };
    match architecture {
        PROCESSOR_ARCHITECTURE_AMD64 => Some("x86_64"),
        PROCESSOR_ARCHITECTURE_ARM64 => Some("aarch64"),
        PROCESSOR_ARCHITECTURE_INTEL => Some("x86"),
        _ => None,
    }
}

/// The language of the person's Windows interface, as a locale name ("en-US"); `None` when it
/// cannot be read.
pub fn interface_language() -> Option<String> {
    // SAFETY: no arguments; returns the user's UI language id.
    let language = unsafe { GetUserDefaultUILanguage() };
    let mut name = [0u16; 85];
    // SAFETY: `name` is a writable buffer of LOCALE_NAME_MAX_LENGTH units; the call writes at
    // most that many, the NUL included, and returns the count written (0 on failure).
    let written = unsafe { LCIDToLocaleName(u32::from(language), Some(&mut name), 0) };
    let written = usize::try_from(written).ok().filter(|n| *n > 1)?;
    Some(String::from_utf16_lossy(&name[..written - 1]))
}

/// A `REG_SZ` value under `HKEY_LOCAL_MACHINE\<key>`; `None` when absent or unreadable.
fn machine_text(key: &str, value: &str) -> Option<String> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut bytes = 0u32;
    // SAFETY: a size query: no buffer, `bytes` receives the size the value needs.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut bytes),
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let mut wide = vec![0u16; (bytes as usize).div_ceil(2)];
    // SAFETY: `wide` holds at least `bytes` bytes, the size the query above reported.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(wide.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if code != ERROR_SUCCESS {
        return None;
    }
    let end = wide.iter().position(|&u| u == 0).unwrap_or(wide.len());
    let text = String::from_utf16_lossy(&wide[..end]).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// A `REG_DWORD` value under `HKEY_LOCAL_MACHINE\<key>`; `None` when absent or unreadable.
fn machine_number(key: &str, value: &str) -> Option<u32> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut number = 0u32;
    let mut bytes = std::mem::size_of::<u32>() as u32;
    // SAFETY: `number` is a writable u32 and `bytes` says so; RRF_RT_REG_DWORD writes 4 bytes.
    let code = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &key,
            &value,
            RRF_RT_REG_DWORD,
            None,
            Some((&mut number as *mut u32).cast()),
            Some(&mut bytes),
        )
    };
    (code == ERROR_SUCCESS).then_some(number)
}

/// Bytes available to the current user on the volume holding `path`, or on the volume of its
/// nearest existing ancestor when `path` itself does not exist yet. `None` when no ancestor
/// exists (for example a drive letter that is not mounted), the path holds a NUL code unit (the
/// API would read the name only up to it), or the call fails.
pub fn free_disk_space(path: &Path) -> Option<u64> {
    if path.as_os_str().encode_wide().any(|unit| unit == 0) {
        return None;
    }
    let mut existing = path;
    while !existing.exists() {
        existing = existing.parent()?;
    }
    let wide: Vec<u16> = existing
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated and lives through the call; `available` is a live u64
    // the call writes to; the two optional out-pointers are null, which the API allows.
    unsafe { GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut available), None, None) }.ok()?;
    Some(available)
}

/// Whether drive `letter` is a fixed disk of this machine (GetDriveTypeW DRIVE_FIXED, 3): not a
/// network drive, a removable one, an optical one, or a letter nothing is mounted on (BUG-174).
/// A drive substituted for a local folder answers as that folder's drive.
pub fn drive_is_fixed(letter: char) -> bool {
    const DRIVE_FIXED: u32 = 3;
    if !letter.is_ascii_alphabetic() {
        return false;
    }
    let root: Vec<u16> = format!("{letter}:\\")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: `root` is NUL-terminated and lives through the call, which only reads it.
    let kind = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
    kind == DRIVE_FIXED
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BUG-174: the system drive is fixed; a letter that is not one, and a drive letter no volume
    /// is likely mounted on, are not.
    #[test]
    fn the_system_drive_is_fixed() {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let letter = system.chars().next().expect("letter");
        assert!(drive_is_fixed(letter), "{system}");
        assert!(!drive_is_fixed('1'));
        assert!(!drive_is_fixed(':'));
    }

    /// The keys every Windows keeps: a product name and a build. What they hold is not asserted
    /// (it is this machine's), only that they were read.
    #[test]
    fn this_windows_names_its_product_and_build() {
        let version = windows_version();
        assert!(version.product.is_some(), "{version:?}");
        assert!(version.build.is_some_and(|b| b > 0), "{version:?}");
        assert!(native_architecture().is_some());
        let language = interface_language().expect("a UI language");
        assert!(language.contains('-') || language.len() == 2, "{language}");
    }

    #[test]
    fn the_system_drive_reports_free_space() {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let root = std::path::PathBuf::from(format!("{drive}\\"));
        let free = free_disk_space(&root).expect("the system drive answers");
        assert!(free > 0, "free space on {}: {free}", root.display());
    }

    #[test]
    fn a_path_that_does_not_exist_yet_uses_its_nearest_ancestor() {
        let missing = std::env::temp_dir()
            .join("motus-no-such-folder")
            .join("deeper");
        assert!(free_disk_space(&missing).is_some_and(|free| free > 0));
    }

    #[test]
    fn a_path_with_a_nul_reports_none() {
        use std::os::windows::ffi::OsStringExt;
        // `C:\` then NUL then more: cut at the NUL it would name the system drive's root.
        let units: Vec<u16> = "C:\\\0Windows".encode_utf16().collect();
        let path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&units));
        assert_eq!(free_disk_space(&path), None);
    }

    #[test]
    fn a_drive_that_is_not_there_reports_none_and_does_not_panic() {
        // Probe from the end of the alphabet for a letter with no volume.
        let unused = ('D'..='Z')
            .rev()
            .map(|letter| format!("{letter}:\\"))
            .find(|root| !Path::new(root).exists());
        if let Some(root) = unused {
            assert_eq!(free_disk_space(&Path::new(&root).join("nothing")), None);
        }
    }
}
