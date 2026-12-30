//! An example agent that speaks AG-UI 1.0 and uses a model through a gateway that speaks
//! the Anthropic Messages API. Read the README first: the agent has no authentication
//! unless you set `AGENT_BEARER_FILE`.

mod config;
mod tools;

use std::{
    future::{Future, IntoFuture as _},
    io,
    sync::Arc,
    time::Duration,
};

use axum::Router;
use paigasus_helikon_core::{CancellationToken, LlmAgent, ModelSettings, RunConfig};
use paigasus_helikon_providers_anthropic::AnthropicModel;
use paigasus_helikon_runtime_agentcore::AgentCoreServer;
use tokio::net::TcpListener;

pub use config::{Config, ConfigError};

/// The path of the AG-UI endpoint.
pub const AGUI_PATH: &str = "/ag-ui";

/// The maximum number of model calls in one run.
const MAX_TURNS: u32 = 6;

/// The maximum number of tokens in one answer of the model.
const MAX_OUTPUT_TOKENS: u32 = 1024;

/// The time to open a connection to the gateway.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The maximum time in which the gateway sends no data. It does not include the time of a
/// tool.
const READ_TIMEOUT: Duration = Duration::from_secs(120);

/// Build the router: `POST /ag-ui` and `GET /healthz`.
pub fn app(config: Config) -> Result<Router, Box<dyn std::error::Error>> {
    // A redirect to a different host would send the header `x-api-key` to that host.
    let http = reqwest::Client::builder()
        .tls_backend_rustls()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .build()?;
    let model = AnthropicModel::messages(config.model)
        .base_url(config.gateway_url)
        .api_key(config.gateway_api_key)
        .http_client(http)
        .build()?;
    let mut settings = ModelSettings::default();
    settings.max_output_tokens = Some(MAX_OUTPUT_TOKENS);
    let agent = LlmAgent::builder::<()>()
        .name("helikon-example")
        .description("Answers questions, adds whole numbers and waits.")
        .instructions(
            "You are a small example agent. Use the tool `add` to add numbers. \
             Use the tool `wait` when the user asks you to wait. Keep your answers short.",
        )
        .model(model)
        .model_settings(settings)
        .tool(tools::Add::default())
        .tool(tools::Wait::default())
        .build();

    // The limit is on the server: its run configuration replaces the one of the agent.
    let mut run = RunConfig::default();
    run.max_turns = MAX_TURNS;
    let server = AgentCoreServer::<()>::builder()
        .agent(Arc::new(agent))
        .run_config(run)
        .with_default_context()
        .build()?;

    let mut route = server.agui_route(AGUI_PATH);
    if let Some(bearer) = config.bearer {
        route = route.auth(Arc::new(bearer));
    }
    Ok(route.router())
}

/// Serve `app` until `shutdown` completes. Then accept no new connection, and give the
/// open runs the time `drain` to end.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    shutdown: impl Future<Output = ()>,
    drain: Duration,
) -> io::Result<()> {
    let stop = CancellationToken::new();
    let server = axum::serve(listener, app).with_graceful_shutdown(stop.clone().cancelled_owned());
    let mut server = std::pin::pin!(server.into_future());
    tokio::select! {
        result = &mut server => return result,
        () = shutdown => {}
    }
    tracing::info!("the agent stops");
    stop.cancel();
    match tokio::time::timeout(drain, server).await {
        Ok(result) => result,
        Err(_) => {
            tracing::warn!("a run did not end in time; the agent stops it");
            Ok(())
        }
    }
}
