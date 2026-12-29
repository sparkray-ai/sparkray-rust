# SparkRay Rust SDK (`sparkray`)

Official asynchronous Rust SDK for the [SparkRay](https://sparkray.ai) unified multimodal AI API (`https://api.sparkray.ai`) — metered directly in USD pay-as-you-go.

## Installation

```toml
[dependencies]
sparkray = "0.1"
serde_json = "1"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

CI tests stable Rust and Rust 1.75. For Rust 1.75, use a compatible lockfile.
CI resolves it with current Cargo and `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`
before running the tests on 1.75.

## Quickstart

```rust
use serde_json::json;
use sparkray::{ChatCompletionRequest, ChatMessage, SparkRayClient, WaitOptions};

#[tokio::main]
async fn main() -> sparkray::Result<()> {
    let api_key = std::env::var("SPARKRAY_API_KEY").expect("SPARKRAY_API_KEY must be set");
    let client = SparkRayClient::new(api_key)?;

    // 1. Free connectivity & catalog check
    let models = client.list_models().await?;
    println!("Callable models: {}", models.data.len());

    // 2. OpenAI-compatible chat completion
    let reply = client
        .chat_completions(&ChatCompletionRequest::new(
            "openai/gpt-5.4-mini/chat",
            vec![ChatMessage::user("Summarize Rust ownership in one sentence.")],
        ))
        .await?;
    println!("{:?}", reply.choices[0].message.content);

    // 3. Guarded media generation (free quote -> exact USD cap check -> create -> wait)
    let guarded = client
        .create_guarded_task(
            "flux/schnell",
            json!({ "prompt": "Minimalist studio photograph of matte graphite hardware" }),
            Some("0.10"),
            None,
        )
        .await?;

    let task = client
        .wait_for_task(&guarded.task.task_id, WaitOptions::default())
        .await?;
    println!("Task {} finished (USD cost: {:?})", task.task_id, task.cost);
    Ok(())
}
```

## Spend-Safe Architecture

- **Pre-flight USD quotes**: `quote_task` calls `POST /api/v1/jobs/quote` (free, read-only) before creating paid tasks.
- **Exact nano-dollar math**: `evaluate_quote` compares integer `i128` nano-dollars (never floats) against `max_cost_usd` and fails closed when a quote has no positive USD amount.
- **Price-lock guard & idempotency**: `create_guarded_task` pins `expectedCost` to the quoted `amountUsd` and sends a unique `Idempotency-Key` header on `POST /v1/tasks`.
- **Safe polling**: `wait_for_task` polls `GET /v1/tasks/{id}` with exponential backoff and keeps polling when `errorCode: "review_pending"` appears on a non-terminal task.

## Links

- Website: [https://sparkray.ai](https://sparkray.ai)
- API Documentation: [https://sparkray.ai/docs](https://sparkray.ai/docs)
- Crate Docs: [https://docs.rs/sparkray](https://docs.rs/sparkray)
- License: [MIT](./LICENSE)
