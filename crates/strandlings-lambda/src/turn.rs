//! One queued agent turn (a creature's ambient decision, or an introduction) run against the scoped world.

use std::sync::Arc;
use std::time::Duration;

use strandlings_server::flow;
use strandlings_server::state::{AppState, TurnOp};

use crate::store::{Scope, Store, StoreError};

pub struct TurnCtx {
    pub store: Arc<Store>,
    pub st: Arc<AppState>,
}

fn scope_of(op: &TurnOp) -> Scope {
    let mut sc = Scope { counters: true, reserve: true, ledger: true, ..Scope::default() };
    match op {
        TurnOp::Introduce { from, to } => {
            sc.agents.insert(from.clone());
            sc.agents.insert(to.clone());
        }
        TurnOp::Ambient { agent } => {
            sc.agents.insert(agent.clone());
        }
    }
    sc
}

impl TurnCtx {
    /// Returns a one-line summary for the logs. Errors make SQS redeliver the message (and eventually dead-letter it).
    pub async fn run(&self, op: &TurnOp) -> Result<String, String> {
        let scope = scope_of(op);
        let mut last = String::new();
        for attempt in 0..4u64 {
            let now = self.st.game.now();
            let mut loaded = self.store.load(&scope, now).await.map_err(|e| e.to_string())?;
            self.st.game.lock().world = loaded.take_world();

            let summary = match op {
                TurnOp::Introduce { from, to } => {
                    let r = self.st.brain().introduce(&self.st.game, from, to, &self.st.config.locale).await;
                    format!("introduce {from}->{to}: {:?} {}", r.source, r.summary)
                }
                TurnOp::Ambient { agent } => {
                    let r = flow::ambient(&self.st, agent, false).await;
                    format!("ambient {agent}: {:?} {} {}", r.source, r.summary, r.fallback_reason.unwrap_or_default())
                }
            };

            let world = std::mem::take(&mut self.st.game.lock().world);
            match self.store.commit(&loaded, &world, now).await {
                Ok(_) => return Ok(summary),
                Err(StoreError::Conflict(m)) => {
                    last = m;
                    tokio::time::sleep(Duration::from_millis(30 * (attempt + 1))).await;
                }
                Err(StoreError::Other(m)) => return Err(m),
            }
        }
        Err(format!("conflicting writes: {last}"))
    }
}
