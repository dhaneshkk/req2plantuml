//! LLM-assisted drafting (feature `llm`): free prose -> controlled-English
//! requirements via any OpenAI-compatible /v1/chat/completions endpoint
//! (vLLM, llama.cpp server, Ollama, your infire fork, ...). The model only
//! drafts; acceptance is decided by the deterministic parser + gate. One
//! repair round feeds the gate's errors back.

use crate::registry::Registry;
use serde_json::json;

pub struct Draft {
    pub requirements: String,
    pub puml: String,
    pub rounds: usize,
}

fn ask(endpoint: &str, model: &str, key: Option<&str>, msgs: &serde_json::Value) -> Result<String, String> {
    let mut req = ureq::post(endpoint).set("Content-Type", "application/json");
    if let Some(k) = key {
        req = req.set("Authorization", &format!("Bearer {k}"));
    }
    let resp: serde_json::Value = req
        .send_json(json!({"model": model, "temperature": 0, "messages": msgs}))
        .map_err(|e| format!("endpoint error: {e}"))?
        .into_json()
        .map_err(|e| format!("bad JSON from endpoint: {e}"))?;
    resp["choices"][0]["message"]["content"]
        .as_str()
        .map(|s| strip_fences(s))
        .ok_or_else(|| format!("no content in response: {resp}"))
}

fn strip_fences(s: &str) -> String {
    s.lines().filter(|l| !l.trim_start().starts_with("```")).collect::<Vec<_>>().join("\n")
}

pub fn draft(prose: &str, reg: &Registry, endpoint: &str, model: &str, key: Option<&str>) -> Result<Draft, String> {
    let sys = format!(
        "You convert software requirements prose into controlled-English requirement lines.\n\
         Output ONLY the lines, no commentary. Keep the source's requirement numbers if it has them.\n\
         Every branch, loop and option must close with a line `End.`\n\
         If prose mentions a component not in the list, map it to the closest listed one only if it is \
         clearly the same thing; otherwise leave that sentence out and add `# UNMAPPED: <sentence>`.\n\n{}",
        crate::grammar_card(reg)
    );
    let mut msgs = vec![json!({"role": "system", "content": sys}), json!({"role": "user", "content": prose})];
    let mut last_err = Vec::new();
    for round in 1..=2 {
        let out = ask(endpoint, model, key, &json!(msgs))?;
        match crate::convert(&out, reg) {
            Ok(puml) => return Ok(Draft { requirements: out, puml, rounds: round }),
            Err(e) => {
                last_err = e.clone();
                msgs.push(json!({"role": "assistant", "content": out}));
                msgs.push(json!({"role": "user", "content": format!(
                    "The checker rejected it:\n- {}\nReturn the corrected full list.", e.join("\n- "))}));
            }
        }
    }
    Err(format!("draft rejected after repair round:\n- {}", last_err.join("\n- ")))
}
