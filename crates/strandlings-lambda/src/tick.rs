//! The minute tick: decide which creatures are due for a cloud decision and queue one turn for each.
//! The work is claimed with a conditional update (move the due time forward) so two ticks never queue the same creature.

use strandlings_core::model::{AutonomyConfig, Ms};
use strandlings_core::util::h64;
use strandlings_server::state::{TurnOp, TurnSink};

use crate::kv::{Cond, Kv};
use crate::store::FAR_FUTURE;

/// Returns the number of turns queued.
pub async fn tick(kv: &dyn Kv, sink: &dyn TurnSink, now: Ms) -> Result<usize, String> {
    let cfg: AutonomyConfig = match kv.get("CONFIG", "META").await.map_err(|e| e.to_string())? {
        Some(item) => serde_json::from_str(item.get("config").unwrap_or("{}")).map_err(|e| e.to_string())?,
        None => AutonomyConfig::default(),
    };
    // The presenter's switches stop everything here, before any queue message or model call exists.
    if !cfg.enabled || !cfg.cloud_enabled || cfg.offline_mode || cfg.quiet_mode {
        return Ok(0);
    }
    let upper = format!("{now:013}#~");
    let due = kv.query_gsi("ROSTER", Some(&upper)).await.map_err(|e| e.to_string())?;
    let mut queued = 0;
    for item in due {
        let (Some(old_due), Some(gsi_sk)) = (item.get("due"), item.get("gsi1sk")) else { continue };
        if old_due == FAR_FUTURE {
            continue;
        }
        let Some(id) = item.pk.strip_prefix("CREATURE#") else { continue };
        let span = cfg.cloud_decision_interval_s as i64 * 1000;
        let j = cfg.jitter_pct as i64;
        let delta = (h64(&[id, "due", &now.to_string()]) % (2 * j as u64 + 1)) as i64 - j;
        let next = (now + span * (100 + delta) / 100).to_string();
        let claimed = kv
            .update_if(&item.pk, &item.sk, vec![("due".into(), next.clone()), ("gsi1sk".into(), format!("{next:0>13}#{id}"))], Cond::AttrEq("gsi1sk".into(), gsi_sk.to_string()))
            .await
            .map_err(|e| e.to_string())?;
        if claimed {
            sink.enqueue(TurnOp::Ambient { agent: id.to_string() }).await?;
            queued += 1;
        }
    }
    Ok(queued)
}
