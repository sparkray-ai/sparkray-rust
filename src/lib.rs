//! # SparkRay Rust SDK
//!
//! Official asynchronous Rust client for the [SparkRay](https://sparkray.ai) unified multimodal AI API
//! (`https://api.sparkray.ai`), metered directly in USD pay-as-you-go.
//!
//! ## Features
//!
//! - Model discovery via `GET /v1/models`
//! - OpenAI-compatible chat completions via `POST /v1/chat/completions`
//! - Free pre-flight USD quotes via `POST /api/v1/jobs/quote` with exact integer nano-dollar spend guards
//! - Guarded asynchronous media tasks (`POST /v1/tasks`) with `expectedCost`, `Idempotency-Key`, and polling (`GET /v1/tasks/{id}`)
//!
//! ## Example
//!
//! ```no_run
//! use serde_json::json;
//! use sparkray::{SparkRayClient, WaitOptions};
//!
//! # async fn run() -> sparkray::Result<()> {
//! let client = SparkRayClient::new(std::env::var("SPARKRAY_API_KEY").unwrap())?;
//!
//! // Free read-only connectivity check
//! let models = client.list_models().await?;
//! println!("Available models: {}", models.data.len());
//!
//! // Quote (free), enforce a $0.10 USD spend cap, create, and wait
//! let guarded = client
//!     .create_guarded_task(
//!         "flux/schnell",
//!         json!({ "prompt": "Matte graphite studio product photo" }),
//!         Some("0.10"),
//!         None,
//!     )
//!     .await?;
//!
//! let finished = client
//!     .wait_for_task(&guarded.task.task_id, WaitOptions::default())
//!     .await?;
//! println!("Succeeded: {} (cost: {:?})", finished.task_id, finished.cost);
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

pub mod client;
pub mod error;
pub mod money;
pub mod types;

pub use client::{SparkRayClient, SparkRayClientBuilder, DEFAULT_BASE_URL};
pub use error::{Result, SparkRayError};
pub use money::{evaluate_quote, parse_usd_nanos};
pub use types::{
    ChatCompletionChoice, ChatCompletionRequest, ChatCompletionResponse, ChatCompletionUsage,
    ChatMessage, CreateTaskRequest, CreatedTask, GuardedTask, ModelId, ModelListResponse,
    QuoteCheck, QuoteTaskRequest, TaskQuote, TaskRecord, TaskState, WaitOptions,
};
