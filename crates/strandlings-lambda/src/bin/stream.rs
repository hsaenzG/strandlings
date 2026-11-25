//! DynamoDB Streams consumer: publish new dashboard events to AppSync Events.
use std::sync::Arc;

use lambda_runtime::{Error, LambdaEvent, run, service_fn};
use serde_json::{Value, json};
use strandlings_lambda::cloud::env;
use strandlings_lambda::publish::{Publisher, event_docs};

#[tokio::main]
async fn main() -> Result<(), Error> {
    strandlings_lambda::init_logging();
    let sdk = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
    let creds = sdk.credentials_provider().ok_or_else(|| -> Error { "no AWS credentials provider".into() })?;
    let publisher = Arc::new(Publisher {
        http_dns: env("EVENTS_HTTP_DNS").map_err(|e| -> Error { e.into() })?,
        region: sdk.region().map(|r| r.to_string()).unwrap_or_else(|| "us-east-1".into()),
        creds,
        http: reqwest::Client::new(),
    });
    run(service_fn(move |ev: LambdaEvent<Value>| {
        let p = publisher.clone();
        async move {
            let docs = event_docs(&ev.payload);
            if docs.is_empty() {
                return Ok::<Value, Error>(json!({"published": 0}));
            }
            // An error makes DynamoDB Streams retry the batch (3 attempts, then the DLQ).
            let n = p.publish(&docs).await.map_err(|e| -> Error { e.into() })?;
            tracing::info!(target: "strandlings::stream", published = n, "published");
            Ok(json!({"published": n}))
        }
    }))
    .await
}
