//! Asynchronous HTTP client for the SparkRay public API.

use crate::error::{Result, SparkRayError};
use crate::money::evaluate_quote;
use crate::types::{
    ChatCompletionRequest, ChatCompletionResponse, CreateTaskRequest, CreatedTask, GuardedTask,
    ModelListResponse, QuoteTaskRequest, TaskQuote, TaskRecord, TaskState, WaitOptions,
};
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE, USER_AGENT};
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::fmt;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Default SparkRay public API origin.
pub const DEFAULT_BASE_URL: &str = "https://api.sparkray.ai";

// RFC 3986 unreserved characters are the only ones that need no escaping.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const USER_AGENT_VALUE: &str = concat!("sparkray-rust/", env!("CARGO_PKG_VERSION"));

fn is_loopback_or_internal(host: &str) -> bool {
    let lower = host
        .trim_matches(|c| c == '[' || c == ']')
        .to_ascii_lowercase();
    lower == "localhost"
        || lower == "::1"
        || lower.starts_with("127.")
        || lower.ends_with(".internal")
}

fn normalize_base_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| SparkRayError::InvalidConfig("invalid base_url".to_string()))?;

    let scheme = parsed.scheme();
    let host = parsed.host_str().unwrap_or_default();
    if scheme != "https" && !(scheme == "http" && is_loopback_or_internal(host)) {
        return Err(SparkRayError::InvalidConfig(
            "base_url must use HTTPS (HTTP is allowed only for localhost, 127.0.0.1, ::1, or .internal)".to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(SparkRayError::InvalidConfig(
            "base_url must not contain credentials".to_string(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(SparkRayError::InvalidConfig(
            "base_url must not contain query parameters or fragments".to_string(),
        ));
    }

    let cleaned = trimmed.trim_end_matches('/');
    let origin = cleaned
        .strip_suffix("/api/v1")
        .or_else(|| cleaned.strip_suffix("/v1"))
        .unwrap_or(cleaned);
    Ok(origin.to_string())
}

/// Builder for [`SparkRayClient`].
#[derive(Clone)]
pub struct SparkRayClientBuilder {
    api_key: String,
    base_url: String,
    timeout: Duration,
}

impl fmt::Debug for SparkRayClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Neither the key nor the unvalidated URL belongs in a log.
        f.debug_struct("SparkRayClientBuilder")
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl SparkRayClientBuilder {
    /// Override the API origin (defaults to [`DEFAULT_BASE_URL`]).
    pub fn base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    /// Override the per-request HTTP timeout (defaults to 30 seconds).
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Build and validate the [`SparkRayClient`].
    pub fn build(self) -> Result<SparkRayClient> {
        let key = self.api_key.trim().to_string();
        if key.is_empty() {
            return Err(SparkRayError::InvalidConfig(
                "api_key must not be empty".to_string(),
            ));
        }
        let base_url = normalize_base_url(&self.base_url)?;
        let http = reqwest::Client::builder().timeout(self.timeout).build()?;
        Ok(SparkRayClient {
            api_key: key,
            base_url,
            http,
        })
    }
}

/// Official async client for the SparkRay unified multimodal AI API.
#[derive(Clone)]
pub struct SparkRayClient {
    api_key: String,
    base_url: String,
    http: reqwest::Client,
}

impl fmt::Debug for SparkRayClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SparkRayClient").finish_non_exhaustive()
    }
}

impl SparkRayClient {
    /// Create a client targeting [`DEFAULT_BASE_URL`] (`https://api.sparkray.ai`).
    pub fn new(api_key: impl Into<String>) -> Result<Self> {
        Self::builder(api_key).build()
    }

    /// Create a configurable [`SparkRayClientBuilder`].
    pub fn builder(api_key: impl Into<String>) -> SparkRayClientBuilder {
        SparkRayClientBuilder {
            api_key: api_key.into(),
            base_url: DEFAULT_BASE_URL.to_string(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Return the normalized API origin configured on this client.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// List callable model identifiers (`GET /v1/models`). Free and read-only.
    pub async fn list_models(&self) -> Result<ModelListResponse> {
        self.send_unified::<(), ModelListResponse>(Method::GET, "/v1/models", None, None)
            .await
    }

    /// Run a synchronous OpenAI-compatible chat completion (`POST /v1/chat/completions`).
    pub async fn chat_completions(
        &self,
        request: &ChatCompletionRequest,
    ) -> Result<ChatCompletionResponse> {
        self.send_unified(Method::POST, "/v1/chat/completions", Some(request), None)
            .await
    }

    /// Fetch a free, read-only USD price estimate (`POST /api/v1/jobs/quote`).
    pub async fn quote_task(&self, request: &QuoteTaskRequest) -> Result<TaskQuote> {
        self.send_job(Method::POST, "/api/v1/jobs/quote", Some(request))
            .await
    }

    /// Create a paid asynchronous media task (`POST /v1/tasks`) with an `Idempotency-Key`.
    pub async fn create_task(
        &self,
        request: &CreateTaskRequest,
        idempotency_key: Option<&str>,
    ) -> Result<CreatedTask> {
        let key = match idempotency_key {
            Some(k) if !k.trim().is_empty() => k.trim().to_string(),
            _ => Uuid::new_v4().to_string(),
        };
        let mut created: CreatedTask = self
            .send_unified(Method::POST, "/v1/tasks", Some(request), Some(&key))
            .await?;
        created.idempotency_key = key;
        Ok(created)
    }

    /// Quote first (free), enforce an optional `max_cost_usd` ceiling using integer nano-dollars,
    /// then submit `POST /v1/tasks` with `expectedCost` pinned to the quoted amount.
    pub async fn create_guarded_task(
        &self,
        model: impl Into<String>,
        input: Value,
        max_cost_usd: Option<&str>,
        idempotency_key: Option<&str>,
    ) -> Result<GuardedTask> {
        let model = model.into();
        let quote = self
            .quote_task(&QuoteTaskRequest {
                model: model.clone(),
                input: input.clone(),
            })
            .await?;
        let check = evaluate_quote(&quote, max_cost_usd)?;
        let task = self
            .create_task(
                &CreateTaskRequest {
                    model,
                    input,
                    expected_cost: Some(check.amount_usd.clone()),
                    webhook_url: None,
                },
                idempotency_key,
            )
            .await?;
        Ok(GuardedTask { task, quote, check })
    }

    /// Read a task's current status and outputs (`GET /v1/tasks/{task_id}`).
    pub async fn get_task(&self, task_id: &str) -> Result<TaskRecord> {
        let trimmed = task_id.trim();
        if matches!(trimmed, "" | "." | "..") {
            return Err(SparkRayError::InvalidConfig(
                "task_id must be a non-empty path segment".to_string(),
            ));
        }
        let path = format!("/v1/tasks/{}", utf8_percent_encode(trimmed, SEGMENT));
        self.send_unified::<(), TaskRecord>(Method::GET, &path, None, None)
            .await
    }

    /// Poll `GET /v1/tasks/{task_id}` until the task reaches a terminal state.
    ///
    /// A non-terminal task with `errorCode: "review_pending"` keeps polling cleanly.
    /// Returns [`SparkRayError::TaskFailed`] for `failed`, `expired`, or `canceled`.
    pub async fn wait_for_task(&self, task_id: &str, options: WaitOptions) -> Result<TaskRecord> {
        let started = Instant::now();
        let timed_out = || SparkRayError::WaitTimeout {
            task_id: task_id.to_string(),
        };
        let initial_ms = options.poll_interval.as_millis().max(100) as u64;
        let max_interval_ms: u64 = 20_000;
        let mut attempt: u32 = 0;

        loop {
            let remaining = options.timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(timed_out());
            }

            let task = tokio::time::timeout(remaining, self.get_task(task_id))
                .await
                .map_err(|_| timed_out())??;
            if task.state.is_terminal() {
                if task.state != TaskState::Succeeded {
                    let message = task
                        .error_message
                        .clone()
                        .or_else(|| task.error_code.clone())
                        .unwrap_or_else(|| format!("task ended in state {}", task.state.as_str()));
                    return Err(SparkRayError::TaskFailed {
                        task_id: self.redact(&task.task_id),
                        state: task.state.as_str().to_string(),
                        message: self.redact(&message),
                    });
                }
                return Ok(task);
            }

            let remaining = options.timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(timed_out());
            }

            let factor = 1.5_f64.powi(attempt.min(10) as i32);
            let delay_ms = ((initial_ms as f64) * factor).round() as u64;
            let delay = Duration::from_millis(delay_ms.min(max_interval_ms)).min(remaining);
            attempt = attempt.saturating_add(1);
            sleep_duration(delay).await;
        }
    }

    fn redact(&self, value: &str) -> String {
        value.replace(&self.api_key, "[redacted]")
    }

    fn base_headers(&self, idempotency_key: Option<&str>) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
        headers.insert(USER_AGENT, HeaderValue::from_static(USER_AGENT_VALUE));
        let mut auth =
            HeaderValue::from_str(&format!("Bearer {}", self.api_key)).map_err(|_| {
                SparkRayError::InvalidConfig(
                    "api_key contains invalid header characters".to_string(),
                )
            })?;
        auth.set_sensitive(true);
        headers.insert(AUTHORIZATION, auth);
        if let Some(key) = idempotency_key {
            let mut value = HeaderValue::from_str(key).map_err(|_| {
                SparkRayError::InvalidConfig(
                    "idempotency_key contains invalid header characters".to_string(),
                )
            })?;
            value.set_sensitive(true);
            headers.insert("Idempotency-Key", value);
        }
        Ok(headers)
    }

    async fn send_unified<B, T>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<T>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let (status, request_id, text) = self.send_raw(method, path, body, idempotency_key).await?;
        if !(200..300).contains(&status) {
            return Err(self.parse_api_error(status, request_id, &text));
        }
        Ok(serde_json::from_str(&text)?)
    }

    async fn send_job<B, T>(&self, method: Method, path: &str, body: Option<&B>) -> Result<T>
    where
        B: Serialize + ?Sized,
        T: DeserializeOwned,
    {
        let (status, request_id, text) = self.send_raw(method, path, body, None).await?;
        if !(200..300).contains(&status) {
            return Err(self.parse_api_error(status, request_id, &text));
        }
        let envelope: Value = serde_json::from_str(&text)?;
        let code = envelope.get("code").and_then(Value::as_u64).unwrap_or(0);
        if code != 200 {
            let msg = envelope
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or("job API request failed");
            return Err(SparkRayError::Api {
                status: u16::try_from(code).unwrap_or(status),
                code: Some(code.to_string()),
                message: self.redact(msg),
                request_id,
            });
        }
        let data = envelope
            .get("data")
            .cloned()
            .ok_or_else(|| SparkRayError::Api {
                status,
                code: None,
                message: "successful job API response omitted data field".to_string(),
                request_id,
            })?;
        Ok(serde_json::from_value(data)?)
    }

    async fn send_raw<B>(
        &self,
        method: Method,
        path: &str,
        body: Option<&B>,
        idempotency_key: Option<&str>,
    ) -> Result<(u16, Option<String>, String)>
    where
        B: Serialize + ?Sized,
    {
        let url = format!("{}{}", self.base_url, path);
        let mut headers = self.base_headers(idempotency_key)?;
        let mut req = self.http.request(method, &url);
        if let Some(payload) = body {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
            req = req.json(payload);
        }
        let response = req.headers(headers).send().await?;
        let status = response.status().as_u16();
        let request_id = response
            .headers()
            .get("x-sparkray-request-id")
            .or_else(|| response.headers().get("x-request-id"))
            .and_then(|v| v.to_str().ok())
            .map(|id| self.redact(id));
        let text = response.text().await?;
        Ok((status, request_id, text))
    }

    fn parse_api_error(
        &self,
        status: u16,
        request_id: Option<String>,
        text: &str,
    ) -> SparkRayError {
        // A proxy may return HTML or echo request headers. Only surface API fields.
        let body = serde_json::from_str::<Value>(text).unwrap_or(Value::Null);
        let error = body.get("error").filter(|v| v.is_object());
        let message = error
            .and_then(|err| err.get("message"))
            .or_else(|| body.get("msg"))
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .filter(|msg| !msg.trim().is_empty())
            .map(|msg| self.redact(msg))
            .unwrap_or_else(|| format!("HTTP {status}"));
        let code = error
            .unwrap_or(&body)
            .get("code")
            .and_then(|code| match code {
                Value::String(s) => Some(self.redact(s)),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            });
        SparkRayError::Api {
            status,
            code,
            message,
            request_id: body
                .get("request_id")
                .and_then(Value::as_str)
                .map(|id| self.redact(id))
                .or(request_id),
        }
    }
}

async fn sleep_duration(duration: Duration) {
    tokio::time::sleep(duration).await;
}
