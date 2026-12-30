//! Tests of the complete agent over HTTP, against a local fake model.

#[path = "../examples/fake_model.rs"]
mod fake_model;

use std::{future::pending, time::Duration};

use axum::Router;
use paigasus_example_agent::{app, serve, Config};
use paigasus_helikon_runtime_axum::BearerAuth;
use reqwest::{RequestBuilder, StatusCode};
use serde_json::{json, Value};
use tokio::{net::TcpListener, sync::oneshot};

const BEARER: &str = "a-long-enough-test-value";

/// Start `app` on a free port of the loopback address, and give its base URL.
async fn start(app: Router) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(serve(listener, app, pending(), Duration::ZERO));
    url
}

fn agent(gateway_url: String, bearer: Option<&str>) -> Router {
    app(Config {
        model: "some-model".to_owned(),
        gateway_url,
        gateway_api_key: fake_model::KEY.to_owned(),
        bearer: bearer.map(|value| BearerAuth::new(value).unwrap()),
    })
    .unwrap()
}

/// Start the agent with a fake model.
async fn start_agent(bearer: Option<&str>) -> String {
    let model = start(fake_model::router()).await;
    start(agent(model, bearer)).await
}

fn run(url: &str, message: &str) -> RequestBuilder {
    reqwest::Client::new()
        .post(format!("{url}/ag-ui"))
        .json(&json!({
            "threadId": "thread-1",
            "runId": "run-1",
            "messages": [{"id": "message-1", "role": "user", "content": message}],
        }))
}

/// The AG-UI events of an answer.
async fn events(request: RequestBuilder) -> Vec<Value> {
    let response = request.send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.text().await.unwrap();
    body.lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .map(|data| serde_json::from_str(data).unwrap())
        .collect()
}

fn count(events: &[Value], kind: &str) -> usize {
    events.iter().filter(|event| event["type"] == kind).count()
}

#[tokio::test]
async fn a_run_calls_a_tool_and_ends_with_run_finished() {
    let url = start_agent(None).await;
    let events = events(run(&url, "What is 2 + 3?")).await;

    assert_eq!(events.first().unwrap()["type"], "RUN_STARTED");
    assert_eq!(events.last().unwrap()["type"], "RUN_FINISHED", "{events:?}");
    let result = events
        .iter()
        .find(|event| event["type"] == "TOOL_CALL_RESULT")
        .unwrap();
    assert_eq!(result["content"], "5");
    let text: String = events
        .iter()
        .filter(|event| event["type"] == "TEXT_MESSAGE_CONTENT")
        .map(|event| event["delta"].as_str().unwrap())
        .collect();
    assert_eq!(text, "The sum is 5.");
}

#[tokio::test]
async fn a_run_stops_after_six_turns() {
    let url = start_agent(None).await;
    let events = events(run(&url, fake_model::LOOP)).await;

    assert_eq!(events.last().unwrap()["type"], "RUN_ERROR", "{events:?}");
    assert_eq!(count(&events, "TOOL_CALL_START"), 6);
}

#[tokio::test]
async fn an_error_of_the_model_ends_the_run_with_an_error() {
    // This server has no route, so the model call gets a 404.
    let not_a_model = start(Router::new()).await;
    let url = start(agent(not_a_model, None)).await;
    let events = events(run(&url, "Hello")).await;
    assert_eq!(events.last().unwrap()["type"], "RUN_ERROR", "{events:?}");
}

#[tokio::test]
async fn the_agent_follows_no_redirect_with_the_key() {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let other = start(Router::new().fallback(move || {
        tx.send(()).unwrap();
        async {}
    }))
    .await;
    let gateway = start(Router::new().fallback(move || {
        let answer = axum::response::Redirect::temporary(&other);
        async { answer }
    }))
    .await;
    let url = start(agent(gateway, None)).await;
    let events = events(run(&url, "Hello")).await;
    assert_eq!(events.last().unwrap()["type"], "RUN_ERROR", "{events:?}");
    assert!(rx.try_recv().is_err(), "the other host got a request");
}

#[tokio::test]
async fn with_a_bearer_value_only_a_correct_request_starts_a_run() {
    let url = start_agent(Some(BEARER)).await;

    let response = run(&url, "Hello").send().await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = run(&url, "Hello")
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let events = events(run(&url, "Hello").bearer_auth(BEARER)).await;
    assert_eq!(events.last().unwrap()["type"], "RUN_FINISHED");
}

#[tokio::test]
async fn the_health_path_needs_no_bearer_value() {
    let url = start_agent(Some(BEARER)).await;
    let response = reqwest::get(format!("{url}/healthz")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// Start a server with one request that never gets an answer, and give the stop signal.
async fn stop_with_open_request(drain: Duration) -> Duration {
    let (arrived_tx, mut arrived_rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Router::new().route(
        "/",
        axum::routing::get(move || {
            arrived_tx.send(()).unwrap();
            pending::<()>()
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let server = tokio::spawn(serve(
        listener,
        app,
        async {
            let _ = stopped.await;
        },
        drain,
    ));
    let request = tokio::spawn(reqwest::get(url));
    arrived_rx.recv().await.unwrap();

    let start = std::time::Instant::now();
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    request.abort();
    start.elapsed()
}

#[tokio::test]
async fn a_stop_waits_for_an_open_run_only_for_the_drain_time() {
    let drain = Duration::from_millis(300);
    let elapsed = stop_with_open_request(drain).await;
    assert!(
        elapsed >= drain && elapsed < Duration::from_secs(5),
        "{elapsed:?}"
    );
}
