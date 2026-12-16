//! Spec tree -> lemmalog base facts (feature-free: plain data, so the
//! round-trip property is testable without the engine).
//!
//! Every fact carries confidence (milli-units, so facts are Eq/Ord for
//! diffing) and one provenance string `<file>@<content hash>#<req id>`.
//! Requirement IDs are qualified by document: `vg360_ppe_alert#R5.3`.

use crate::parse::{Spec, Stmt};
use crate::registry::Registry;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Arg {
    S(String),
    I(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fact {
    pub pred: String,
    pub args: Vec<Arg>,
    pub conf_milli: u32,
    pub prov: String,
}

impl Fact {
    fn new(pred: &str, args: Vec<Arg>, prov: &str) -> Self {
        Fact { pred: pred.into(), args, conf_milli: 1000, prov: prov.into() }
    }
    pub fn render(&self) -> String {
        let a: Vec<String> = self.args.iter().map(|x| match x { Arg::S(s) => s.clone(), Arg::I(i) => i.to_string() }).collect();
        format!("{}({})", self.pred, a.join(", "))
    }
}

fn s(x: &str) -> Arg {
    Arg::S(x.to_string())
}

/// Stable content hash (FNV-1a 32-bit) used as the document revision.
pub fn content_rev(text: &str) -> String {
    let mut h: u32 = 0x811c9dc5;
    for b in text.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x01000193);
    }
    format!("{h:08x}")
}

/// Document name from a path: file stem.
pub fn doc_name(path: &str) -> String {
    std::path::Path::new(path).file_stem().and_then(|x| x.to_str()).unwrap_or(path).to_string()
}

pub fn registry_facts(reg: &Registry) -> Vec<Fact> {
    reg.parts
        .iter()
        .map(|p| Fact::new("participant", vec![s(&p.id), s(&p.kind), s(&p.repo)], "registry"))
        .collect()
}

/// Constraint keywords recognised in `Constraint on P: ...` lines.
/// Returns (constraint name, optional numeric value).
pub fn constraint_keywords(text: &str) -> Vec<(String, Option<i64>)> {
    let l = text.to_lowercase();
    let mut out = Vec::new();
    if l.contains("read-only") || l.contains("read only") || l.contains("never write") || l.contains("never writes") {
        out.push(("read_only".to_string(), None));
    }
    let words: Vec<&str> = l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    for w in words.windows(2) {
        if let Ok(n) = w[0].parse::<i64>() {
            match w[1] {
                "days" | "day" => out.push(("retention_days".into(), Some(n))),
                "months" | "month" => out.push(("retention_days".into(), Some(n * 30))),
                "ms" => out.push(("latency_ms".into(), Some(n))),
                _ => {}
            }
        }
    }
    out
}

struct Ctx<'a> {
    doc: &'a str,
    rev: &'a str,
    seq: i64,
    out: Vec<Fact>,
}

