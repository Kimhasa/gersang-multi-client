//! Why the patch server did not give what was asked of it.

use std::fmt;

use crate::version::Version;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerError {
    /// No answer came, however often it was asked: there is no connection, or the server is
    /// silent or too busy. The text says what happened last, for a log.
    NoAnswer(String),
    /// Windows does not trust the certificate of whoever answered. There is no way around
    /// this: what comes over such a connection could be anyone's.
    Certificate(String),
    /// The server says that there is no such file. For a version this is the only answer
    /// that means there is no such version.
    NotThere,
    /// The file is not the one it was when it was first looked at.
    Changed,
    /// An answer that a patch server does not give: a page to log in at, or a way to
    /// somewhere else. Something between the PC and the server answers in its place.
    Odd(String),
    /// A file of the server is in a form this version of the app does not know. Nothing of
    /// it is used: what is not understood could be the part that matters.
    UnknownForm { version: Option<Version>, detail: String },
    /// The caller asked to stop.
    Stopped,
}

impl ServerError {
    pub(crate) fn form(version: impl Into<Option<Version>>, detail: impl Into<String>) -> ServerError {
        ServerError::UnknownForm { version: version.into(), detail: detail.into() }
    }
}

impl fmt::Display for ServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ServerError::NoAnswer(detail) => write!(f, "the server does not answer: {detail}"),
            ServerError::Certificate(detail) => write!(f, "the server's certificate is not trusted: {detail}"),
            ServerError::NotThere => write!(f, "the server has no such file"),
            ServerError::Changed => write!(f, "the file changed on the server"),
            ServerError::Odd(detail) => write!(f, "not an answer of the patch server: {detail}"),
            ServerError::UnknownForm { version: Some(version), detail } => {
                write!(f, "version {version} is in an unknown form: {detail}")
            }
            ServerError::UnknownForm { version: None, detail } => write!(f, "unknown form: {detail}"),
            ServerError::Stopped => write!(f, "stopped"),
        }
    }
}

impl std::error::Error for ServerError {}
