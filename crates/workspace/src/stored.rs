/// The outcome of reading a stored file's text.
#[derive(Debug, PartialEq)]
pub(crate) enum Stored<T> {
    Read(T),
    /// A newer build wrote it: its version is higher than this build's.
    Newer,
    Unreadable,
}

impl<T> Stored<T> {
    /// Why a file whose version this build has no reader for is not read.
    pub(crate) fn unread(version: u64, current: u64) -> Stored<T> {
        if version > current {
            return Stored::Newer;
        }
        Stored::Unreadable
    }

    /// The value read, or none for a file this build did not read.
    pub(crate) fn read(self) -> Option<T> {
        match self {
            Stored::Read(value) => Some(value),
            Stored::Newer | Stored::Unreadable => None,
        }
    }
}
