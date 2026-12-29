//! Error types for the SparkRay Rust SDK.

use thiserror::Error;

/// Result alias using [`SparkRayError`].
pub type Result<T> = std::result::Result<T, SparkRayError>;

/// Errors returned by [`crate::SparkRayClient`].
#[derive(Debug, Error)]
pub enum SparkRayError {
    /// Invalid client configuration or caller input (rejected before making any request).
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),

    /// Network or HTTP transport error.
    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    /// JSON serialization or deserialization error.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Structured API error returned by SparkRay.
    #[error("SparkRay API error (HTTP {status}): {message}")]
    Api {
        /// HTTP status code (or job-surface envelope code).
        status: u16,
        /// Optional machine-readable error code.
        code: Option<String>,
        /// Human-readable error message from the API.
        message: String,
        /// Optional correlation request ID.
        request_id: Option<String>,
    },

    /// Quote response was missing a positive decimal USD price.
    #[error("unusable USD quote: {0}")]
    QuoteUnusable(String),

    /// Quoted worst-case USD cost exceeded the caller's configured `max_cost_usd` ceiling.
    #[error("quoted worst-case cost (${quoted_usd} USD) exceeds max_cost_usd (${max_usd} USD)")]
    BudgetExceeded {
        /// Worst-case quoted USD amount.
        quoted_usd: String,
        /// Configured ceiling in USD.
        max_usd: String,
    },

    /// Asynchronous task reached a non-succeeded terminal state (`failed`, `expired`, `canceled`).
    #[error("SparkRay task {task_id} ended in state {state}: {message}")]
    TaskFailed {
        /// Task identifier.
        task_id: String,
        /// Terminal state string.
        state: String,
        /// Error detail reported by the task.
        message: String,
    },

    /// The wait deadline elapsed, including time spent on in-flight polls.
    #[error(
        "timed out waiting for SparkRay task {task_id}; resume polling instead of resubmitting"
    )]
    WaitTimeout {
        /// Task identifier to continue polling.
        task_id: String,
    },
}
