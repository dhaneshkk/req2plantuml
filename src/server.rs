//! Minimal OpenAI-compatible endpoint (std::net, no async runtime):
//!   GET  /v1/models
//!   POST /v1/chat/completions   — last user message = requirements text,
//!                                 assistant content = PlantUML (or the errors)
//! Lets any OpenAI client, agent framework or IDE plugin call the converter.

use crate::registry::Registry;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MODEL_ID: &str = "req2plantuml-deterministic";

pub fn handle_chat(body: &Value, reg: &Registry) -> Value {
    let msgs = body["messages"].as_array().cloned().unwrap_or_default();
    let user = msgs
        .iter()
        .rev()
        .find(|m| m["role"] == "user")
        .and_then(|m| match &m["content"] {
            Value::String(s) => Some(s.clone()),
            Value::Array(parts) => Some(
                parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            ),
            _ => None,
        })
        .unwrap_or_default();
    let (content, finish, ok) = match crate::convert(&user, reg) {
        Ok(p) => (p, "stop", true),
        Err(e) => (
            format!("REJECTED\n- {}\n\n{}", e.join("\n- "), crate::grammar_card(reg)),
            "stop",
            false,
        ),
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    json!({
        "id": format!("chatcmpl-req2plantuml-{now}"),
        "object": "chat.completion",
        "created": now,
        "model": MODEL_ID,
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": content},
            "finish_reason": finish
        }],
        "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0},
        "req2plantuml": {"accepted": ok}
    })
}

fn respond(mut s: &TcpStream, code: &str, v: &Value) {
    let b = v.to_string();
    let _ = write!(
        s,
        "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n{b}",
        b.len()
    );
}

fn serve_one(stream: TcpStream, reg: &Registry) -> std::io::Result<()> {
    let mut r = BufReader::new(stream.try_clone()?);
    let mut start = String::new();
    r.read_line(&mut start)?;
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        r.read_line(&mut h)?;
        let h = h.trim_end();
        if h.is_empty() { break; }
        if let Some((k, v)) = h.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    if len > 4 << 20 {
        respond(&stream, "413 Payload Too Large", &json!({"error": {"message": "max 4 MiB"}}));
        return Ok(());
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    let mut parts = start.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    match (method, path) {
        ("GET", "/v1/models") => respond(&stream, "200 OK", &json!({
            "object": "list",
            "data": [{"id": MODEL_ID, "object": "model", "owned_by": "dhaneshkk"}]
        })),
        ("POST", "/v1/chat/completions") | ("POST", "/chat/completions") => {
            match serde_json::from_slice::<Value>(&buf) {
                Ok(v) => respond(&stream, "200 OK", &handle_chat(&v, reg)),
                Err(e) => respond(&stream, "400 Bad Request", &json!({"error": {"message": e.to_string()}})),
            }
        }
        ("OPTIONS", _) => respond(&stream, "204 No Content", &json!({})),
        _ => respond(&stream, "404 Not Found", &json!({"error": {"message": "not found"}})),
    }
    Ok(())
}

pub fn serve(addr: &str, reg: Registry) -> std::io::Result<()> {
    let l = TcpListener::bind(addr)?;
    eprintln!("req2plantuml listening on http://{addr}/v1/chat/completions");
    for s in l.incoming() {
        match s {
            Ok(s) => { if let Err(e) = serve_one(s, &reg) { eprintln!("conn error: {e}"); } }
            Err(e) => eprintln!("accept error: {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_roundtrip() {
        let reg = Registry::builtin();
        let ok = handle_chat(&json!({"model":"x","messages":[{"role":"user","content":"R1. Camera streams frame to Detector."}]}), &reg);
        assert_eq!(ok["req2plantuml"]["accepted"], true);
        assert!(ok["choices"][0]["message"]["content"].as_str().unwrap().starts_with("@startuml"));
        let bad = handle_chat(&json!({"messages":[{"role":"user","content":"R1. Kafka sends x to Redis."}]}), &reg);
        assert_eq!(bad["req2plantuml"]["accepted"], false);
    }
}
