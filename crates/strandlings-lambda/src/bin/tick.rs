//! EventBridge Scheduler target, every minute: queue a turn for each creature whose cloud decision is due.
use std::sync::Arc;

use lambda_runtime::{Error, LambdaEvent, run, service_fn};
use serde_json::{Value, json};
use strandlings_lambda::cloud::runtime_from_env;
use strandlings_lambda::tick::tick;

#[tokio::main]
async fn main() -> Result<(), Error> {
    strandlings_lambda::init_logging();
    let rt = Arc::new(runtime_from_env(false, 1).await.map_err(|e| -> Error { e.into() })?);
    run(service_fn(move |_: LambdaEvent<Value>| {
        let rt = rt.clone();
        async move {
            let sink = rt.st.turns.clone().ok_or_else(|| -> Error { "AGENT_QUEUE_URL is not set".into() })?;
            let queued = tick(rt.kv.as_ref(), sink.as_ref(), rt.st.game.now()).await.map_err(|e| -> Error { e.into() })?;
            tracing::info!(target: "strandlings::tick", queued, "tick");
            Ok::<Value, Error>(json!({"queued": queued}))
        }
    }))
    .await
}
