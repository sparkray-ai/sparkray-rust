//! Request and response data types for the SparkRay public API.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

/// One model entry returned by `GET /v1/models`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelId {
    /// Callable SparkRay model identifier.
    pub id: String,
    /// Object type (`"model"`).
    pub object: String,
    /// Optional Unix timestamp when the model was registered.
    #[serde(default)]
    pub created: Option<i64>,
    /// Optional model owner/provider identifier.
    #[serde(default)]
    pub owned_by: Option<String>,
    /// Optional primary modality (`"text"`, `"image"`, `"video"`, `"audio"`).
    #[serde(default)]
    pub modality: Option<String>,
}

/// Response envelope from `GET /v1/models`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelListResponse {
    /// Object type (`"list"`).
    pub object: String,
    /// Available model identifiers.
    pub data: Vec<ModelId>,
}

/// One message in a `POST /v1/chat/completions` conversation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage {
    /// Message role (`"system"`, `"user"`, `"assistant"`, `"tool"`).
    pub role: String,
    /// Message content (string or structured content parts).
    pub content: Value,
}

impl ChatMessage {
    /// Create a plain-text message for the given role.
    pub fn text(role: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: role.into(),
            content: Value::String(content.into()),
        }
    }

    /// Create a `"system"` message.
    pub fn system(content: impl Into<String>) -> Self {
        Self::text("system", content)
    }

    /// Create a `"user"` message.
    pub fn user(content: impl Into<String>) -> Self {
        Self::text("user", content)
    }
}

/// Request payload for `POST /v1/chat/completions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCompletionRequest {
    /// Callable SparkRay chat model ID.
    pub model: String,
    /// Ordered conversation messages.
    pub messages: Vec<ChatMessage>,
    /// Optional sampling temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// Optional maximum generated tokens.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
}

impl ChatCompletionRequest {
    /// Construct a minimal chat completion request.
    pub fn new(model: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self {
            model: model.into(),
            messages,
            temperature: None,
            max_tokens: None,
        }
    }
}

/// One choice returned by `POST /v1/chat/completions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCompletionChoice {
    /// Zero-based choice index.
    pub index: u32,
    /// Assistant reply message.
    pub message: ChatMessage,
    /// Optional finish reason (`"stop"`, `"length"`, `"tool_calls"`).
    #[serde(default)]
    pub finish_reason: Option<String>,
}

/// Token usage reported by `POST /v1/chat/completions`.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChatCompletionUsage {
    /// Input prompt token count.
    #[serde(default)]
    pub prompt_tokens: u64,
    /// Generated completion token count.
    #[serde(default)]
    pub completion_tokens: u64,
    /// Total tokens processed.
    #[serde(default)]
    pub total_tokens: u64,
}

/// Response from `POST /v1/chat/completions`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatCompletionResponse {
    /// Completion identifier.
    pub id: String,
    /// Object type (`"chat.completion"`).
    #[serde(default)]
    pub object: Option<String>,
    /// Model ID used for the completion.
    pub model: String,
    /// Generated completion choices.
    pub choices: Vec<ChatCompletionChoice>,
    /// Optional token usage statistics.
    #[serde(default)]
    pub usage: Option<ChatCompletionUsage>,
}

/// Request payload for `POST /api/v1/jobs/quote` (free, read-only USD estimate).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QuoteTaskRequest {
    /// Callable SparkRay model ID.
    pub model: String,
    /// Model-specific input object.
    pub input: Value,
}

/// Price estimate returned by `POST /api/v1/jobs/quote`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskQuote {
    /// Quoted model identifier.
    #[serde(default)]
    pub model: Option<String>,
    /// Decimal USD string that would be reserved for this exact input.
    #[serde(default)]
    pub amount_usd: Option<String>,
    /// Legacy alias for `amount_usd`.
    #[serde(default)]
    pub amount: Option<String>,
    /// Currency code (`"USD"`).
    #[serde(default)]
    pub currency: Option<String>,
    /// Optional worst-case USD amount for variable-cost models.
    #[serde(default)]
    pub max_amount_usd: Option<String>,
    /// Optional billing unit label.
    #[serde(default)]
    pub unit: Option<String>,
}

