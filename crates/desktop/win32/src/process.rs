//! What this process has cost so far: processor time, memory and bytes moved.

use std::time::Duration;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessIoCounters, GetProcessTimes, IO_COUNTERS,
};

use crate::Error;

/// The 100-nanosecond units of a `FILETIME` in one second.
const TICKS_PER_SECOND: u64 = 10_000_000;

/// What the current process has cost since it started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    /// User plus kernel time of every thread.
    pub cpu: Duration,
    /// The most memory the process held in RAM at once, in bytes.
    pub peak_working_set: u64,
    /// Bytes read, by every kind of input the process asked for.
    pub read: u64,
    /// Bytes written, by every kind of output the process asked for.
    pub written: u64,
}

/// The cost of the current process now.
pub fn cost() -> Result<Cost, Error> {
    // SAFETY: the pseudo-handle of the current process needs no closing.
    let process = unsafe { GetCurrentProcess() };

    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the handle is the current process's; the four out-pointers are valid locals.
    unsafe {
        GetProcessTimes(
            process,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    }
    .map_err(|e| Error::os("GetProcessTimes", &e))?;
    let cpu = ticks(kernel)
        .checked_add(ticks(user))
        .ok_or_else(|| Error::new("GetProcessTimes", "the processor time is out of range"))?;

    let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>())
        .map_err(|_| Error::new("GetProcessMemoryInfo", "the structure size is out of range"))?;
    let mut memory = PROCESS_MEMORY_COUNTERS {
        cb: size,
        ..Default::default()
    };
    // SAFETY: the handle is the current process's; `memory` is a valid local with its size
    // field set, and `size` is its size.
    unsafe { GetProcessMemoryInfo(process, &raw mut memory, size) }
        .map_err(|e| Error::os("GetProcessMemoryInfo", &e))?;

    let mut io = IO_COUNTERS::default();
    // SAFETY: the handle is the current process's; `io` is a valid local out-pointer.
    unsafe { GetProcessIoCounters(process, &raw mut io) }
        .map_err(|e| Error::os("GetProcessIoCounters", &e))?;

    Ok(Cost {
        cpu: duration(cpu),
        peak_working_set: u64::try_from(memory.PeakWorkingSetSize).unwrap_or(u64::MAX),
        read: io.ReadTransferCount,
        written: io.WriteTransferCount,
    })
}

/// The two halves of a `FILETIME` as one count of 100-nanosecond units.
fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// A count of 100-nanosecond units as a `Duration`.
fn duration(ticks: u64) -> Duration {
    let nanos = (ticks % TICKS_PER_SECOND).saturating_mul(100);
    Duration::from_secs(ticks / TICKS_PER_SECOND).saturating_add(Duration::from_nanos(nanos))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cost_of_this_process_is_read_and_does_not_go_back() {
        let first = cost().expect("the cost");
        let second = cost().expect("again");
        assert!(second.cpu >= first.cpu, "{second:?} after {first:?}");
        assert!(second.read >= first.read, "{second:?} after {first:?}");
        assert!(
            second.written >= first.written,
            "{second:?} after {first:?}"
        );
    }
}
