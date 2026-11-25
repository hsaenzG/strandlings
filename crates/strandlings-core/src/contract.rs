//! Versioned wire contracts shared by firmware, backend, simulator and dashboard.
//! JSON Schemas are generated from these types into `contracts/` (see the `schemas` test).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::content::Content;
use crate::model::{Ms, SCHEMA_VERSION, Slot};

pub const MAX_TEXT_CHARS: usize = 84; // 4 lines x 21 chars of the 6x8 font on a 128x64 OLED
pub const MAX_DURATION_MS: u32 = 120_000;

/// MQTT-style topic names. In the local build the same logical channels are served over HTTP;
/// AWS IoT Core transport is a documented, not-yet-provisioned target.
pub fn topic(device_id: &str, channel: &str) -> String {
    format!("strandlings/v1/devices/{device_id}/{channel}")
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    DisplayExpression { expression: String },
    DisplayMessage { text: String, duration_ms: u32 },
    SetLed { r: u8, g: u8, b: u8, pattern: String },
    PlaySound { tone: String },
    EquipItem { slot: Slot, item_id: Option<String> },
    StartActivity { activity: String, duration_s: u32, start_at: Ms, prop: Option<String> },
    PlayAwakening { greeting: String, serial: String, starter_item: Option<String>, species: String, expression: String },
    Celebrate { animation: String, start_at: Ms, duration_ms: u32, message: String },
    SetPolicy { cloud_enabled: bool, offline_mode: bool, quiet_mode: bool, local_min_s: u32, local_max_s: u32 },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DeviceCommand {
    pub schema_version: u32,
    pub command_id: String,
    pub correlation_id: String,
    pub device_id: String,
    pub seq: u64,
    pub issued_at: Ms,
    pub expires_at: Ms,
    pub actions: Vec<Action>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeviceEventType {
    ButtonPressed,
    Heartbeat,
    ProximitySeen,
    ActivityStarted,
    ActivityFinished,
    CommandAck,
}

/// Device -> backend event envelope.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DeviceEvent {
    pub schema_version: u32,
    pub event_id: String,
    pub device_id: String,
    pub event_type: DeviceEventType,
    pub timestamp: Ms,
    pub payload: serde_json::Value,
}

pub const EXPRESSIONS: [&str; 11] =
    ["neutral", "happy", "curious", "sleeping", "excited", "confused", "celebrating", "sad", "thinking", "offline", "wink"];
pub const LED_PATTERNS: [&str; 4] = ["solid", "pulse", "rainbow", "off"];
pub const TONES: [&str; 5] = ["chirp", "hello", "success", "celebrate", "error"];

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("invalid command: {0}")]
pub struct ContractError(pub String);

/// Validates a command against supported safe values before it is queued or accepted by firmware.
pub fn validate_command(cmd: &DeviceCommand, content: &Content) -> Result<(), ContractError> {
    let bad = |m: String| Err(ContractError(m));
    if cmd.schema_version != SCHEMA_VERSION {
        return bad(format!("unsupported schema_version {}", cmd.schema_version));
    }
    if cmd.actions.is_empty() || cmd.actions.len() > 8 {
        return bad("actions must contain 1..=8 entries".into());
    }
    if cmd.expires_at <= cmd.issued_at {
        return bad("expires_at must be after issued_at".into());
    }
    for a in &cmd.actions {
        match a {
            Action::DisplayExpression { expression } if !EXPRESSIONS.contains(&expression.as_str()) => {
                return bad(format!("unknown expression {expression}"));
            }
            Action::DisplayMessage { text, duration_ms } => {
                if text.chars().count() > MAX_TEXT_CHARS || text.chars().any(char::is_control) {
                    return bad("message too long or contains control characters".into());
                }
                if *duration_ms == 0 || *duration_ms > MAX_DURATION_MS {
                    return bad("message duration out of range".into());
                }
            }
            Action::SetLed { pattern, .. } if !LED_PATTERNS.contains(&pattern.as_str()) => {
                return bad(format!("unknown led pattern {pattern}"));
            }
            Action::PlaySound { tone } if !TONES.contains(&tone.as_str()) => return bad(format!("unknown tone {tone}")),
            Action::EquipItem { slot, item_id: Some(id) } => match content.items.get(id) {
                Some(def) if def.slot == *slot => {}
                Some(_) => return bad(format!("item {id} does not fit slot {}", slot.as_str())),
                None => return bad(format!("unknown item {id}")),
            },
            Action::StartActivity { activity, duration_s, .. } => {
                let Some(def) = content.activities.get(activity) else {
                    return bad(format!("unknown activity {activity}"));
                };
                if *duration_s == 0 || *duration_s > 300 {
                    return bad("activity duration out of range".into());
                }
                let _ = def;
            }
            Action::Celebrate { duration_ms, message, .. } => {
                if *duration_ms > MAX_DURATION_MS || message.chars().count() > MAX_TEXT_CHARS {
                    return bad("celebration out of range".into());
                }
            }
            Action::PlayAwakening { greeting, .. } if greeting.chars().count() > MAX_TEXT_CHARS => {
                return bad("greeting too long".into());
            }
            _ => {}
        }
    }
    Ok(())
}
