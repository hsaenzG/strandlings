//! HTTP API Lambda (API Gateway HTTP API, payload format 2.0).
use std::sync::Arc;

use lambda_http::{Body, Error, Request, Response, run, service_fn};
use strandlings_lambda::cloud::api_ctx_from_env;
use strandlings_lambda::handler::ApiCtx;

async fn handle(ctx: Arc<ApiCtx>, req: Request) -> Result<Response<Body>, Error> {
    let (parts, body) = req.into_parts();
    let bytes = match body {
        Body::Text(t) => t.into_bytes(),
        Body::Binary(b) => b,
        _ => vec![],
    };
    let uri = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| parts.uri.path().to_string());
    let headers: Vec<(String, String)> = parts.headers.iter().filter_map(|(k, v)| Some((k.to_string(), v.to_str().ok()?.to_string()))).collect();
    let reply = ctx.serve(parts.method.as_str(), &uri, &headers, bytes).await;

    let textual = reply.headers.iter().any(|(k, v)| k == "content-type" && (v.starts_with("text/") || v.starts_with("application/json") || v.contains("svg")));
    let mut res = Response::builder().status(reply.status);
    for (k, v) in &reply.headers {
        res = res.header(k, v);
    }
    let body = if textual { Body::Text(String::from_utf8_lossy(&reply.body).into_owned()) } else { Body::Binary(reply.body) };
    Ok(res.body(body)?)
}

#[tokio::main]
async fn main() -> Result<(), Error> {
    strandlings_lambda::init_logging();
    let ctx = Arc::new(api_ctx_from_env().await.map_err(|e| -> Error { e.into() })?);
    run(service_fn(move |req: Request| handle(ctx.clone(), req))).await
}
