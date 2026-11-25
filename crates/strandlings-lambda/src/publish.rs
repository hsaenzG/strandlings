//! DynamoDB stream -> AppSync Events. Only freshly inserted `EVENT#` rows are published; they are already public-safe.

use std::time::SystemTime;

use aws_credential_types::provider::ProvideCredentials;
use aws_sigv4::http_request::{SignableBody, SignableRequest, SigningSettings, sign};
use aws_sigv4::sign::v4;
use aws_smithy_runtime_api::client::identity::Identity;
use serde_json::Value;

pub const CHANNEL: &str = "dashboard/events";

/// Event documents (JSON strings) from a DynamoDB Streams batch, oldest first.
pub fn event_docs(batch: &Value) -> Vec<String> {
    batch
        .get("Records")
        .and_then(Value::as_array)
        .map(|records| {
            records
                .iter()
                .filter(|r| r.get("eventName").and_then(Value::as_str) == Some("INSERT"))
                .filter_map(|r| {
                    let img = r.pointer("/dynamodb/NewImage")?;
                    if !img.pointer("/pk/S")?.as_str()?.starts_with("EVENT#") {
                        return None;
                    }
                    Some(img.pointer("/doc/S")?.as_str()?.to_string())
                })
                .collect()
        })
        .unwrap_or_default()
}

pub struct Publisher {
    pub http_dns: String,
    pub region: String,
    pub creds: aws_credential_types::provider::SharedCredentialsProvider,
    pub http: reqwest::Client,
}

impl Publisher {
    /// AppSync Events accepts at most 5 events per publish call.
    pub async fn publish(&self, docs: &[String]) -> Result<usize, String> {
        let mut sent = 0;
        for chunk in docs.chunks(5) {
            let body = serde_json::json!({"channel": CHANNEL, "events": chunk}).to_string();
            let url = format!("https://{}/event", self.http_dns);
            let creds = self.creds.provide_credentials().await.map_err(|e| format!("credentials: {e}"))?;
            let identity: Identity = creds.into();
            let params = v4::SigningParams::builder()
                .identity(&identity)
                .region(&self.region)
                .name("appsync")
                .time(SystemTime::now())
                .settings(SigningSettings::default())
                .build()
                .map_err(|e| e.to_string())?
                .into();
            let headers = [("content-type", "application/json"), ("host", self.http_dns.as_str())];
            let signable = SignableRequest::new("POST", &url, headers.iter().copied(), SignableBody::Bytes(body.as_bytes())).map_err(|e| e.to_string())?;
            let (instructions, _) = sign(signable, &params).map_err(|e| e.to_string())?.into_parts();
            let mut req = http::Request::builder().method("POST").uri(&url).header("content-type", "application/json").body(body.clone()).map_err(|e| e.to_string())?;
            instructions.apply_to_request_http1x(&mut req);
            let mut rb = self.http.post(&url).body(body);
            for (k, v) in req.headers() {
                rb = rb.header(k.as_str(), v.as_bytes());
            }
            let res = rb.send().await.map_err(|e| e.to_string())?;
            if !res.status().is_success() {
                let status = res.status();
                let text = res.text().await.unwrap_or_default();
                return Err(format!("AppSync Events publish failed: {status} {}", text.chars().take(300).collect::<String>()));
            }
            sent += chunk.len();
        }
        Ok(sent)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_inserted_event_rows_are_published() {
        let batch = json!({"Records": [
            {"eventName": "INSERT", "dynamodb": {"NewImage": {"pk": {"S": "EVENT#2026112521"}, "sk": {"S": "1"}, "doc": {"S": "{\"seq\":1}"}}}},
            {"eventName": "INSERT", "dynamodb": {"NewImage": {"pk": {"S": "CREATURE#byte-001"}, "doc": {"S": "{\"private\":true}"}}}},
            {"eventName": "MODIFY", "dynamodb": {"NewImage": {"pk": {"S": "EVENT#2026112521"}, "doc": {"S": "{\"seq\":2}"}}}},
            {"eventName": "REMOVE", "dynamodb": {"Keys": {"pk": {"S": "EVENT#2026112521"}}}},
            {"eventName": "INSERT", "dynamodb": {"NewImage": {"pk": {"S": "AUDIT#20261125"}, "doc": {"S": "{\"audit\":1}"}}}}
        ]});
        assert_eq!(event_docs(&batch), vec!["{\"seq\":1}".to_string()]);
    }
}
