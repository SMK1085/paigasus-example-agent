//! A fake model for tests and for a first try with no key and no cost.
//!
//! It speaks the small part of the Anthropic Messages API that the agent uses. It calls
//! the tool `add` with 2 and 3, and then it says the result. It accepts only the key
//! `fake-key`.
//!
//! ```text
//! cargo run --example fake_model              # listens on 127.0.0.1:9090
//! cargo run --example fake_model 0.0.0.0:9090
//! ```

use axum::{
    http::{header::CONTENT_TYPE, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Json, Router,
};
use serde_json::{json, Value};

pub const KEY: &str = "fake-key";

/// A last user message with this text gets a tool call each time, so the run reaches the
/// turn limit of the agent.
pub const LOOP: &str = "loop";

/// A request with this text gets an error that quotes the request.
const FAIL: &str = "fail";

pub fn router() -> Router {
    Router::new().route("/v1/messages", post(messages))
}

async fn messages(headers: HeaderMap, Json(request): Json<Value>) -> Response {
    if headers.get("x-api-key").map(|key| key.as_bytes()) != Some(KEY.as_bytes()) {
        return refuse(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "wrong key",
        );
    }
    if request["max_tokens"] != 1024 || request["stream"] != true {
        return refuse(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "the agent must ask for a stream with 1024 tokens at most",
        );
    }
    let all = request["messages"].to_string();
    if all.contains(FAIL) {
        return refuse(StatusCode::BAD_REQUEST, "invalid_request_error", &all);
    }
    let last = request["messages"]
        .as_array()
        .and_then(|messages| messages.last())
        .map(|message| message["content"].to_string())
        .unwrap_or_default();
    let has_result = last.contains("tool_result");
    let blocks = if has_result && !all.contains(LOOP) {
        json!([
            {"start": {"type": "text", "text": ""},
             "deltas": [{"type": "text_delta", "text": "The sum "},
                        {"type": "text_delta", "text": "is 5."}]}
        ])
    } else {
        json!([
            {"start": {"type": "tool_use", "id": "toolu_fake", "name": "add", "input": {}},
             "deltas": [{"type": "input_json_delta", "partial_json": "{\"numbers\":[2,"},
                        {"type": "input_json_delta", "partial_json": "3]}"}]}
        ])
    };
    let stop = if blocks[0]["start"]["type"] == "text" {
        "end_turn"
    } else {
        "tool_use"
    };
    (
        [(CONTENT_TYPE, "text/event-stream")],
        event_stream(&request["model"], &blocks, stop),
    )
        .into_response()
}

fn refuse(status: StatusCode, kind: &str, message: &str) -> Response {
    let body = json!({"type": "error", "error": {"type": kind, "message": message}});
    (status, Json(body)).into_response()
}

fn event_stream(model: &Value, blocks: &Value, stop: &str) -> String {
    let mut events = vec![json!({"type": "message_start", "message": {
        "id": "msg_fake", "type": "message", "role": "assistant", "model": model,
        "content": [], "stop_reason": null, "stop_sequence": null,
        "usage": {"input_tokens": 1, "output_tokens": 1},
    }})];
    for (index, block) in blocks.as_array().into_iter().flatten().enumerate() {
        events.push(json!({
            "type": "content_block_start", "index": index, "content_block": block["start"],
        }));
        for delta in block["deltas"].as_array().into_iter().flatten() {
            events.push(json!({"type": "content_block_delta", "index": index, "delta": delta}));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
    }
    events.push(json!({
        "type": "message_delta",
        "delta": {"stop_reason": stop, "stop_sequence": null},
        "usage": {"output_tokens": 5},
    }));
    events.push(json!({"type": "message_stop"}));
    events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

#[tokio::main]
#[allow(
    dead_code,
    reason = "the integration test includes this file as a module"
)]
async fn main() -> std::io::Result<()> {
    let address = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:9090".to_owned());
    let listener = tokio::net::TcpListener::bind(&address).await?;
    println!(
        "the fake model listens on http://{}",
        listener.local_addr()?
    );
    axum::serve(listener, router()).await
}
