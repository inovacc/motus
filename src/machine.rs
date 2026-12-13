//! Which Windows the agent runs on, in one line (M-56): `motus system` prints it, and it closes the
//! agent's system message so it plans for the system in front of it (Windows 10 or 11 Settings,
//! Control Panel paths). Read from Windows with no network; the machine's maker and model are used
//! to tell a virtual machine and are never part of the line (the line itself goes to the model, and
//! with prompt recording on, into the record).

use win32::system::WindowsVersion;

/// The first build of Windows 11: Windows still calls itself "Windows 10" in `ProductName`.
const WINDOWS_11_BUILD: u32 = 22000;

/// The line for this machine.
pub fn line() -> String {
    describe(
        &win32::system::windows_version(),
        // The machine's, not this program's: an x64 Motus emulated on ARM64 says ARM64 (Codex).
        win32::system::native_architecture().unwrap_or(std::env::consts::ARCH),
        win32::system::interface_language().as_deref(),
    )
}

/// The line from what was read: the product with its true Windows number, the version, the build
/// and revision, the architecture, the interface language, and whether this is a virtual machine.
/// A value that could not be read is left out.
pub fn describe(version: &WindowsVersion, arch: &str, language: Option<&str>) -> String {
    let mut parts = vec![product(version)];
    if let Some(display) = &version.display_version {
        parts.push(format!("version {display}"));
    }
    match (version.build, version.revision) {
        (Some(build), Some(revision)) => parts.push(format!("build {build}.{revision}")),
        (Some(build), None) => parts.push(format!("build {build}")),
        _ => {}
    }
    parts.push(arch.to_owned());
    if let Some(language) = language {
        parts.push(format!("interface language {language}"));
    }
    parts.push(match hypervisor(version) {
        Some(name) => format!("a virtual machine ({name})"),
        None => "not a known virtual machine".to_owned(),
    });
    format!("This machine: {}.", parts.join(", "))
}

/// Windows's product name, with "Windows 10" made "Windows 11" from build 22000 on.
fn product(version: &WindowsVersion) -> String {
    let name = version.product.as_deref().unwrap_or("Windows");
    match (name.strip_prefix("Windows 10"), version.build) {
        (Some(rest), Some(build)) if build >= WINDOWS_11_BUILD => format!("Windows 11{rest}"),
        _ => name.to_owned(),
    }
}

/// The hypervisor a virtual machine's firmware names as its maker or model; `None` for any other
/// machine. A hypervisor present on a physical machine (Hyper-V with virtualization-based
/// security) does not count: only the firmware says whether this machine is virtual.
fn hypervisor(version: &WindowsVersion) -> Option<&'static str> {
    let maker = version.firmware_maker.as_deref().unwrap_or_default();
    let model = version.firmware_model.as_deref().unwrap_or_default();
    let has = |text: &str, word: &str| text.to_lowercase().contains(word);
    if maker == "Microsoft Corporation" && model == "Virtual Machine" {
        Some("Hyper-V")
    } else if has(maker, "vmware") || has(model, "vmware") {
        Some("VMware")
    } else if has(maker, "innotek") || has(model, "virtualbox") {
        Some("VirtualBox")
    } else if has(maker, "qemu") || has(model, "kvm") {
        Some("QEMU/KVM")
    } else if has(maker, "xen") {
        Some("Xen")
    } else if has(maker, "parallels") {
        Some("Parallels")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(product: &str, build: u32, maker: &str, model: &str) -> WindowsVersion {
        WindowsVersion {
            product: Some(product.to_owned()),
            display_version: Some("24H2".to_owned()),
            build: Some(build),
            revision: Some(7),
            firmware_maker: Some(maker.to_owned()),
            firmware_model: Some(model.to_owned()),
        }
    }

    /// Windows 11 still names itself Windows 10: the build decides, at 22000 and one before.
    #[test]
    fn the_build_tells_windows_11_from_windows_10() {
        let eleven = version("Windows 10 Pro", 22000, "Maker", "Model");
        let ten = version("Windows 10 Pro", 21999, "Maker", "Model");
        let line = describe(&eleven, "x86_64", Some("es-ES"));
        assert_eq!(
            line,
            "This machine: Windows 11 Pro, version 24H2, build 22000.7, x86_64, interface language es-ES, not a known virtual machine."
        );
        assert!(describe(&ten, "x86_64", None).starts_with("This machine: Windows 10 Pro,"));
    }

    /// The firmware names the hypervisor; the maker and model never reach the line.
    #[test]
    fn a_virtual_machine_is_told_from_its_firmware() {
        let hyper_v = version(
            "Windows 10 Pro",
            19045,
            "Microsoft Corporation",
            "Virtual Machine",
        );
        let line = describe(&hyper_v, "x86_64", None);
        assert!(line.ends_with("a virtual machine (Hyper-V)."), "{line}");
        assert!(!line.contains("Microsoft Corporation"), "{line}");
        let vmware = version("Windows 10 Pro", 19045, "VMware, Inc.", "VMware20,1");
        assert!(describe(&vmware, "x86_64", None).contains("(VMware)"));
        let surface = version(
            "Windows 10 Pro",
            26100,
            "Microsoft Corporation",
            "Surface Pro",
        );
        assert!(describe(&surface, "aarch64", None).contains("not a known virtual machine"));
    }

    /// What could not be read is left out, not guessed.
    #[test]
    fn values_that_were_not_read_are_left_out() {
        let line = describe(&WindowsVersion::default(), "x86_64", None);
        assert_eq!(
            line,
            "This machine: Windows, x86_64, not a known virtual machine."
        );
    }
}
