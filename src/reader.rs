//! Second reader for message lines (feature `reader`): any lemmalog
//! `RelationBackend` (GLiNER via gline-rs, or `FixtureBackend` in tests),
//! lemmalog `NegEx` for negation/hedging, and a `TableLinker` built from the
//! registry, so the closed world holds inside the model path too.
//!
//! The reader never draws on its own authority:
//! * a line the rule parser reads with an explicit kind and the reader reads
//!   differently goes to a person (`Human`);
//! * the reader may only fill in what the rule parser lacked: a line it could
//!   not read at all, or a `call` kind chosen by default.

use crate::parse::{classify, kind_is_explicit, msg_from, split_id, Kind, Stmt};
use crate::registry::Registry;
use lemmalog::extract::{EntityLinker, Link, Mention, NegEx, RelationBackend, TableLinker};

/// Relation label -> (arrow kind, inverse). `inverse` swaps subject/object:
/// "Bridge reads gas level from the panel" is Panel -> Bridge.
pub const RELATIONS: &[(&str, Kind, bool)] = &[
    ("sends to", Kind::Call, false),
    ("writes to", Kind::Call, false),
    ("requests from", Kind::Call, false),
    ("calls", Kind::Call, false),
    ("returns to", Kind::Reply, false),
    ("replies to", Kind::Reply, false),
    ("sends back to", Kind::Reply, false),
    ("gets reply from", Kind::Reply, true),
    ("publishes to", Kind::Async, false),
    ("streams to", Kind::Async, false),
    ("notifies", Kind::Async, false),
    ("reads from", Kind::Call, true),
    ("receives from", Kind::Call, true),
];

/// Relations whose negation proposes a `read_only` constraint on the object.
pub const WRITE_RELATIONS: &[&str] = &["sends to", "writes to", "publishes to", "calls"];

/// GLiNER entity labels the schema uses.
pub const ENTITY_LABELS: &[&str] = &["software component", "device", "person role"];

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Msg { from: String, to: String, kind: Kind, score: f32 },
    Rejected(String),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proposal {
    pub req: String,
    pub constraint: String,
    pub participant: String,
    pub score: f32,
}

pub fn linker(reg: &Registry) -> TableLinker {
    let mut t = TableLinker::new();
    for p in &reg.parts {
        let mut aliases: Vec<&str> = p.aliases.iter().map(String::as_str).collect();
        aliases.push(&p.id);
        t = t.entity(&p.id, None, &aliases);
    }
    t
}

pub struct Reader<B: RelationBackend> {
    pub backend: B,
    pub linker: TableLinker,
    pub negex: NegEx,
    pub threshold: f32,
}

fn strip_det(m: &Mention) -> Mention {
    let mut m = m.clone();
    for d in ["the ", "The "] {
        if m.text.starts_with(d) {
            m.text = m.text[d.len()..].to_string();
            m.start += d.len();
        }
    }
    m
}

impl<B: RelationBackend> Reader<B> {
    pub fn new(backend: B, reg: &Registry, threshold: f32) -> Self {
        Reader { backend, linker: linker(reg), negex: NegEx::default(), threshold }
    }

    /// NegEx over the rule parser's own reading: is the receiver mention
    /// negated ("never writes to") or hedged ("might send", "if ...")?
    /// Uses registry mention spans, so it works with any backend.
    pub fn guard(&self, body: &str, reg: &Registry) -> Option<String> {
        let m = reg.mentions(body);
        if m.len() < 2 || body.to_lowercase().len() != body.len() {
            return None;
        }
        let spans: Vec<(usize, usize)> = m.iter().map(|x| (x.0, x.1)).collect();
        for o in &m[1..] {
            if self.negex.negated_with(body, (o.0, o.1), m[0].0, &spans) {
                return Some("Negated".into());
            }
            if self.negex.hedged_with(body, (o.0, o.1), m[0].0, &spans) {
                return Some("Hedged".into());
            }
        }
        None
    }

