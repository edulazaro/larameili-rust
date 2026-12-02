use std::fmt;

use laravel::http::client;

use crate::client::Task;

/// What can go wrong, in the PHP package's two families: `LarameiliException` for the package's own
/// misuse, and the Meilisearch client's exceptions for everything the engine answers.
#[derive(Debug)]
pub enum LarameiliError {
    /// The package was misused or misconfigured, `LarameiliException` in the PHP package.
    Misconfigured(String),

    /// Meilisearch answered with an error, `ApiException` in the PHP client. `code` is its
    /// `errorCode`, such as `document_not_found` or `index_not_found`.
    Api {
        /// The HTTP status.
        status: u16,
        /// Meilisearch's error code.
        code: String,
        /// Meilisearch's error type, such as `invalid_request`.
        kind: String,
        /// The message Meilisearch gave.
        message: String,
        /// A link to the documentation of the error.
        link: String,
    },

    /// Meilisearch could not be reached, or timed out.
    Connection(client::Error),

    /// A task did not finish in time, `TimeOutException` in the PHP client.
    Timeout {
        /// The task that was being waited for.
        task: u64,
        /// How long it was waited for, in milliseconds.
        waited_ms: u64,
    },

    /// A task finished with the status `failed` or `canceled`.
    TaskFailed(Box<Task>),

    /// A document or an answer was not what the model expects.
    Decode(String),

    /// The loader of a relation failed.
    Relation(laravel::Error),
}

impl LarameiliError {
    /// Meilisearch's error code, the `errorCode` of the PHP client's exceptions.
    pub fn error_code(&self) -> Option<&str> {
        match self {
            Self::Api { code, .. } => Some(code),
            _ => None,
        }
    }

    /// Whether Meilisearch said the document does not exist.
    pub fn is_document_not_found(&self) -> bool {
        self.error_code() == Some("document_not_found")
    }

    /// Whether Meilisearch said the index does not exist.
    pub fn is_index_not_found(&self) -> bool {
        self.error_code() == Some("index_not_found")
    }
}

impl fmt::Display for LarameiliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Misconfigured(message) | Self::Decode(message) => f.write_str(message),
            Self::Api {
                status, code, message, ..
            } => write!(f, "Meilisearch answered {status} ({code}): {message}"),
            Self::Connection(error) => write!(f, "Meilisearch could not be reached: {error}"),
            Self::Timeout { task, waited_ms } => {
                write!(f, "Meilisearch task {task} did not finish within {waited_ms} ms")
            }
            Self::TaskFailed(task) => {
                let error = task.error.as_ref();
                let code = error.and_then(|error| error["code"].as_str());
                let message = error
                    .and_then(|error| error["message"].as_str())
                    .unwrap_or("no reason given");

                write!(f, "Meilisearch task {} ({}) {}", task.uid, task.kind, task.status)?;

                match code {
                    Some(code) => write!(f, " [{code}]: {message}"),
                    None => write!(f, ": {message}"),
                }
            }
            Self::Relation(error) => write!(f, "A relation failed to load: {error}"),
        }
    }
}

impl std::error::Error for LarameiliError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Connection(error) => Some(error),
            _ => None,
        }
    }
}

impl From<client::Error> for LarameiliError {
    fn from(error: client::Error) -> Self {
        Self::Connection(error)
    }
}

impl From<serde_json::Error> for LarameiliError {
    fn from(error: serde_json::Error) -> Self {
        Self::Decode(error.to_string())
    }
}

/// The package's result type.
pub type Result<T, E = LarameiliError> = std::result::Result<T, E>;
