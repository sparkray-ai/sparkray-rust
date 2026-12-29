use serde_json::json;
use sparkray::{
    evaluate_quote, parse_usd_nanos, ChatCompletionRequest, ChatMessage, QuoteTaskRequest,
    SparkRayClient, SparkRayError, TaskQuote, TaskState, WaitOptions,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    path: String,
    headers: HashMap<String, String>,
    body: String,
}

type HandlerFn = Arc<dyn Fn(&RecordedRequest) -> (u16, String) + Send + Sync>;

async fn spawn_mock_server(
    handler: HandlerFn,
) -> (
    String,
    Arc<Mutex<Vec<RecordedRequest>>>,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mock");
    let addr = listener.local_addr().expect("local addr");
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let recorded_clone = Arc::clone(&recorded);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let handler = Arc::clone(&handler);
            let recorded = Arc::clone(&recorded_clone);
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut temp = [0u8; 4096];
                let mut header_end = None;
                let mut content_length = 0usize;

                loop {
                    let Ok(n) = socket.read(&mut temp).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&temp[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let header_str = String::from_utf8_lossy(&buf[..pos]);
                            for line in header_str.lines().skip(1) {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.eq_ignore_ascii_case("content-length") {
                                        content_length = v.trim().parse().unwrap_or(0);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(end) = header_end {
                        if buf.len() >= end + content_length {
                            break;
                        }
                    }
                }

                let Some(end) = header_end else {
                    return;
                };
                let header_text = String::from_utf8_lossy(&buf[..end - 4]);
                let mut lines = header_text.lines();
                let request_line = lines.next().unwrap_or_default();
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();

                let mut headers = HashMap::new();
                for line in lines {
                    if let Some((k, v)) = line.split_once(':') {
                        headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
                    }
                }
                let body = String::from_utf8_lossy(&buf[end..end + content_length]).to_string();
                let req = RecordedRequest {
                    method,
                    path,
                    headers,
                    body,
                };
                let (status, resp_body) = handler(&req);
                recorded.lock().expect("lock").push(req);

                let reason = match status {
                    200 => "OK",
                    202 => "Accepted",
                    409 => "Conflict",
                    _ => "Error",
                };
                let response = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nX-SparkRay-Request-Id: req-mock-1\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });

    (format!("http://{addr}"), recorded, handle)
}

#[test]
fn parses_exact_usd_nanos_and_enforces_budget() {
    assert_eq!(parse_usd_nanos("0.1"), Some(100_000_000));
    assert_eq!(parse_usd_nanos("0.2"), Some(200_000_000));
    assert_eq!(parse_usd_nanos("0.3"), Some(300_000_000));
    assert_eq!(parse_usd_nanos("1e-5"), None);
    assert_eq!(parse_usd_nanos(""), None);

    let quote = TaskQuote {
        model: Some("flux/schnell".to_string()),
        amount_usd: Some("0.08".to_string()),
        amount: None,
        currency: Some("USD".to_string()),
        max_amount_usd: Some("0.15".to_string()),
        unit: Some("image".to_string()),
    };

    let err = evaluate_quote(&quote, Some("0.10")).expect_err("should fail cap");
    assert!(matches!(err, SparkRayError::BudgetExceeded { .. }));

    let ok = evaluate_quote(&quote, Some("0.15")).expect("should fit cap");
    assert_eq!(ok.amount_usd, "0.08");
    assert_eq!(ok.worst_case_usd, "0.15");
}

#[test]
fn rejects_non_https_remote_base_url() {
    let err = SparkRayClient::builder("sk-sr-test")
        .base_url("http://api.sparkray.ai")
        .build()
        .expect_err("must reject remote HTTP");
    assert!(matches!(err, SparkRayError::InvalidConfig(_)));
}

#[tokio::test]
async fn list_models_and_chat_completions_work_against_mock_server() {
    let handler: HandlerFn = Arc::new(|req| match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/v1/models") => {
            assert_eq!(
                req.headers.get("authorization").map(String::as_str),
                Some("Bearer sk-sr-test-key")
            );
            (
                200,
                json!({
                    "object": "list",
                    "data": [
                        { "id": "flux/schnell", "object": "model", "modality": "image" },
                        { "id": "openai/gpt-5.4-mini/chat", "object": "model", "modality": "text" }
                    ]
                })
                .to_string(),
            )
        }
        ("POST", "/v1/chat/completions") => (
            200,
            json!({
                "id": "chatcmpl_1",
                "object": "chat.completion",
                "model": "openai/gpt-5.4-mini/chat",
                "choices": [{
                    "index": 0,
                    "message": { "role": "assistant", "content": "Hello from SparkRay" },
                    "finish_reason": "stop"
                }],
                "usage": { "prompt_tokens": 10, "completion_tokens": 4, "total_tokens": 14 }
            })
            .to_string(),
        ),
        _ => (
            404,
            json!({ "error": { "message": "not found" } }).to_string(),
        ),
    });

    let (base_url, _recorded, server) = spawn_mock_server(handler).await;
    let client = SparkRayClient::builder("sk-sr-test-key")
        .base_url(&base_url)
        .build()
        .expect("client");

    let models = client.list_models().await.expect("list_models");
    assert_eq!(models.data.len(), 2);
    assert_eq!(models.data[0].id, "flux/schnell");

    let chat = client
        .chat_completions(&ChatCompletionRequest::new(
            "openai/gpt-5.4-mini/chat",
            vec![ChatMessage::user("Say hi")],
        ))
        .await
        .expect("chat");
    assert_eq!(
        chat.choices[0].message.content,
        json!("Hello from SparkRay")
    );
    server.abort();
}

