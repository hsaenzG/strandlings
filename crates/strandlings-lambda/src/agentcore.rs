//! Calls the agent turn in Amazon Bedrock AgentCore Runtime. One creature, one `runtimeSessionId`.

use aws_sdk_bedrockagentcore::primitives::Blob;
use strandlings_server::state::TurnOp;

use crate::runtime_server::TurnRunner;

/// Session ids must be at least 33 characters. Using the creature's id keeps a creature's turns in one microVM
/// (for as long as it stays warm) and keeps different creatures isolated from each other.
pub fn session_id_for(op: &TurnOp) -> String {
    let creature = match op {
        TurnOp::Ambient { agent } => agent,
        TurnOp::Introduce { from, .. } => from,
    };
    let clean: String = creature.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    format!("strandlings-creature-{clean}-genesis-2026")
}

pub struct AgentCoreRunner {
    client: aws_sdk_bedrockagentcore::Client,
    runtime_arn: String,
}

impl AgentCoreRunner {
    pub fn new(sdk: &aws_config::SdkConfig, runtime_arn: String) -> Self {
        Self { client: aws_sdk_bedrockagentcore::Client::new(sdk), runtime_arn }
    }
}

#[async_trait::async_trait]
impl TurnRunner for AgentCoreRunner {
    async fn run(&self, op: &TurnOp) -> Result<String, String> {
        let payload = serde_json::to_vec(op).map_err(|e| e.to_string())?;
        let out = self
            .client
            .invoke_agent_runtime()
            .agent_runtime_arn(&self.runtime_arn)
            .runtime_session_id(session_id_for(op))
            .content_type("application/json")
            .accept("application/json")
            .payload(Blob::new(payload))
            .send()
            .await
            .map_err(|e| format!("InvokeAgentRuntime: {e:?}").chars().take(400).collect::<String>())?;
        let bytes = out.response.collect().await.map_err(|e| format!("reading the runtime response: {e}"))?.into_bytes();
        let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|e| format!("runtime answered something unreadable: {e}"))?;
        if v.get("ok") == Some(&serde_json::Value::Bool(true)) {
            Ok(format!("[agentcore] {}", v.get("summary").and_then(|s| s.as_str()).unwrap_or("")))
        } else {
            Err(v.get("error").and_then(|s| s.as_str()).unwrap_or("the runtime reported a failure").to_string())
        }
    }
}