    /// Read one requirement body (ID already removed).
    pub fn read(&mut self, body: &str) -> (Reading, Option<(String, f32)>) {
        let sentence = body.trim().to_string();
        let a = match self.backend.analyse(std::slice::from_ref(&sentence)) {
            Ok(mut v) if !v.is_empty() => v.remove(0),
            Ok(_) => return (Reading::None, None),
            Err(e) => return (Reading::Rejected(format!("backend: {e}")), None),
        };
        let others: Vec<(usize, usize)> = a.mentions.iter().map(|m| (m.start, m.end)).collect();
        let mut readings: Vec<(String, String, Kind, f32)> = Vec::new();
        let mut reasons: Vec<String> = Vec::new();
        let mut proposal: Option<(String, f32)> = None;
        for r in &a.relations {
            let (subj, obj) = (strip_det(&r.subject), strip_det(&r.object));
            let Some(&(_, kind, inverse)) = RELATIONS.iter().find(|x| x.0 == r.label) else {
                reasons.push(format!("UnknownRelation({})", r.label));
                continue;
            };
            let links = self.linker.link(&sentence, &[subj.clone(), obj.clone()]);
            let id = |l: &Link| match l { Link::Canonical { id, .. } => Some(id.clone()), Link::Unlinked => None };
            let (si, oi) = (id(&links[0]), id(&links[1]));
            let negated = self.negex.negated_with(&sentence, (obj.start, obj.end), subj.start, &others);
            if negated {
                if WRITE_RELATIONS.contains(&r.label.as_str()) {
                    if let Some(o) = &oi {
                        proposal = Some((o.clone(), r.score));
                    }
                }
                reasons.push("Negated".into());
                continue;
            }
            if self.negex.hedged_with(&sentence, (obj.start, obj.end), subj.start, &others) {
                reasons.push("Hedged".into());
                continue;
            }
            let (Some(si), Some(oi)) = (si, oi) else {
                reasons.push(format!("Unlinked({} / {})", subj.text, obj.text));
                continue;
            };
            if si == oi {
                reasons.push("SelfLoop".into());
                continue;
            }
            if r.score < self.threshold {
                reasons.push(format!("LowScore({:.2})", r.score));
                continue;
            }
            let (f, t) = if inverse { (oi, si) } else { (si, oi) };
            readings.push((f, t, kind, r.score));
        }
        readings.sort_by(|a, b| b.3.total_cmp(&a.3));
        readings.dedup_by(|a, b| (&a.0, &a.1, a.2) == (&b.0, &b.1, b.2));
        let reading = match readings.as_slice() {
            [] if reasons.is_empty() => Reading::None,
            [] => Reading::Rejected(reasons.join(", ")),
            [one] => Reading::Msg { from: one.0.clone(), to: one.1.clone(), kind: one.2, score: one.3 },
            [first, rest @ ..] => {
                if rest.iter().all(|x| (&x.0, &x.1, x.2) == (&first.0, &first.1, first.2)) {
                    Reading::Msg { from: first.0.clone(), to: first.1.clone(), kind: first.2, score: first.3 }
                } else {
                    Reading::Rejected(format!("Ambiguous({} readings)", readings.len()))
                }
            }
        };
        (reading, proposal)
    }
}

/// Outcome of merging the two readings of one message line.
#[derive(Debug, Clone, PartialEq)]
pub enum Merged {
    /// draw it; `reader_kind` is Some when the reader supplied the kind
    Accept { from: String, to: String, kind: Kind, reader_score: Option<f32> },
    /// do not draw; a person decides
    Human(String),
}

fn arrow(k: Kind) -> &'static str {
    match k { Kind::Reply => "-->", Kind::Async => "->>", _ => "->" }
}

