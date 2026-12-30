//! The program: read the settings, listen on `0.0.0.0:8080`, stop on SIGTERM.

use std::{error::Error, process::ExitCode, time::Duration};

use paigasus_example_agent::{app, serve, Config, AGUI_PATH};
use tokio::{
    net::TcpListener,
    signal::unix::{signal, SignalKind},
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    field::MakeExt as _, filter::Targets, fmt::format::debug_fn, layer::SubscriberExt as _,
    util::SubscriberInitExt as _,
};

const ADDRESS: &str = "0.0.0.0:8080";

/// The time for open runs after SIGTERM. Kubernetes kills a container after 30 s by default.
const DRAIN: Duration = Duration::from_secs(20);

/// The filter is fixed, and `RUST_LOG` has no effect. A library can write a part of a
/// message or of an answer in a log line below `ERROR`, so only this program and the
/// bearer check write such lines.
fn log_filter() -> Targets {
    Targets::new()
        .with_default(LevelFilter::ERROR)
        .with_target("paigasus_example_agent", LevelFilter::INFO)
        .with_target("paigasus::runtime_axum::auth", LevelFilter::WARN)
}

#[tokio::main]
async fn main() -> ExitCode {
    // Only known fields show their value. The field `error` of a library can hold an answer
    // of the gateway, and that answer can hold a part of a message.
    let fields = debug_fn(|writer, field, value| match field.name() {
        "message" => write!(writer, "{value:?}"),
        "model" | "cause" => write!(writer, "{field}={value:?}"),
        _ => write!(writer, "{field}=<hidden>"),
    })
    .delimited(" ");
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().fmt_fields(fields))
        .with(log_filter())
        .init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // No error of this program holds the key or the bearer value.
            let cause = error.source().map(ToString::to_string);
            tracing::error!(cause, "{error}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<(), Box<dyn Error>> {
    let config = Config::from_env()?;
    if config.bearer.is_none() {
        tracing::warn!(
            "AGENT_BEARER_FILE is not set: the agent has NO authentication. \
             A network rule must limit who can connect."
        );
    }
    let model = config.model.clone();
    let app = app(config)?;

    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let shutdown = async move {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    };

    let listener = TcpListener::bind(ADDRESS).await?;
    tracing::info!(%model, "AG-UI at http://{ADDRESS}{AGUI_PATH}");
    serve(listener, app, shutdown, DRAIN).await?;
    Ok(())
}