#[tokio::test]
async fn guarded_task_quotes_enforces_cap_creates_and_polls_through_review_pending() {
    let polls = Arc::new(Mutex::new(0u32));
    let polls_clone = Arc::clone(&polls);

    let handler: HandlerFn = Arc::new(move |req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/v1/jobs/quote") => (
            200,
            json!({
                "code": 200,
                "data": { "amountUsd": "0.0400", "maxAmountUsd": "0.0400", "currency": "USD" }
            })
            .to_string(),
        ),
        ("POST", "/v1/tasks") => {
            assert!(req.headers.contains_key("idempotency-key"));
            let body: serde_json::Value = serde_json::from_str(&req.body).expect("json");
            assert_eq!(body["expectedCost"], json!("0.0400"));
            (
                202,
                json!({
                    "taskId": "tsk_rust_01",
                    "state": "queued",
                    "estimatedCost": "0.0400"
                })
                .to_string(),
            )
        }
        ("GET", "/v1/tasks/tsk_rust_01") => {
            let mut count = polls_clone.lock().expect("lock");
            *count += 1;
            if *count == 1 {
                (
                    200,
                    json!({
                        "taskId": "tsk_rust_01",
                        "model": "flux/schnell",
                        "state": "running",
                        "errorCode": "review_pending"
                    })
                    .to_string(),
                )
            } else {
                (
                    200,
                    json!({
                        "taskId": "tsk_rust_01",
                        "model": "flux/schnell",
                        "state": "succeeded",
                        "cost": "0.0400",
                        "settled": true,
                        "output": { "images": [{ "url": "https://cdn.example/out.png" }] }
                    })
                    .to_string(),
                )
            }
        }
        _ => (
            404,
            json!({ "error": { "message": "not found" } }).to_string(),
        ),
    });

    let (base_url, recorded, server) = spawn_mock_server(handler).await;
    let client = SparkRayClient::builder("sk-sr-test-key")
        .base_url(&base_url)
        .build()
        .expect("client");

    // 1. Cap exceeded stops BEFORE POST /v1/tasks.
    let over = client
        .create_guarded_task(
            "flux/schnell",
            json!({ "prompt": "Too expensive" }),
            Some("0.01"),
            None,
        )
        .await
        .expect_err("must reject over budget");
    assert!(matches!(over, SparkRayError::BudgetExceeded { .. }));
    assert_eq!(recorded.lock().expect("lock").len(), 1);

    // 2. Direct quote check works.
    let q = client
        .quote_task(&QuoteTaskRequest {
            model: "flux/schnell".to_string(),
            input: json!({ "prompt": "Studio lamp" }),
        })
        .await
        .expect("quote");
    assert_eq!(q.amount_usd.as_deref(), Some("0.0400"));

    // 3. Guarded create + wait succeeds after review_pending.
    let guarded = client
        .create_guarded_task(
            "flux/schnell",
            json!({ "prompt": "Studio lamp" }),
            Some("0.10"),
            Some("idem-fixed-1"),
        )
        .await
        .expect("guarded create");
    assert_eq!(guarded.task.task_id, "tsk_rust_01");
    assert_eq!(guarded.task.idempotency_key, "idem-fixed-1");

    let done = client
        .wait_for_task(
            "tsk_rust_01",
            WaitOptions {
                poll_interval: Duration::from_millis(100),
                timeout: Duration::from_secs(5),
            },
        )
        .await
        .expect("wait");
    assert_eq!(done.state, TaskState::Succeeded);
    assert_eq!(done.cost.as_deref(), Some("0.0400"));
    server.abort();
}

