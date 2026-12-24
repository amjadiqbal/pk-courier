//! Typed errors.

use crate::model::CourierKind;

/// Result alias.
pub type Result<T, E = Error> = core::result::Result<T, E>;

/// Everything that can go wrong.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Missing or invalid settings.
    #[error("configuration error: {0}")]
    Config(String),
    /// The request is invalid before it is sent (empty phone, zero weight, ...).
    #[error("invalid request: {0}")]
    Validation(String),
    /// The courier refused the credentials.
    #[error("{courier} refused the credentials: {message}")]
    Auth {
        /// Which courier.
        courier: CourierKind,
        /// Its message.
        message: String,
    },
    /// The tracking number or record doesn't exist.
    #[error("{courier}: not found: {message}")]
    NotFound {
        /// Which courier.
        courier: CourierKind,
        /// Its message.
        message: String,
    },
    /// The courier has no API for this.
    #[error("{courier} has no API for {operation}")]
    Unsupported {
        /// Which courier.
        courier: CourierKind,
        /// The operation, e.g. `"rates"`.
        operation: &'static str,
    },
    /// The courier answered, but rejected the request.
    #[error("{courier} rejected the request: {message}")]
    Rejected {
        /// Which courier.
        courier: CourierKind,
        /// The courier's own code, if it sent one.
        code: Option<String>,
        /// The courier's message.
        message: String,
    },
    /// The courier returned an HTTP error status.
    #[error("{courier} returned HTTP {status}")]
    Status {
        /// Which courier.
        courier: CourierKind,
        /// HTTP status code.
        status: u16,
        /// Response body (truncated to 2 KB).
        body: String,
    },
    /// Network failure: connect, TLS, timeout.
    #[error("network error: {0}")]
    Network(String),
    /// The response didn't have the expected shape.
    #[error("unexpected response: {0}")]
    Decode(String),
}

/// A coarse classification of [`Error`], for matching.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// [`Error::Config`]
    Config,
    /// [`Error::Validation`]
    Validation,
    /// [`Error::Auth`]
    Auth,
    /// [`Error::NotFound`]
    NotFound,
    /// [`Error::Unsupported`]
    Unsupported,
    /// [`Error::Rejected`]
    Rejected,
    /// [`Error::Status`]
    Status,
    /// [`Error::Network`]
    Network,
    /// [`Error::Decode`]
    Decode,
}

impl Error {
    /// The kind of error.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        match self {
            Error::Config(_) => ErrorKind::Config,
            Error::Validation(_) => ErrorKind::Validation,
            Error::Auth { .. } => ErrorKind::Auth,
            Error::NotFound { .. } => ErrorKind::NotFound,
            Error::Unsupported { .. } => ErrorKind::Unsupported,
            Error::Rejected { .. } => ErrorKind::Rejected,
            Error::Status { .. } => ErrorKind::Status,
            Error::Network(_) => ErrorKind::Network,
            Error::Decode(_) => ErrorKind::Decode,
        }
    }

    /// Whether repeating the same *read* might succeed: network errors, HTTP 429
    /// and 5xx. Never repeat a booking on this basis: track it instead.
    #[must_use]
    pub fn is_retryable(&self) -> bool {
        match self {
            Error::Network(_) => true,
            Error::Status { status, .. } => *status == 429 || *status >= 500,
            _ => false,
        }
    }
}
