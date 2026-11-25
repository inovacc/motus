//! Current-user-only local MCP named pipe.

use std::ffi::OsStr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::ptr;

use tokio::net::windows::named_pipe::{
    ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
};
use windows::Win32::Foundation::{HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::core::{BOOL, PCWSTR};

use crate::Error;

pub const PIPE_NAME: &str = r"\\.\pipe\motus-central-v1";

/// Creates one server instance. The DACL grants access to the pipe owner and SYSTEM only;
/// Tokio also sets PIPE_REJECT_REMOTE_CLIENTS.
pub fn create_server(first_instance: bool) -> Result<NamedPipeServer, Error> {
    let sddl: Vec<u16> = OsStr::new("D:P(A;;GA;;;OW)(A;;GA;;;SY)")
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut descriptor = PSECURITY_DESCRIPTOR(ptr::null_mut());
    // SAFETY: `sddl` is NUL-terminated and `descriptor` points to a writable output slot.
    unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            PCWSTR(sddl.as_ptr()),
            SDDL_REVISION_1,
            &mut descriptor,
            None,
        )
    }
    .map_err(|e| Error::os("ConvertStringSecurityDescriptorToSecurityDescriptorW", &e))?;

    let attributes = SECURITY_ATTRIBUTES {
        nLength: u32::try_from(std::mem::size_of::<SECURITY_ATTRIBUTES>()).unwrap_or(0),
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: BOOL(0),
    };
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first_instance)
        .reject_remote_clients(true)
        .max_instances(16);
    // SAFETY: `attributes` and its security descriptor remain valid until CreateNamedPipeW
    // returns; the wrapper documents that Windows copies the descriptor during that call.
    let created = unsafe {
        options.create_with_security_attributes_raw(
            PIPE_NAME,
            (&attributes as *const SECURITY_ATTRIBUTES)
                .cast_mut()
                .cast(),
        )
    };
    // SAFETY: the SDDL conversion allocated this descriptor with LocalAlloc.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
    }
    created.map_err(io_error)
}

/// Connects a stdio relay to the running central instance.
pub fn connect() -> Result<NamedPipeClient, Error> {
    ClientOptions::new().open(PIPE_NAME).map_err(io_error)
}

fn io_error(error: io::Error) -> Error {
    Error::new("Motus named pipe", error.to_string())
}
