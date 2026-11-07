//! Spike D: a throwaway HTTPS stub that stands in for `account-d.docusign.com`
//! and `demo.docusign.net` inside an isolated Docker network.
//!
//! `sdkstub <cert.pem> <key.pem> [bind_addr]` (default `0.0.0.0:443`).
//!
//! Every request is logged (method, Host, path, selected headers). The token
//! call logs the raw form body and the decoded JWT header and payload exactly
//! as sent (Review Focus 4: the raw `aud`). The JWT signature is not checked.

use std::net::SocketAddr;

use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Request},
    http::{HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Value, json};

const ACCOUNT_ID: &str = "00000000-0000-0000-0000-000000000001";
const ENVELOPE_ID: &str = "11111111-1111-1111-1111-111111111111";

fn json_response(status: StatusCode, body: Value) -> Response {
    (status, [("content-type", "application/json")], body.to_string()).into_response()
}

/// Logs every request line before routing, so a call the stub does not
/// implement still shows up with its Host.
async fn log_request(req: Request, next: Next) -> Response {
    let h = req.headers();
    let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).unwrap_or("-").to_string();
    println!(
        "REQ {} host={} {} content-type={} user-agent={} authorization={}",
        req.method(),
        get("host"),
        req.uri(),
        get("content-type"),
        get("user-agent"),
        get("authorization"),
    );
    let resp = next.run(req).await;
    println!("RES {}", resp.status().as_u16());
    resp
}

fn decode_segment(seg: &str) -> String {
    match URL_SAFE_NO_PAD.decode(seg.trim_end_matches('=')) {
        Ok(b) => String::from_utf8_lossy(&b).into_owned(),
        Err(e) => format!("<base64url decode error: {e}>"),
    }
}

async fn token(headers: HeaderMap, body: Bytes) -> Response {
    let raw = String::from_utf8_lossy(&body);
    println!("TOKEN raw-body: {raw}");
    let ct = headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut assertion: Option<String> = None;
    if ct.contains("json") || raw.trim_start().starts_with('{') {
        if let Ok(v) = serde_json::from_slice::<Value>(&body) {
            for (k, val) in v.as_object().into_iter().flatten() {
                println!("TOKEN json {k} = {val}");
            }
            assertion = v.get("assertion").and_then(Value::as_str).map(str::to_string);
        }
    } else {
        for (k, v) in form_urlencoded::parse(&body) {
            println!("TOKEN form {k} = {v}");
            if k == "assertion" {
                assertion = Some(v.into_owned());
            }
        }
    }
    match assertion {
        Some(jwt) => {
            let parts: Vec<&str> = jwt.split('.').collect();
            println!("TOKEN jwt segments: {}", parts.len());
            if let Some(h) = parts.first() {
                println!("TOKEN jwt header (raw): {}", decode_segment(h));
            }
            if let Some(p) = parts.get(1) {
                let payload = decode_segment(p);
                println!("TOKEN jwt payload (raw): {payload}");
                if let Ok(v) = serde_json::from_str::<Value>(&payload) {
                    // Printed as a JSON value so quoting, scheme and port stay visible.
                    println!("TOKEN jwt aud (raw JSON value): {}", v.get("aud").unwrap_or(&Value::Null));
                    println!("TOKEN jwt scope (raw JSON value): {}", v.get("scope").unwrap_or(&Value::Null));
                }
            }
        }
        None => println!("TOKEN no assertion found"),
    }
    json_response(
        StatusCode::OK,
        json!({"access_token": "stub", "token_type": "Bearer", "expires_in": 3600}),
    )
}

async fn userinfo() -> Response {
    json_response(
        StatusCode::OK,
        json!({
            "sub": "33333333-3333-3333-3333-333333333333",
            "name": "Spike User",
            "given_name": "Spike",
            "family_name": "User",
            "email": "signer@example.test",
            "accounts": [{
                "account_id": ACCOUNT_ID,
                "is_default": true,
                "account_name": "Spike",
                "base_uri": "https://demo.docusign.net"
            }]
        }),
    )
}

/// Replaces long strings (base64 documents) with their length so the log
/// stays readable.
fn redact(v: &mut Value) {
    match v {
        Value::String(s) if s.len() > 200 => *s = format!("<{} chars>", s.len()),
        Value::Array(a) => a.iter_mut().for_each(redact),
        Value::Object(o) => o.values_mut().for_each(redact),
        _ => {}
    }
}

fn log_body(tag: &str, body: &Bytes) {
    match serde_json::from_slice::<Value>(body) {
        Ok(mut v) => {
            redact(&mut v);
            println!("{tag} body: {v}");
        }
        Err(_) => println!("{tag} body (non-JSON, {} bytes)", body.len()),
    }
}

async fn create_envelope(Path(account): Path<String>, body: Bytes) -> Response {
    println!("ENVELOPES account={account}");
    log_body("ENVELOPES", &body);
    json_response(
        StatusCode::CREATED,
        json!({
            "envelopeId": ENVELOPE_ID,
            "status": "sent",
            "statusDateTime": "2026-11-06T00:00:00.0000000Z",
            "uri": format!("/envelopes/{ENVELOPE_ID}")
        }),
    )
}

async fn recipient_view(Path((account, envelope)): Path<(String, String)>, body: Bytes) -> Response {
    println!("VIEWS/RECIPIENT account={account} envelope={envelope}");
    log_body("VIEWS/RECIPIENT", &body);
    json_response(
        StatusCode::CREATED,
        json!({"url": "https://demo.docusign.net/spike-signing"}),
    )
}

async fn fallback(body: Bytes) -> Response {
    log_body("UNIMPLEMENTED", &body);
    json_response(
        StatusCode::NOT_FOUND,
        json!({"errorCode": "SPIKE_NOT_IMPLEMENTED", "message": "spike"}),
    )
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: sdkstub <cert.pem> <key.pem> [bind_addr]");
        std::process::exit(2);
    }
    let addr: SocketAddr = args.get(3).map(String::as_str).unwrap_or("0.0.0.0:443").parse().expect("bind addr");

    rustls::crypto::ring::default_provider()
        .install_default()
        .expect("install ring provider");
    let tls = axum_server::tls_rustls::RustlsConfig::from_pem_file(&args[1], &args[2])
        .await
        .expect("load cert/key");

    let app = Router::new()
        .route("/oauth/token", post(token))
        .route("/oauth/userinfo", get(userinfo))
        .route("/restapi/v2.1/accounts/{account_id}/envelopes", post(create_envelope))
        .route(
            "/restapi/v2.1/accounts/{account_id}/envelopes/{envelope_id}/views/recipient",
            post(recipient_view),
        )
        .fallback(fallback)
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn(log_request));

    println!("sdkstub listening on https://{addr}");
    axum_server::bind_rustls(addr, tls)
        .serve(app.into_make_service())
        .await
        .expect("serve");
}
