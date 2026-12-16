//! PlantUML emitter and the post-emit gate.
//!
//! The gate re-reads the *emitted text* (not the AST), so it also catches
//! hand edits or LLM output pasted straight into a .puml file:
//!   1. block balance  — same `run` function that lean/Req2PlantUml.lean proves about
//!   2. traceability   — every requirement ID appears exactly once as `[ID]`
//!   3. closed world   — every arrow endpoint is a declared participant
//!   4. renders        — plantuml-rs renders it in-process (feature `render`, default)

use crate::parse::{Spec, Stmt};
use crate::registry::Registry;
use std::collections::{BTreeSet, HashMap};

pub fn emit(spec: &Spec, reg: &Registry) -> String {
    let mut used = BTreeSet::new();
    collect(&spec.body, &mut used);
    let mut o = String::new();
    o.push_str("@startuml\n");
    if let Some(t) = &spec.title {
        o.push_str(&format!("title {t}\n"));
    }
    o.push_str("autonumber \"<b>[00]\"\nskinparam responseMessageBelowArrow true\nskinparam sequenceMessageAlign center\nhide footbox\n\n");
    // registry order keeps diagrams stable across runs
    for p in &reg.parts {
        if used.contains(p.id.as_str()) {
            o.push_str(&format!("' repo: {}\n{} \"{}\" as {}\n", p.repo, p.kind, p.label, p.id));
        }
    }
    o.push('\n');
    body(&spec.body, 0, &mut o);
    o.push_str("@enduml\n");
    o
}

fn collect<'a>(b: &'a [Stmt], used: &mut BTreeSet<&'a str>) {
    for s in b {
        match s {
            Stmt::Msg { from, to, .. } => { used.insert(from); used.insert(to); }
            Stmt::Note { over, .. } => over.iter().for_each(|x| { used.insert(x); }),
            Stmt::Group { branches, .. } => branches.iter().for_each(|br| collect(&br.body, used)),
        }
    }
}

fn body(b: &[Stmt], d: usize, o: &mut String) {
    let ind = "  ".repeat(d);
    for s in b {
        match s {
            Stmt::Msg { id, from, to, arrow, label, conf_milli, via } => {
                if *via == crate::parse::Via::Reader {
                    o.push_str(&format!("{ind}' via=gliner conf={:.3} [{id}]\n", *conf_milli as f64 / 1000.0));
                }
                o.push_str(&format!("{ind}{from} {arrow} {to} : {label} [{id}]\n"));
            }
            Stmt::Note { id, over, text, constraint } => {
                let tag = if *constraint { "<b>constraint</b> " } else { "" };
                o.push_str(&format!("{ind}note over {} : {tag}{text} [{id}]\n", over.join(", ")));
            }
            Stmt::Group { kind, branches } => {
                for (i, br) in branches.iter().enumerate() {
                    let kw = if i == 0 { kind.name() } else { "else" };
                    o.push_str(&format!("{ind}{kw} {} — {}\n", br.id, br.label));
                    body(&br.body, d + 1, o);
                }
                o.push_str(&format!("{ind}end\n"));
            }
        }
    }
}

// ---------------------------------------------------------------- gate

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tok { Open, Close, Other }

/// Mirrors `run` in lean/Req2PlantUml.lean: depth counter, fails on underflow.
pub fn run(mut d: u64, toks: &[Tok]) -> Option<u64> {
    for t in toks {
        d = match t {
            Tok::Open => d + 1,
            Tok::Close => d.checked_sub(1)?,
            Tok::Other => d,
        };
    }
    Some(d)
}

const KINDS: &[&str] = &["actor", "participant", "boundary", "control", "database", "queue", "collections", "entity"];
const OPENERS: &[&str] = &["alt", "opt", "loop", "par", "break", "critical", "group"];

pub fn tokens(puml: &str) -> Vec<Tok> {
    puml.lines()
        .map(|l| {
            let w = l.split_whitespace().next().unwrap_or("");
            if OPENERS.contains(&w) { Tok::Open } else if w == "end" { Tok::Close } else { Tok::Other }
        })
        .collect()
}

