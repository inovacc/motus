//! The console of this process read one key at a time, without Windows echoing what is typed.
//! Used to take a secret typed or pasted at a terminal, where the caller decides what is shown.

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Console::{
    CONSOLE_MODE, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_VIRTUAL_TERMINAL_INPUT, GetConsoleMode, GetStdHandle, ReadConsoleW, STD_INPUT_HANDLE,
    SetConsoleMode,
};

use crate::Error;

/// The standard input console with echo, line editing, Ctrl+C processing and virtual-terminal
/// input turned off, so every typed or pasted character arrives as itself (Ctrl+C as `'\u{3}'`)
/// and keys without a character (arrows) give nothing. The mode it found is put back when dropped.
pub struct RawKeys {
    input: HANDLE,
    before: CONSOLE_MODE,
}

impl RawKeys {
    /// Takes the console of standard input. Fails when standard input is not a console.
    pub fn open() -> Result<Self, Error> {
        // SAFETY: GetStdHandle takes a constant and returns a handle this process does not own.
        let input =
            unsafe { GetStdHandle(STD_INPUT_HANDLE) }.map_err(|e| Error::os("GetStdHandle", &e))?;
        let mut before = CONSOLE_MODE::default();
        // SAFETY: `before` is a live local the call writes one value into.
        unsafe { GetConsoleMode(input, &mut before) }
            .map_err(|e| Error::os("GetConsoleMode", &e))?;
        let raw = before
            & !(ENABLE_ECHO_INPUT
                | ENABLE_LINE_INPUT
                | ENABLE_PROCESSED_INPUT
                | ENABLE_VIRTUAL_TERMINAL_INPUT);
        // SAFETY: a console handle obtained above and a mode built from the one it reported.
        unsafe { SetConsoleMode(input, raw) }.map_err(|e| Error::os("SetConsoleMode", &e))?;
        Ok(Self { input, before })
    }

    /// The next UTF-16 unit typed or pasted; blocks until there is one.
    pub fn next_unit(&self) -> Result<u16, Error> {
        let mut unit = 0u16;
        let mut read = 0u32;
        // SAFETY: the buffer is one live u16 and the count asked for is one unit.
        unsafe { ReadConsoleW(self.input, (&raw mut unit).cast(), 1, &mut read, None) }
            .map_err(|e| Error::os("ReadConsoleW", &e))?;
        if read == 0 {
            return Err(Error::new("ReadConsoleW", "the console gave no character"));
        }
        Ok(unit)
    }
}

impl Drop for RawKeys {
    fn drop(&mut self) {
        // SAFETY: the same handle and the mode it had before `open`.
        let _ = unsafe { SetConsoleMode(self.input, self.before) };
    }
}
