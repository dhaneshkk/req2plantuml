pub mod emit;
pub mod facts;
#[cfg(feature = "render")]
pub mod render;
#[cfg(feature = "lemmalog")]
pub mod lint;
#[cfg(feature = "lemmalog")]
pub mod cli_lint;
#[cfg(feature = "reader")]
pub mod reader;
#[cfg(feature = "reader")]
pub mod constraints;
#[cfg(feature = "gliner")]
pub mod gliner_backend;
pub mod mcc;
pub mod parse;
pub mod registry;
pub mod server;
#[cfg(feature = "llm")]
pub mod llm;

use registry::Registry;

/// Full deterministic pipeline: parse -> emit -> gate. Returns PlantUML or
/// the list of problems (parse errors or gate violations).
pub fn convert(src: &str, reg: &Registry) -> Result<String, Vec<String>> {
    let spec = parse::parse(src, reg).map_err(|e| e.iter().map(|x| x.to_string()).collect::<Vec<_>>())?;
    let puml = emit::emit(&spec, reg);
    let g = emit::gate(&puml, &spec);
    if g.is_empty() { Ok(puml) } else { Err(g) }
}

/// Grammar card shared by the LLM drafter and the server's error replies.
pub fn grammar_card(reg: &Registry) -> String {
    let mut s = String::from(
"Write ONE requirement per line, each starting with an ID (R1, R2.1, AC-3).
Message:      <Sender> <verb phrase> to <Receiver>[ via ...].
  verbs returns/replies/acknowledges => reply; publishes/emits/streams/notifies => async.
  <Receiver> receives/gets/reads <thing> from <Sender>.   (reversed)
Self-check:   <Participant> validates/hashes/updates <thing>.
Branch:       R5. If <condition>:   ...   R6. Otherwise[ if <cond>]:   ...   End.
Loop:         R7. For each <x>: ... End.     Optional: R8. Optionally <cond>: ... End.
Parallel:     R9. In parallel: ... R10. Meanwhile: ... End.
Constraint:   R11. Note on <Participant>[, <Participant>]: <timeout / SLA / retention>.
Use ONLY these participants (any listed alias):\n");
    for p in &reg.parts {
        s.push_str(&format!("  {:<9} {} — {}\n", p.id, p.repo, p.aliases.join(", ")));
    }
    s
}
