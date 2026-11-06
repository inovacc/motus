use std::fmt;

/// A Windows call that failed: which operation, and what the OS said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    op: &'static str,
    detail: String,
}

impl Error {
    pub(crate) fn os(op: &'static str, e: &windows::core::Error) -> Self {
        Self {
            op,
            detail: format!("{} (HRESULT 0x{:08X})", e.message(), e.code().0),
        }
    }

    pub(crate) fn new(op: &'static str, detail: impl Into<String>) -> Self {
        Self {
            op,
            detail: detail.into(),
        }
    }

    /// The Windows operation that failed, for example `SendInput`.
    pub fn op(&self) -> &'static str {
        self.op
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} failed: {}", self.op, self.detail)
    }
}

impl std::error::Error for Error {}