#[tokio::test]
async fn surfaces_409_price_changed_cleanly() {
    let handler: HandlerFn = Arc::new(|req| match (req.method.as_str(), req.path.as_str()) {
        ("POST", "/api/v1/jobs/quote") => (
            200,
            json!({ "code": 200, "data": { "amountUsd": "0.05", "currency": "USD" } }).to_string(),
        ),
        ("POST", "/v1/tasks") => (
            409,
            json!({ "error": { "code": "price_changed", "message": "review the updated price" } })
                .to_string(),
        ),
        _ => (404, "{}".to_string()),
    });

    let (base_url, _recorded, server) = spawn_mock_server(handler).await;
    let client = SparkRayClient::builder("sk-sr-test-key")
        .base_url(&base_url)
        .build()
        .expect("client");

    let err = client
        .create_guarded_task("flux/schnell", json!({}), None, None)
        .await
        .expect_err("must return 409");
    match err {
        SparkRayError::Api { status, code, .. } => {
            assert_eq!(status, 409);
            assert_eq!(code.as_deref(), Some("price_changed"));
        }
        other => panic!("unexpected error: {other:?}"),
    }
    server.abort();
}

#[test]
fn diagnostics_omit_the_key_and_rejected_url() {
    let marker = "private-test-marker";
    let builder = SparkRayClient::builder(marker).base_url(format!("invalid {marker}"));
    assert!(!format!("{builder:?}").contains(marker));
    let err = builder.build().unwrap_err();
    assert!(!err.to_string().contains(marker));
    let client = SparkRayClient::new(marker).unwrap();
    assert!(!format!("{client:?}").contains(marker));
}

#[tokio::test]
async fn task_id_is_one_segment_under_the_base_path() {
    let (url, requests, server) = spawn_mock_server(Arc::new(|_| {
        (200, json!({"taskId":"id", "state":"queued"}).to_string())
    }))
    .await;
    let client = SparkRayClient::builder("test")
        .base_url(format!("{url}/proxy/api/v1///"))
        .build()
        .unwrap();
    client.get_task("  a/b +%?#中  ").await.unwrap();
    for id in ["", " . ", ".."] {
        assert!(matches!(
            client.get_task(id).await,
            Err(SparkRayError::InvalidConfig(_))
        ));
    }
    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].path,
        "/proxy/v1/tasks/a%2Fb%20%2B%25%3F%23%E4%B8%AD"
    );
    server.abort();
}

