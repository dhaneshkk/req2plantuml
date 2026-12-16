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
    let mut extra = json!({});
    let converted = convert_request(&user, reg, &mut extra);
    let (content, finish, ok) = match converted {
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
        "req2plantuml": {"accepted": ok, "lint": extra["lint"].clone(), "needs_human": extra["needs_human"].clone(), "proposed_constraints": extra["proposed"].clone(), "svg": extra["svg"].clone()}
    })
}

/// Convert one request. With feature `reader` and REQ2PLANTUML_READER set
/// (fixture:FILE | gliner[:DIR]) the second reader runs; with `lemmalog`
/// the accepted diagram is linted with the core + VG360 packs.
#[allow(unused_variables)]
fn convert_request(text: &str, reg: &Registry, extra: &mut Value) -> Result<String, Vec<String>> {
    #[allow(unused_mut)]
    let mut source = text.to_string();
    #[allow(unused_mut, unused_assignments)]
    let mut overrides: Vec<(String, String, String, &'static str, u32)> = Vec::new();
    #[cfg(feature = "reader")]
    if let Ok(spec) = std::env::var("REQ2PLANTUML_READER") {
        let thr = std::env::var("REQ2PLANTUML_READER_THRESHOLD").ok().and_then(|x| x.parse().ok()).unwrap_or(0.5);
        let backend = crate::constraints::backend(&spec).map_err(|e| vec![e])?;
        let mut rd = crate::reader::Reader::new(backend, reg, thr);
        let rep = crate::reader::read_source(text, reg, &mut rd);
        extra["needs_human"] = json!(rep.human.iter().map(|(i, w)| json!({"id": i, "why": w})).collect::<Vec<_>>());
        extra["proposed"] = json!(rep.proposals.iter().map(|p| json!({"id": p.req, "constraint": p.constraint, "participant": p.participant, "conf": (p.score as f64 * 1000.0).round() / 1000.0})).collect::<Vec<_>>());
        if !rep.human.is_empty() {
            return Err(rep.human.iter().map(|(i, w)| format!("{i}: NEEDS HUMAN — {w}")).collect());
        }
        source = rep.source;
        overrides = rep.overrides;
    }
    #[allow(unused_mut)]
    let mut spec = crate::parse::parse(&source, reg).map_err(|e| e.iter().map(|x| x.to_string()).collect::<Vec<_>>())?;
    #[cfg(feature = "reader")]
    crate::reader::apply_overrides(&mut spec, &overrides);
    let _ = &overrides;
    let puml = crate::emit::emit(&spec, reg);
    let g = crate::emit::gate(&puml, &spec);
    if !g.is_empty() {
        return Err(g);
    }
    #[cfg(feature = "render")]
    if let Ok(svg) = crate::render::svg(&puml) {
        extra["svg"] = json!(svg);
    }
    #[cfg(feature = "lemmalog")]
    {
        let mut st = crate::lint::Store::new(reg, &[crate::lint::CORE, crate::lint::VG360]).map_err(|e| vec![e])?;
        st.set_doc("request", crate::facts::spec_facts("request", text, &spec));
        extra["lint"] = json!(st
            .findings()
            .iter()
            .map(|f| json!({"severity": f.severity, "kind": f.kind, "subject": f.subject, "conf": f.conf_milli as f64 / 1000.0}))
            .collect::<Vec<_>>());
    }
    Ok(puml)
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
        #[cfg(feature = "render")]
        assert!(ok["req2plantuml"]["svg"].as_str().unwrap().contains("<svg"));
        let bad = handle_chat(&json!({"messages":[{"role":"user","content":"R1. Kafka sends x to Redis."}]}), &reg);
        assert_eq!(bad["req2plantuml"]["accepted"], false);
        #[cfg(feature = "lemmalog")]
        {
            let l = handle_chat(&json!({"messages":[{"role":"user","content":"R1. Detector returns boxes to Cascade."}]}), &reg);
            assert_eq!(l["req2plantuml"]["lint"][0]["kind"], "orphan_reply");
        }
    }
}
