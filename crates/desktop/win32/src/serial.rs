//! A serial port opened for a byte stream: `motus mcp stdio --port COMn` serves MCP over it in a
//! machine with no network (planchet, 2026-12-11: a virtual machine's serial port joined to a
//! named pipe on its host).

use std::fs::File;
use std::os::windows::io::AsRawHandle;

use windows::Win32::Devices::Communication::{
    COMMTIMEOUTS, DCB, GetCommState, NOPARITY, ONESTOPBIT, SetCommState, SetCommTimeouts,
};
use windows::Win32::Foundation::HANDLE;

use crate::Error;

/// The speed the port is set to; a virtual port joined to a pipe ignores it.
pub const BAUD: u32 = 115_200;

/// How long one read waits for a first byte before it returns empty, in milliseconds. An empty
/// read is not the end of the stream: the caller reads again. Short, because Windows runs the I/O
/// of one synchronous port one call at a time: a write waits at most this long behind a read (Codex).
pub const READ_WAIT_MS: u32 = 50;

/// `COM1` to `COM256`, any case; anything else is refused before Windows is asked.
pub fn port_name(name: &str) -> Option<u16> {
    let digits = name
        .get(..3)?
        .eq_ignore_ascii_case("COM")
        .then(|| &name[3..])?;
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u16>().ok().filter(|n| (1..=256).contains(n))
}

/// Opens `name` (`COM2`) for reading and writing at [`BAUD`] 8N1, binary. A read returns as soon as
/// one byte or more has come, or empty after [`READ_WAIT_MS`]; a write waits as long as it needs.
pub fn open(name: &str) -> Result<File, Error> {
    let number = port_name(name)
        .ok_or_else(|| Error::new("serial port", format!("{name} is not COM1 to COM256")))?;
    let path = format!(r"\\.\COM{number}");
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .map_err(|e| Error::new("CreateFile", format!("{path}: {e}")))?;
    let handle = HANDLE(file.as_raw_handle());
    let mut dcb = DCB {
        DCBlength: u32::try_from(size_of::<DCB>()).unwrap_or(u32::MAX),
        ..DCB::default()
    };
    // SAFETY: `handle` is the open port `file` owns; `dcb` lives across the calls.
    unsafe { GetCommState(handle, &mut dcb) }.map_err(|e| Error::os("GetCommState", &e))?;
    dcb.BaudRate = BAUD;
    dcb.ByteSize = 8;
    dcb.Parity = NOPARITY;
    dcb.StopBits = ONESTOPBIT;
    // fBinary (bit 0) on, fParity (bit 1) off.
    dcb._bitfield = (dcb._bitfield | 0b01) & !0b10;
    // SAFETY: as above.
    unsafe { SetCommState(handle, &dcb) }.map_err(|e| Error::os("SetCommState", &e))?;
    // MAXDWORD, MAXDWORD and a constant: return at once with what has come, or wait for the first
    // byte up to the constant (the documented COMMTIMEOUTS combination).
    let timeouts = COMMTIMEOUTS {
        ReadIntervalTimeout: u32::MAX,
        ReadTotalTimeoutMultiplier: u32::MAX,
        ReadTotalTimeoutConstant: READ_WAIT_MS,
        WriteTotalTimeoutMultiplier: 0,
        WriteTotalTimeoutConstant: 0,
    };
    // SAFETY: as above.
    unsafe { SetCommTimeouts(handle, &timeouts) }.map_err(|e| Error::os("SetCommTimeouts", &e))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_com1_to_com256_is_a_port_name() {
        assert_eq!(super::port_name("COM2"), Some(2));
        assert_eq!(super::port_name("com1"), Some(1));
        assert_eq!(super::port_name("COM256"), Some(256));
        for bad in [
            "",
            "COM",
            "COM0",
            "COM257",
            "COM02",
            "COM-1",
            "COM+1",
            "COM2 ",
            "LPT1",
            "CO",
            r"\\.\COM2",
            "COM1;",
            "COM99999",
        ] {
            assert_eq!(super::port_name(bad), None, "{bad:?}");
        }
    }
}