#[tokio::test]
async fn structured_rejection_keeps_context_without_echoing_authorization() {
    let (url, _, server) = spawn_mock_server(Arc::new(|req| {
        let message = format!("invalid {}", req.headers["authorization"]);
        (
            401,
            json!({"error":{"code":"denied", "message":message}, "request_id":"body-id"})
                .to_string(),
        )
    }))
    .await;
    let client = SparkRayClient::builder("private-test-marker")
        .base_url(url)
        .build()
        .unwrap();
    let err = client.list_models().await.unwrap_err();
    assert!(!err.to_string().contains("private-test-marker"));
    assert!(!format!("{err:?}").contains("private-test-marker"));
    assert!(matches!(err, SparkRayError::Api {
        status: 401, code: Some(code), request_id: Some(id), ..
    } if code == "denied" && id == "body-id"));
    server.abort();
}

#[tokio::test]
async fn ambiguous_create_is_not_replayed_and_uses_the_callers_key() {
    let (url, requests, server) =
        spawn_mock_server(Arc::new(|_| (503, "<html>gateway details</html>".into()))).await;
    let client = SparkRayClient::builder("test")
        .base_url(url)
        .build()
        .unwrap();
    let body = sparkray::CreateTaskRequest {
        model: "m".into(),
        input: json!({}),
        expected_cost: Some("0.05".into()),
        webhook_url: None,
    };
    let err = client
        .create_task(&body, Some("  retain-this  "))
        .await
        .unwrap_err();
    assert!(!err.to_string().contains("gateway details"));
    assert!(matches!(err, SparkRayError::Api {
        status: 503, request_id: Some(id), ..
    } if id == "req-mock-1"));
    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].headers["idempotency-key"], "retain-this");
    server.abort();
}

#[tokio::test]
async fn failed_quote_envelope_stops_before_paid_submission() {
    let (url, requests, server) = spawn_mock_server(Arc::new(|_| {
        (200, json!({"code":429,"msg":"rate limited"}).to_string())
    }))
    .await;
    let client = SparkRayClient::builder("test")
        .base_url(url)
        .build()
        .unwrap();
    let err = client
        .create_guarded_task("m", json!({}), Some("0.10"), None)
        .await
        .unwrap_err();
    assert!(matches!(err, SparkRayError::Api { status: 429, .. }));
    let calls = requests.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].path, "/api/v1/jobs/quote");
    server.abort();
}

#[tokio::test]
async fn wait_deadline_bounds_the_in_flight_poll() {
    // The socket listens without ever sending a response.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let client = SparkRayClient::builder("test")
        .base_url(format!("http://{}", listener.local_addr().unwrap()))
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let poll = client.wait_for_task(
        "resume-me",
        WaitOptions {
            timeout: Duration::from_millis(50),
            ..Default::default()
        },
    );
    let err = tokio::time::timeout(Duration::from_secs(2), poll)
        .await
        .expect("poll exceeded the wait deadline")
        .unwrap_err();
    assert!(matches!(err, SparkRayError::WaitTimeout { task_id } if task_id == "resume-me"));
}

#[tokio::test]
async fn canceled_task_stops_polling_without_exposing_the_key() {
    let (url, requests, server) = spawn_mock_server(Arc::new(|_| {
        (
            200,
            json!({"taskId":"t", "state":"canceled", "errorMessage":"canceled private-test-marker"})
                .to_string(),
        )
    }))
    .await;
    let client = SparkRayClient::builder("private-test-marker")
        .base_url(url)
        .build()
        .unwrap();
    let err = client
        .wait_for_task("t", WaitOptions::default())
        .await
        .unwrap_err();
    assert!(!err.to_string().contains("private-test-marker"));
    assert!(matches!(err, SparkRayError::TaskFailed { state, .. } if state == "canceled"));
    assert_eq!(requests.lock().unwrap().len(), 1);
    server.abort();
}
