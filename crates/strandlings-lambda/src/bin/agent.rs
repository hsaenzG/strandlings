//! SQS consumer: one Strands Harness turn per message, for one creature.
use std::sync::Arc;

use aws_lambda_events::event::sqs::{BatchItemFailure, SqsBatchResponse, SqsEvent};
use lambda_runtime::{Error, LambdaEvent, run, service_fn};
use strandlings_lambda::cloud::{env_or, runtime_from_env};
use strandlings_lambda::agentcore::AgentCoreRunner;
use strandlings_lambda::runtime_server::TurnRunner;
use strandlings_lambda::turn::TurnCtx;
use strandlings_server::state::TurnOp;

async fn handle(ctx: Arc<dyn TurnRunner>, event: LambdaEvent<SqsEvent>) -> Result<SqsBatchResponse, Error> {
    let mut failures = vec![];
    for rec in event.payload.records {
        let id = rec.message_id.clone().unwrap_or_default();
        let outcome = match serde_json::from_str::<TurnOp>(rec.body.as_deref().unwrap_or("")) {
            Ok(op) => ctx.run(&op).await,
            Err(e) => Err(format!("unreadable message: {e}")),
        };
        match outcome {
            Ok(summary) => tracing::info!(target: "strandlings::turn", %summary, "turn done"),
            Err(e) => {
                tracing::error!(target: "strandlings::turn", error = %e, "turn failed");
                let mut f = BatchItemFailure::default();
                f.item_identifier = id;
                failures.push(f);
            }
        }
    }
    let mut res = SqsBatchResponse::default();
    res.batch_item_failures = failures;
    Ok(res)
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    strandlings_lambda::init_logging();
    // The harness is configured not to write (no sessions, memory or skills); /tmp is the only writable place anyway.
    let _ = std::env::set_current_dir("/tmp");
    // With AGENTCORE_RUNTIME_ARN set this function is a thin forwarder: the queue stays as the buffer, and the turn runs in
    // Amazon Bedrock AgentCore Runtime (one microVM per creature). Without it the turn runs here, as before: that is the rollback.
    let ctx: Arc<dyn TurnRunner> = match std::env::var("AGENTCORE_RUNTIME_ARN") {
        Ok(arn) if !arn.is_empty() => {
            let sdk = aws_config::load_defaults(aws_config::BehaviorVersion::latest()).await;
            tracing::info!("turns run in AgentCore Runtime");
            Arc::new(AgentCoreRunner::new(&sdk, arn))
        }
        _ => {
            let timeout: u64 = env_or("MODEL_TIMEOUT_S", "25").parse().unwrap_or(25);
            let rt = runtime_from_env(false, timeout).await.map_err(|e| -> Error { e.into() })?;
            tracing::info!("turns run inside this Lambda");
            Arc::new(TurnCtx { store: rt.store, st: rt.st })
        }
    };
    run(service_fn(move |ev: LambdaEvent<SqsEvent>| handle(ctx.clone(), ev))).await
}