/// Validated USD quote checked with exact nano-dollar math.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuoteCheck {
    /// Exact quoted USD decimal string to forward as `expectedCost`.
    pub amount_usd: String,
    /// Worst-case USD decimal string (`max(amountUsd, maxAmountUsd)`).
    pub worst_case_usd: String,
    /// Exact quoted amount in nano-dollars.
    pub amount_nanos: i128,
    /// Exact worst-case amount in nano-dollars.
    pub worst_case_nanos: i128,
}

/// Request payload for `POST /v1/tasks`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskRequest {
    /// Callable SparkRay model ID.
    pub model: String,
    /// Model-specific input object.
    pub input: Value,
    /// Optional quoted USD amount; server refuses with HTTP 409 if reservation would exceed this.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_cost: Option<String>,
    /// Optional HTTPS webhook callback URL for task lifecycle events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webhook_url: Option<String>,
}

/// Lifecycle state of an asynchronous SparkRay task.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskState {
    /// Accepted and waiting for execution.
    Queued,
    /// Currently running.
    Running,
    /// Finished successfully.
    Succeeded,
    /// Finished with an error.
    Failed,
    /// Timed out on the platform before completion.
    Expired,
    /// Canceled before completion.
    Canceled,
}

impl TaskState {
    /// Whether the task has reached a terminal state.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Succeeded | Self::Failed | Self::Expired | Self::Canceled
        )
    }

    /// Lowercase wire name for this state.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Expired => "expired",
            Self::Canceled => "canceled",
        }
    }
}

/// Response from `POST /v1/tasks`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedTask {
    /// Unique SparkRay task ID.
    #[serde(alias = "id")]
    pub task_id: String,
    /// Initial task state (`queued` or `running`).
    pub state: TaskState,
    /// Reserved USD estimate at acceptance time.
    #[serde(default)]
    pub estimated_cost: Option<String>,
    /// Idempotency key sent on creation (safe to replay on network timeout).
    #[serde(skip)]
    pub idempotency_key: String,
}

/// Full task status returned by `GET /v1/tasks/{id}`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRecord {
    /// Unique SparkRay task ID.
    #[serde(alias = "id")]
    pub task_id: String,
    /// Model ID executed by this task.
    #[serde(default)]
    pub model: String,
    /// Current lifecycle state.
    pub state: TaskState,
    /// Reserved or final USD charge (see `settled`).
    #[serde(default)]
    pub cost: Option<String>,
    /// True once `cost` reflects the final settled charge.
    #[serde(default)]
    pub settled: Option<bool>,
    /// Model-specific task output JSON when succeeded.
    #[serde(default)]
    pub output: Option<Value>,
    /// Optional error code (`"review_pending"` while non-terminal is not a failure).
    #[serde(default)]
    pub error_code: Option<String>,
    /// Optional human-readable error message.
    #[serde(default)]
    pub error_message: Option<String>,
}

/// Result bundle returned by [`crate::SparkRayClient::create_guarded_task`].
#[derive(Debug, Clone)]
pub struct GuardedTask {
    /// Accepted task metadata.
    pub task: CreatedTask,
    /// Raw quote returned prior to task creation.
    pub quote: TaskQuote,
    /// Validated USD quote check.
    pub check: QuoteCheck,
}

/// Polling configuration for [`crate::SparkRayClient::wait_for_task`].
#[derive(Debug, Clone)]
pub struct WaitOptions {
    /// Initial polling interval (defaults to 2 seconds).
    pub poll_interval: Duration,
    /// Maximum wait duration before returning [`crate::SparkRayError::WaitTimeout`] (defaults to 10 minutes).
    pub timeout: Duration,
}

impl Default for WaitOptions {
    fn default() -> Self {
        Self {
            poll_interval: Duration::from_secs(2),
            timeout: Duration::from_secs(600),
        }
    }
}
