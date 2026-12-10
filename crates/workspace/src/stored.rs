/// What reading a stored file's text came to.
#[derive(Debug, PartialEq)]
pub(crate) enum Stored<T> {
    Read(T),
    /// A newer build wrote it: its version is higher than this build's.
    Newer,
    Unreadable,
}

impl<T> Stored<T> {
    /// The value read, or none for a file this build did not read.
    pub(crate) fn read(self) -> Option<T> {
        match self {
            Stored::Read(value) => Some(value),
            Stored::Newer | Stored::Unreadable => None,
        }
    }
}
