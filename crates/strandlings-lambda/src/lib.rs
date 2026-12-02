//! Serverless runtime for Strandlings: the unchanged engine, brains and API router run inside AWS Lambda,
//! with DynamoDB (through `Store`) holding the state between requests.

pub mod agentcore;
pub mod cloud;
pub mod handler;
pub mod kv;
pub mod publish;
pub mod runtime_server;
pub mod scope;
pub mod store;
pub mod tick;
pub mod turn;

/// JSON logs to stdout (CloudWatch), no timestamps (Lambda adds them).
pub fn init_logging() {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info,strands=warn".into()))
        .without_time()
        .with_target(true)
        .init();
}