/// Agreement check (plan, Phase 3):
/// 1 both agree -> accept   2 only the rule parser reads it -> accept
/// 3 only the reader reads it (>= threshold) -> accept, via=gliner
/// 4 sender/receiver differ, or an explicit kind differs -> Human
/// 5 neither reads it -> Human with the reasons
/// 6 negated or hedged (by either reader) -> Human, never an arrow
pub fn merge(rule: Option<(String, String, Kind, bool)>, reader: &Reading) -> Merged {
    if let Reading::Rejected(why) = reader {
        if why.contains("Negated") || why.contains("Hedged") {
            return Merged::Human(format!("not an asserted message: {why}"));
        }
    }
    match (rule, reader) {
        (Some((f, t, k, _)), Reading::None | Reading::Rejected(_)) => {
            Merged::Accept { from: f, to: t, kind: k, reader_score: None }
        }
        (Some((f, t, k, explicit)), Reading::Msg { from, to, kind, score }) => {
            if (&f, &t) != (from, to) {
                Merged::Human(format!("rule parser reads {f} -> {t}, reader reads {from} -> {to}"))
            } else if k == *kind {
                Merged::Accept { from: f, to: t, kind: k, reader_score: None }
            } else if !explicit && k == Kind::Call {
                Merged::Accept { from: f, to: t, kind: *kind, reader_score: Some(*score) }
            } else {
                Merged::Human(format!("rule parser reads {}, reader reads {}", k.name(), kind.name()))
            }
        }
        (None, Reading::Msg { from, to, kind, score }) => {
            Merged::Accept { from: from.clone(), to: to.clone(), kind: *kind, reader_score: Some(*score) }
        }
        (None, Reading::Rejected(why)) => Merged::Human(format!("rule parser could not read it; reader: {why}")),
        (None, Reading::None) => Merged::Human("neither reader found a message".into()),
    }
}