pub fn gate(puml: &str, spec: &Spec) -> Vec<String> {
    let mut errs = Vec::new();
    // 1. balance
    match run(0, &tokens(puml)) {
        Some(0) => {}
        Some(d) => errs.push(format!("balance: {d} block(s) left open")),
        None => errs.push("balance: `end` without matching opener".into()),
    }
    // 2. traceability: each ID exactly once
    let mut count: HashMap<String, usize> = HashMap::new();
    for l in puml.lines() {
        if l.trim_start().starts_with('\'') {
            continue; // PlantUML comment (repo tags, via=gliner markers)
        }
        // group headers: `alt R5 — label` / `else R6 — label`
        let mut w = l.split_whitespace();
        let first = w.next().unwrap_or("");
        if OPENERS.contains(&first) || first == "else" {
            if let (Some(id), Some("—")) = (w.next(), w.next()) {
                *count.entry(id.to_string()).or_default() += 1;
            }
            continue;
        }
        let mut rest = l;
        while let Some(s) = rest.find('[') {
            let Some(e) = rest[s..].find(']') else { break };
            let tag = &rest[s + 1..s + e];
            if !tag.is_empty() && !tag.starts_with('0') && !tag.contains(' ') {
                *count.entry(tag.to_string()).or_default() += 1;
            }
            rest = &rest[s + e + 1..];
        }
    }
    for id in &spec.ids {
        match count.get(id).copied().unwrap_or(0) {
            1 => {}
            0 => errs.push(format!("trace: requirement {id} missing from diagram")),
            n => errs.push(format!("trace: requirement {id} appears {n} times")),
        }
    }
    let known: BTreeSet<&str> = spec.ids.iter().map(String::as_str).collect();
    for k in count.keys() {
        if !known.contains(k.as_str()) && k.chars().any(|c| c.is_ascii_digit()) {
            errs.push(format!("trace: diagram tag [{k}] has no requirement"));
        }
    }
    // 3. closed world on arrows
    let declared: BTreeSet<String> = puml
        .lines()
        .filter(|l| KINDS.contains(&l.split_whitespace().next().unwrap_or("")))
        .filter_map(|l| l.split(" as ").nth(1))
        .map(|r| r.split_whitespace().next().unwrap_or("").to_string())
        .collect();
    for l in puml.lines() {
        let l = l.trim();
        for arrow in [" -->> ", " -->", " ->> ", " -> "] {
            if let Some(i) = l.find(arrow) {
                let from = l[..i].trim();
                let to = l[i + arrow.len()..].split(':').next().unwrap_or("").trim();
                for p in [from, to] {
                    if !declared.contains(p) {
                        errs.push(format!("closed-world: '{p}' is not a declared participant"));
                    }
                }
                break;
            }
        }
    }
    // 4. the diagram renders (plantuml-rs, in-process); checked last so the
    //    cheaper structural errors are reported first
    #[cfg(feature = "render")]
    if errs.is_empty() {
        if let Err(e) = crate::render::svg(puml) {
            errs.push(format!("render: {e}"));
        }
    }
    errs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn run_matches_lean_spec() {
        use Tok::*;
        assert_eq!(run(0, &[Open, Other, Open, Close, Close]), Some(0));
        assert_eq!(run(0, &[Close]), None);
        assert_eq!(run(0, &[Open]), Some(1));
    }

    #[test]
    fn emitted_output_passes_gate() {
        let reg = Registry::builtin();
        let src = "title: t\nR1. Camera streams frame to Detector.\nR2. If hazard:\nR2.1 Cascade sends event to iogp-runtime.\nR3. Otherwise:\nR3.1 Cascade drops frame.\nEnd.\nR4. Note on Vesdb: kept 2 months.";
        let spec = parse(src, &reg).unwrap();
        let p = emit(&spec, &reg);
        assert!(gate(&p, &spec).is_empty(), "{p}\n{:?}", gate(&p, &spec));
    }

    #[test]
    fn gate_catches_tampering() {
        let reg = Registry::builtin();
        let spec = parse("R1. Camera streams frame to Detector.", &reg).unwrap();
        let p = emit(&spec, &reg).replace("[R1]", "").replace("@enduml", "Detector -> PaymentSvc : x\nalt x\n@enduml");
        let e = gate(&p, &spec);
        assert!(e.iter().any(|x| x.starts_with("balance")));
        assert!(e.iter().any(|x| x.contains("R1 missing")));
        assert!(e.iter().any(|x| x.contains("PaymentSvc")));
    }
}