impl Ctx<'_> {
    fn q(&self, id: &str) -> String {
        format!("{}#{}", self.doc, id)
    }
    fn prov(&self, id: &str) -> String {
        format!("{}@{}#{}", self.doc, self.rev, id)
    }
    fn tagged(&mut self, id: &str, container: &str) {
        self.seq += 1;
        let (q, p) = (self.q(id), self.prov(id));
        self.out.push(Fact::new("seq", vec![s(&q), Arg::I(self.seq)], &p));
        self.out.push(Fact::new("inside", vec![s(&q), s(container)], &p));
    }
    fn walk(&mut self, body: &[Stmt], container: &str) {
        for st in body {
            match st {
                Stmt::Msg { id, from, to, arrow, label, conf_milli, .. } => {
                    self.tagged(id, container);
                    let kind = if from == to { "self" } else {
                        match *arrow { "-->" => "reply", "->>" => "async", _ => "call" }
                    };
                    let (q, p) = (self.q(id), self.prov(id));
                    let mut f = Fact::new("msg", vec![s(&q), s(from), s(to), s(kind), s(label)], &p);
                    f.conf_milli = *conf_milli;
                    self.out.push(f);
                    // payload = label without its verb ("publishes gas alert" -> "gas alert")
                    let payload = label.split_once(' ').map(|x| x.1).unwrap_or("").to_lowercase();
                    if !payload.is_empty() {
                        self.out.push(Fact::new("payload", vec![s(&q), s(&payload)], &p));
                    }
                    let words: BTreeSet<String> = label
                        .to_lowercase()
                        .split(|c: char| !c.is_alphanumeric() && c != '-')
                        .filter(|w| w.len() > 1)
                        .map(String::from)
                        .collect();
                    for w in words {
                        self.out.push(Fact::new("word", vec![s(&q), s(&w)], &p));
                    }
                }
                Stmt::Note { id, over, text, constraint } => {
                    self.tagged(id, container);
                    let (q, p) = (self.q(id), self.prov(id));
                    for o in over {
                        self.out.push(Fact::new("note", vec![s(&q), s(o), s(text)], &p));
                        if *constraint {
                            for (c, v) in constraint_keywords(text) {
                                self.out.push(Fact::new("constraint", vec![s(&c), s(o), s(&q)], &p));
                                if let Some(n) = v {
                                    self.out.push(Fact::new("constraint_value", vec![s(&c), s(o), Arg::I(n)], &p));
                                }
                            }
                        }
                    }
                }
                Stmt::Group { kind, branches } => {
                    let b = self.q(&branches[0].id);
                    self.tagged(&branches[0].id, container);
                    let p = self.prov(&branches[0].id);
                    self.out.push(Fact::new("block", vec![s(&b), s(kind.name()), s(container)], &p));
                    self.walk(&branches[0].body, &b);
                    for br in &branches[1..] {
                        self.tagged(&br.id, container);
                        let (e, pe) = (self.q(&br.id), self.prov(&br.id));
                        self.out.push(Fact::new("branch", vec![s(&e), s(&b)], &pe));
                        self.walk(&br.body, &e);
                    }
                }
            }
        }
    }
}

/// All base facts for one parsed document.
pub fn spec_facts(path: &str, text: &str, spec: &Spec) -> Vec<Fact> {
    let doc = doc_name(path);
    let rev = content_rev(text);
    let mut c = Ctx { doc: &doc, rev: &rev, seq: 0, out: Vec::new() };
    let root = "root".to_string();
    c.walk(&spec.body, &root);
    let mut out = c.out;
    out.push(Fact::new("doc", vec![s(&doc), s(&rev)], &format!("{doc}@{rev}")));
    out.sort();
    out.dedup();
    out
}

/// Number of requirement IDs carried by `seq` facts (round-trip check:
/// must equal spec.ids.len(); Lean `facts_roundtrip`).
pub fn traced_ids(facts: &[Fact]) -> usize {
    facts.iter().filter(|f| f.pred == "seq").count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn facts_roundtrip_examples() {
        let reg = Registry::builtin();
        for f in std::fs::read_dir("examples").unwrap() {
            let p = f.unwrap().path();
            if p.extension().and_then(|x| x.to_str()) != Some("req") { continue; }
            let text = std::fs::read_to_string(&p).unwrap();
            let spec = parse(&text, &reg).unwrap();
            let facts = spec_facts(p.to_str().unwrap(), &text, &spec);
            assert_eq!(traced_ids(&facts), spec.ids.len(), "{}", p.display());
            // every requirement has exactly one seq fact
            let seqs: BTreeSet<_> = facts.iter().filter(|f| f.pred == "seq").map(|f| f.args[0].clone()).collect();
            assert_eq!(seqs.len(), spec.ids.len());
        }
    }

    #[test]
    fn constraint_keywords_parse() {
        let k = constraint_keywords("read-only; evidence kept 2 months; under 1000 ms");
        assert!(k.contains(&("read_only".into(), None)));
        assert!(k.contains(&("retention_days".into(), Some(60))));
        assert!(k.contains(&("latency_ms".into(), Some(1000))));
    }

    #[test]
    fn rev_changes_with_content() {
        assert_ne!(content_rev("a"), content_rev("b"));
        assert_eq!(content_rev("a"), content_rev("a"));
    }
}