#[derive(Debug, Default)]
pub struct ReadReport {
    /// requirement source with reader-filled lines rewritten to the grammar
    pub source: String,
    /// id -> (from, to, arrow, conf_milli) overrides applied after parsing
    pub overrides: Vec<(String, String, String, &'static str, u32)>,
    pub human: Vec<(String, String)>,
    pub proposals: Vec<Proposal>,
}

/// Run both readers over a requirements file. Block lines, notes and
/// constraints are left to the rule parser untouched.
pub fn read_source<B: RelationBackend>(src: &str, reg: &Registry, rd: &mut Reader<B>) -> ReadReport {
    let mut rep = ReadReport::default();
    let mut lines = Vec::new();
    for raw in src.lines() {
        let line = raw.trim();
        let (id, body) = split_id(line);
        let Some(id) = id else { lines.push(raw.to_string()); continue };
        let class = classify(body, reg);
        let is_msg = matches!(class, Ok(Kind::Call | Kind::Reply | Kind::Async)) || class.is_err() && !body.trim_end().ends_with(':');
        let (mut reading, prop) = rd.read(body);
        if let Some(g) = rd.guard(body, reg) {
            reading = Reading::Rejected(g);
        }
        if let Some((p, score)) = prop {
            rep.proposals.push(Proposal { req: id.clone(), constraint: "read_only".into(), participant: p, score });
        }
        if !is_msg {
            lines.push(raw.to_string());
            continue;
        }
        let rule = match class {
            Ok(k @ (Kind::Call | Kind::Reply | Kind::Async)) => match msg_from(id.clone(), body, k, reg) {
                Stmt::Msg { from, to, .. } => Some((from, to, k, kind_is_explicit(body, reg))),
                _ => None,
            },
            _ => None,
        };
        match merge(rule.clone(), &reading) {
            Merged::Accept { from, to, kind, reader_score } => {
                if let Some(score) = reader_score {
                    rep.overrides.push((id.clone(), from.clone(), to.clone(), arrow(kind), (score * 1000.0).round() as u32));
                    if rule.is_none() {
                        // rewrite to the grammar so the rule parser can place it
                        let verb = match kind { Kind::Reply => "returns", Kind::Async => "publishes", _ => "sends" };
                        let payload = payload_between(body, reg).unwrap_or_else(|| "message".into());
                        lines.push(format!("{id}. {from} {verb} {payload} to {to}."));
                        continue;
                    }
                }
                lines.push(raw.to_string());
            }
            Merged::Human(why) => rep.human.push((id.clone(), why)),
        }
    }
    rep.source = lines.join("\n");
    rep
}

/// Words between the first two registry mentions, minus a leading verb-ish
/// word, as a label for rewritten lines.
fn payload_between(body: &str, reg: &Registry) -> Option<String> {
    let m = reg.mentions(body);
    if m.len() < 2 {
        return None;
    }
    let mid = body[m[0].1..m[1].0].trim();
    let words: Vec<&str> = mid
        .split_whitespace()
        .filter(|w| !["to", "the", "from", "a", "back", "reply"].contains(&w.to_lowercase().as_str()))
        .collect();
    (words.len() > 1).then(|| words[1..].join(" "))
}

/// Apply reader overrides to a parsed spec (kind + confidence + via marker).
pub fn apply_overrides(spec: &mut crate::parse::Spec, ov: &[(String, String, String, &'static str, u32)]) {
    fn walk(b: &mut [Stmt], ov: &[(String, String, String, &'static str, u32)]) {
        for s in b {
            match s {
                Stmt::Msg { id, from, to, arrow, conf_milli, via, .. } => {
                    if let Some(o) = ov.iter().find(|o| o.0 == *id) {
                        *from = o.1.clone();
                        *to = o.2.clone();
                        *arrow = o.3;
                        *conf_milli = o.4;
                        *via = crate::parse::Via::Reader;
                    }
                }
                Stmt::Group { branches, .. } => branches.iter_mut().for_each(|br| walk(&mut br.body, ov)),
                Stmt::Note { .. } => {}
            }
        }
    }
    walk(&mut spec.body, ov);
}

/// Full pipeline with the second reader: read -> parse -> overrides -> emit -> gate.
pub fn convert_with_reader<B: RelationBackend>(
    src: &str,
    reg: &Registry,
    rd: &mut Reader<B>,
) -> (Result<String, Vec<String>>, ReadReport) {
    let rep = read_source(src, reg, rd);
    if !rep.human.is_empty() {
        let errs = rep.human.iter().map(|(id, w)| format!("{id}: NEEDS HUMAN — {w}")).collect();
        return (Err(errs), rep);
    }
    let mut spec = match crate::parse::parse(&rep.source, reg) {
        Ok(s) => s,
        Err(e) => return (Err(e.iter().map(|x| x.to_string()).collect()), rep),
    };
    apply_overrides(&mut spec, &rep.overrides);
    let puml = crate::emit::emit(&spec, reg);
    let g = crate::emit::gate(&puml, &spec);
    (if g.is_empty() { Ok(puml) } else { Err(g) }, rep)
}

/// Line classifier for MCC: the rule parser's kind, corrected by the reader
/// exactly as `merge` would (block lines and notes untouched).
pub fn classify_with<B: RelationBackend>(body: &str, reg: &Registry, rd: &mut Reader<B>) -> Result<Kind, String> {
    let class = classify(body, reg);
    let is_msg = matches!(class, Ok(Kind::Call | Kind::Reply | Kind::Async)) || class.is_err() && !body.trim_end().ends_with(':');
    if !is_msg {
        return class;
    }
    let rule = match class {
        Ok(k) => match msg_from("X".into(), body, k, reg) {
            Stmt::Msg { from, to, .. } => Some((from, to, k, kind_is_explicit(body, reg))),
            _ => None,
        },
        Err(_) => None,
    };
    let (mut reading, _) = rd.read(body);
    if let Some(g) = rd.guard(body, reg) {
        reading = Reading::Rejected(g);
    }
    match merge(rule, &reading) {
        Merged::Accept { kind, .. } => Ok(kind),
        Merged::Human(w) => Err(w),
    }
}

/// Span-level extractor for lemmalog's `extract::eval::score`: one episode =
/// one requirement line; output triple = (sender, arrow kind, receiver) as
/// it would be drawn: rule parser alone, or merged with the reader.
pub struct LineExtractor<'r, B: RelationBackend> {
    pub reg: &'r Registry,
    pub reader: Option<Reader<B>>,
}

impl<B: RelationBackend> lemmalog::Extractor for LineExtractor<'_, B> {
    fn extract(&mut self, ep: &lemmalog::Episode) -> Vec<lemmalog::agent::CandidateFact> {
        let (_, body) = split_id(ep.text.trim());
        let class = classify(body, self.reg);
        let rule = match class {
            Ok(k @ (Kind::Call | Kind::Reply | Kind::Async | Kind::SelfCall)) => match msg_from("X".into(), body, k, self.reg) {
                Stmt::Msg { from, to, .. } => Some((from, to, k, kind_is_explicit(body, self.reg))),
                _ => None,
            },
            _ => None,
        };
        let out = match &mut self.reader {
            None => rule.map(|(f, t, k, _)| (f, t, k, 1.0)),
            Some(rd) => {
                if matches!(rule, Some((_, _, Kind::SelfCall, _))) {
                    rule.map(|(f, t, k, _)| (f, t, k, 1.0))
                } else {
                    let (mut reading, _) = rd.read(body);
                    if let Some(g) = rd.guard(body, self.reg) {
                        reading = Reading::Rejected(g);
                    }
                    match merge(rule, &reading) {
                        Merged::Accept { from, to, kind, reader_score } => Some((from, to, kind, reader_score.unwrap_or(1.0) as f64)),
                        Merged::Human(_) => None,
                    }
                }
            }
        };
        out.map(|(f, t, k, c)| lemmalog::agent::CandidateFact { subj: f, pred: k.name().into(), obj: t, confidence: c })
            .into_iter()
            .collect()
    }
}

/// Offline backend for tests, CI and replays: lemmalog `FixtureBackend`
/// rows, each scoped to sentences containing a `when` substring (`*` = any),
/// so one fixture file can script many gold lines without cross-talk.
///
/// TSV rows:
///   rel <TAB> when <TAB> subject <TAB> subject label <TAB> relation <TAB> object <TAB> object label <TAB> score
///   ent <TAB> when <TAB> text <TAB> label
#[derive(Debug, Clone, Default)]
pub struct ScopedFixture {
    rows: Vec<(String, Row)>,
}

#[derive(Debug, Clone)]
enum Row {
    Rel(String, String, String, String, String, f32),
    Ent(String, String),
}

impl RelationBackend for ScopedFixture {
    fn analyse(&mut self, sentences: &[String]) -> Result<Vec<lemmalog::extract::SentenceAnalysis>, String> {
        let mut out = Vec::new();
        for s in sentences {
            let mut fb = lemmalog::extract::FixtureBackend::new();
            for (when, row) in &self.rows {
                if when != "*" && !s.contains(when.as_str()) {
                    continue;
                }
                fb = match row {
                    Row::Rel(a, al, r, b, bl, sc) => fb.relation(a, al, r, b, bl, *sc),
                    Row::Ent(t, l) => fb.mention(t, l),
                };
            }
            out.extend(fb.analyse(std::slice::from_ref(s))?);
        }
        Ok(out)
    }
}

pub fn fixture_from_tsv(text: &str) -> Result<ScopedFixture, String> {
    let mut f = ScopedFixture::default();
    for (n, line) in text.lines().enumerate() {
        let l = line.trim_end();
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = l.split('\t').collect();
        let row = match c.as_slice() {
            ["rel", w, a, al, r, b, bl, sc] => (
                w.to_string(),
                Row::Rel(a.to_string(), al.to_string(), r.to_string(), b.to_string(), bl.to_string(),
                    sc.parse().map_err(|_| format!("fixture line {}: score", n + 1))?),
            ),
            ["ent", w, t, lab] => (w.to_string(), Row::Ent(t.to_string(), lab.to_string())),
            _ => return Err(format!("fixture line {}: expected a rel (8 columns) or ent (4 columns) row", n + 1)),
        };
        f.rows.push(row);
    }
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lemmalog::extract::FixtureBackend;

    fn reg() -> Registry {
        Registry::builtin()
    }

    // obligation: REQ-READ-fills-default-kind
    #[test]
    fn reader_fixes_three_gold_misses() {
        let fb = FixtureBackend::new()
            .relation("Detector", "software component", "sends back to", "cascade", "software component", 0.91)
            .relation("Cascade", "software component", "publishes to", "broker", "software component", 0.88)
            .relation("HSE Operator", "person role", "gets reply from", "Vesdb", "software component", 0.86);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let src = "R24. Detector sends back boxes to the cascade.\nR25. Cascade asynchronously sends event to the broker.\nR26. HSE Operator gets a reply from Vesdb.";
        let (out, rep) = convert_with_reader(src, &reg(), &mut rd);
        let p = out.unwrap();
        assert!(p.contains("Detector --> Cascade"), "{p}");
        assert!(p.contains("Cascade ->> Broker"), "{p}");
        assert!(p.contains("Ledger --> Operator"), "{p}");
        assert_eq!(p.matches("via=gliner").count(), 3);
        assert!(rep.human.is_empty());
    }

    // obligation: REQ-READ-disputed-not-drawn
    #[test]
    fn disagreement_goes_to_human() {
        // explicit reply verb ("returns") vs the reader's call: a person decides
        let fb = FixtureBackend::new().relation("Detector", "software component", "sends to", "Cascade", "software component", 0.9);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let (out, rep) = convert_with_reader("R1. Detector returns boxes to Cascade.", &reg(), &mut rd);
        assert!(out.is_err());
        assert_eq!(rep.human.len(), 1);
    }

    // obligation: REQ-READ-closed-world
    #[test]
    fn unlinked_never_drawn() {
        let fb = FixtureBackend::new().relation("Kafka", "software component", "sends to", "Redis", "software component", 0.99);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let (out, rep) = convert_with_reader("R1. Kafka sends order to Redis.", &reg(), &mut rd);
        assert!(out.is_err());
        assert!(rep.human[0].1.contains("Unlinked"), "{:?}", rep.human);
    }

    #[test]
    fn negated_write_proposes_read_only_and_draws_nothing() {
        let fb = FixtureBackend::new().relation("Bridge", "software component", "writes to", "F&G panel", "device", 0.9);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let (reading, prop) = rd.read("Bridge never writes to the F&G panel.");
        assert!(matches!(reading, Reading::Rejected(ref w) if w.contains("Negated")), "{reading:?}");
        assert_eq!(prop.map(|p| p.0), Some("Panel".to_string()));
    }

    // obligation: REQ-READ-negated-hedged-not-drawn
    #[test]
    fn negated_or_hedged_lines_are_never_drawn() {
        for line in ["R6. Bridge never writes to the F&G panel.", "R8. Cascade might send the clip to Vesdb."] {
            let mut rd = Reader::new(FixtureBackend::new(), &reg(), 0.5);
            let (out, rep) = convert_with_reader(line, &reg(), &mut rd);
            assert!(out.is_err(), "{line} drawn");
            assert!(rep.human[0].1.contains("Negated") || rep.human[0].1.contains("Hedged"), "{:?}", rep.human);
        }
    }

    #[test]
    fn low_score_rejected() {
        let fb = FixtureBackend::new().relation("Detector", "software component", "sends back to", "cascade", "software component", 0.2);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let (r, _) = rd.read("Detector sends back boxes to the cascade.");
        assert!(matches!(r, Reading::Rejected(ref w) if w.contains("LowScore")));
    }

    #[test]
    fn agreement_keeps_rule_reading() {
        let fb = FixtureBackend::new().relation("Detector", "software component", "returns to", "Cascade", "software component", 0.9);
        let mut rd = Reader::new(fb, &reg(), 0.5);
        let (out, _) = convert_with_reader("R1. Cascade sends frame to Detector.\nR2. Detector returns boxes to Cascade.", &reg(), &mut rd);
        let p = out.unwrap();
        assert!(!p.contains("via=gliner") && p.contains("Detector --> Cascade"));
    }

    #[test]
    fn merge_truth_table() {
        let call = |f: &str, t: &str, e| Some((f.to_string(), t.to_string(), Kind::Call, e));
        let rd = |k| Reading::Msg { from: "A".into(), to: "B".into(), kind: k, score: 0.9 };
        assert!(matches!(merge(call("A", "B", false), &rd(Kind::Reply)), Merged::Accept { kind: Kind::Reply, .. }));
        assert!(matches!(merge(call("A", "B", true), &rd(Kind::Reply)), Merged::Human(_)));
        assert!(matches!(merge(call("B", "A", false), &rd(Kind::Call)), Merged::Human(_)));
        assert!(matches!(merge(None, &Reading::None), Merged::Human(_)));
        assert!(matches!(merge(call("A", "B", false), &Reading::None), Merged::Accept { reader_score: None, .. }));
    }
}
