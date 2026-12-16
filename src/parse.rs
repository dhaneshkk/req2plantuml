//! Deterministic controlled-English requirement parser.
//!
//! One requirement per line, each with an ID (R1, R4.2, AC-7, REQ-12):
//!
//! ```text
//! title: PPE alert path
//! R1. Camera streams gray frame to Detector.
//! R2. Detector returns boxes to Cascade.
//! R3. Cascade fuses boxes with the colour frame.          (self-call)
//! R4. If PPE violation is confirmed:                      (alt)
//! R4.1  Cascade sends hazard event to iogp-runtime.
//! R5. Otherwise:                                          (else)
//! R5.1  Cascade drops the frame.
//! End.
//! R6. For each camera:            (loop)    R7. Optionally: (opt)
//! R8. In parallel:  ... Meanwhile: ... End.               (par / else)
//! R9. Note on Vesdb: evidence kept 2 months.              (note)
//! ```
//!
//! Verb decides the arrow: returns/replies/acknowledges -> `-->`,
//! publishes/emits/streams/notifies -> `->>`, everything else `->`.
//! "X receives Y from Z" is reversed to Z -> X.

use crate::registry::Registry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Call,
    Reply,
    Async,
    SelfCall,
    Alt,
    Else,
    Loop,
    Opt,
    Par,
    Note,
    End,
}

impl Kind {
    pub const ALL: [Kind; 11] = [
        Kind::Call, Kind::Reply, Kind::Async, Kind::SelfCall, Kind::Alt, Kind::Else,
        Kind::Loop, Kind::Opt, Kind::Par, Kind::Note, Kind::End,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Kind::Call => "call",
            Kind::Reply => "reply",
            Kind::Async => "async",
            Kind::SelfCall => "self",
            Kind::Alt => "alt",
            Kind::Else => "else",
            Kind::Loop => "loop",
            Kind::Opt => "opt",
            Kind::Par => "par",
            Kind::Note => "note",
            Kind::End => "end",
        }
    }
    pub fn from_name(s: &str) -> Option<Kind> {
        Kind::ALL.iter().copied().find(|k| k.name() == s)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Stmt {
    Msg { id: String, from: String, to: String, arrow: &'static str, label: String, conf_milli: u32, via: Via },
    Note { id: String, over: Vec<String>, text: String, constraint: bool },
    /// alt / loop / opt / par. `branches[0]` is the main body; for alt and par
    /// every further branch is an `else` with its own requirement ID.
    Group { kind: Kind, branches: Vec<Branch> },
}

/// Which reader produced a message line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// the deterministic rule parser (alone, or the second reader agreed)
    Rules,
    /// only the GLiNER reader read it, above threshold
    Reader,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    pub id: String,
    pub label: String,
    pub body: Vec<Stmt>,
}

#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub title: Option<String>,
    pub body: Vec<Stmt>,
    /// every requirement ID in source order (for traceability checks)
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParseError {
    pub line: usize,
    pub msg: String,
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.msg)
    }
}

/// Split a leading requirement ID off a line. ID = letters, optional '-',
/// digits, optional .digits groups; followed by optional '.', ':' or ')'.
pub fn split_id(line: &str) -> (Option<String>, &str) {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i].is_ascii_alphabetic() {
        i += 1;
    }
    if i == 0 || i > 8 {
        return (None, line);
    }
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    let d0 = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == d0 {
        return (None, line);
    }
    while i + 1 < b.len() && b[i] == b'.' && b[i + 1].is_ascii_digit() {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    let id = line[..i].to_string();
    if i < b.len() && matches!(b[i], b'.' | b':' | b')') {
        i += 1;
    }
    if i < b.len() && !b[i].is_ascii_whitespace() {
        return (None, line); // e.g. "R2D2rocks"
    }
    (Some(id), line[i..].trim())
}

const REPLY_VERBS: &[&str] = &["returns", "replies", "responds", "acknowledges", "acks", "answers"];
const ASYNC_VERBS: &[&str] = &["publishes", "emits", "streams", "notifies", "broadcasts", "pushes"];
const REVERSE_VERBS: &[&str] = &["receives", "gets", "pulls", "fetches", "reads", "polls", "subscribes"];

/// Classify a requirement body (ID already removed) without building a tree.
/// This is the unit evaluated by MCC in `mcc.rs`.
pub fn classify(body: &str, reg: &Registry) -> Result<Kind, String> {
    let t = body.trim().trim_end_matches('.');
    let l = t.to_lowercase();
    if l == "end" || l.starts_with("end ") {
        return Ok(Kind::End);
    }
    if l.starts_with("note on ") || l.starts_with("note over ") || l.starts_with("constraint on ") {
        return Ok(Kind::Note);
    }
    let block = t.ends_with(':');
    if block {
        if l.starts_with("otherwise") || l.starts_with("else") || l.starts_with("meanwhile")
            || l.starts_with("concurrently") || l.starts_with("and in parallel")
        {
            return Ok(Kind::Else);
        }
        if l.starts_with("optionally") || l.starts_with("if available") || l.starts_with("if enabled") {
            return Ok(Kind::Opt);
        }
        if l.starts_with("if ") || l.starts_with("when ") || l.starts_with("in case ") {
            return Ok(Kind::Alt);
        }
        if l.starts_with("for each ") || l.starts_with("for every ") || l.starts_with("every ")
            || l.starts_with("repeat") || l.starts_with("while ") || l.starts_with("until ")
            || l.starts_with("up to ") || l.starts_with("retry")
        {
            return Ok(Kind::Loop);
        }
        if l.starts_with("in parallel") || l.starts_with("at the same time") || l.starts_with("simultaneously") {
            return Ok(Kind::Par);
        }
        return Err(format!("block line not understood (expected If/Otherwise/For each/Optionally/In parallel): {t}"));
    }
    let m = reg.mentions(t);
    match m.len() {
        0 => Err(format!("names no registered participant: {t}")),
        1 => Ok(Kind::SelfCall),
        _ => {
            let first = &m[0];
            let second = &m[1];
            if first.2 == second.2 {
                return Ok(Kind::SelfCall);
            }
            let verb = l[first.1..].split_whitespace().next().unwrap_or("");
            if REPLY_VERBS.contains(&verb) {
                Ok(Kind::Reply)
            } else if ASYNC_VERBS.contains(&verb) {
                Ok(Kind::Async)
            } else {
                Ok(Kind::Call)
            }
        }
    }
}

/// Did the rule parser choose this message's arrow kind from an explicit
/// verb (reply/async list), or fall back to `call` for lack of evidence?
/// The reader may only overrule a fallback kind (see reader::merge).
pub fn kind_is_explicit(body: &str, reg: &Registry) -> bool {
    let t = body.trim().trim_end_matches('.');
    let l = t.to_lowercase();
    let m = reg.mentions(t);
    let Some(first) = m.first() else { return false };
    let verb = l[first.1..].split_whitespace().next().unwrap_or("");
    REPLY_VERBS.contains(&verb) || ASYNC_VERBS.contains(&verb)
}

pub(crate) fn msg_from(id: String, body: &str, kind: Kind, reg: &Registry) -> Stmt {
    let t = body.trim().trim_end_matches('.');
    let l = t.to_lowercase();
    let m = reg.mentions(t);
    let a = &m[0];
    if kind == Kind::SelfCall {
        let mut label = format!("{} {}", t[..a.0].trim(), t[a.1..].trim()).trim().to_string();
        if m.len() > 1 { // "X validates token with X" – drop repeats
            label = t[a.1..].trim().to_string();
        }
        return Stmt::Msg { id, from: a.2.clone(), to: a.2.clone(), arrow: "->", label: tidy(&label), conf_milli: 1000, via: Via::Rules };
    }
    // receiver: first mention preceded by a routing preposition, else 2nd mention
    let preps = ["to", "from", "into", "onto", "on", "at", "with", "via"];
    let mut recv = &m[1];
    for x in &m[1..] {
        if x.2 == a.2 { continue; }
        let before = l[..x.0].trim_end();
        let last = before.rsplit(char::is_whitespace).next().unwrap_or("");
        let last = if last == "the" {
            before[..before.len() - 3].trim_end().rsplit(char::is_whitespace).next().unwrap_or("")
        } else { last };
        if ["to", "from", "into", "onto"].contains(&last) {
            recv = x;
            break;
        }
    }
    // label = text between sender and receiver phrase + any tail after receiver
    let mut mid = format!(" {}", t[a.1..recv.0].trim());
    let mut reversed = false;
    'strip: for p in preps {
        for suffix in [format!(" {p} the"), format!(" {p}")] {
            if mid.to_lowercase().ends_with(&suffix) {
                reversed = p == "from";
                mid.truncate(mid.len() - suffix.len());
                break 'strip;
            }
        }
    }
    let mut mid = mid.trim().to_string();
    let verb = mid.split_whitespace().next().unwrap_or("").to_lowercase();
    if REVERSE_VERBS.contains(&verb.as_str()) && reversed {
        mid = mid[verb.len()..].trim().to_string();
    } else if !REVERSE_VERBS.contains(&verb.as_str()) {
        reversed = false; // "Detector returns boxes from cache to Cascade" etc.
    }
    let tail = t[recv.1..].trim();
    let label = if tail.is_empty() { mid } else { format!("{mid} {tail}") };
    let arrow = match kind { Kind::Reply => "-->", Kind::Async => "->>", _ => "->" };
    let (from, to) = if reversed { (recv.2.clone(), a.2.clone()) } else { (a.2.clone(), recv.2.clone()) };
    Stmt::Msg { id, from, to, arrow, label: tidy(&label), conf_milli: 1000, via: Via::Rules }
}

fn tidy(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_start_matches("the ").to_string();
    s.replace(':', "\\:") // ':' inside a label would end the PlantUML message
}

fn strip_block_prefix(body: &str, kind: Kind) -> String {
    let t = body.trim().trim_end_matches(':').trim();
    let l = t.to_lowercase();
    let cut = |p: &str| -> Option<String> { l.starts_with(p).then(|| t[p.len()..].trim().to_string()) };
    let r = match kind {
        Kind::Alt => cut("if ").or_else(|| cut("when ")).or_else(|| cut("in case ")),
        Kind::Else => cut("otherwise if ").or_else(|| cut("else if ")).or_else(|| cut("otherwise"))
            .or_else(|| cut("else")).or_else(|| cut("meanwhile")).or_else(|| cut("concurrently"))
            .or_else(|| cut("and in parallel")),
        Kind::Opt => cut("optionally").or_else(|| cut("if ")),
        Kind::Par => cut("in parallel"),
        _ => None,
    };
    let r = r.unwrap_or_else(|| t.to_string());
    let r = r.trim_start_matches(',').trim().to_string();
    if r.is_empty() {
        match kind {
            Kind::Else if l.starts_with("meanwhile") || l.starts_with("concurrently") || l.starts_with("and in parallel") => "meanwhile".into(),
            Kind::Else => "otherwise".into(),
            Kind::Par => "in parallel".into(),
            _ => t.to_string(),
        }
    } else {
        tidy(&r)
    }
}

pub fn parse(src: &str, reg: &Registry) -> Result<Spec, Vec<ParseError>> {
    let mut spec = Spec::default();
    let mut errs = Vec::new();
    // stack of open groups: (kind, branches, line opened)
    let mut stack: Vec<(Kind, Vec<Branch>, usize)> = Vec::new();
    let mut root: Vec<Stmt> = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();

    fn sink<'a>(root: &'a mut Vec<Stmt>, stack: &'a mut [(Kind, Vec<Branch>, usize)]) -> &'a mut Vec<Stmt> {
        match stack.last_mut() {
            Some((_, br, _)) => &mut br.last_mut().unwrap().body,
            None => root,
        }
    }

    for (n, raw) in src.lines().enumerate() {
        let line_no = n + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let ll = line.to_lowercase();
        if ll.starts_with("title:") || ll.starts_with("title ") {
            spec.title = Some(line[5..].trim_start_matches(':').trim().to_string());
            continue;
        }
        let (id, body) = split_id(line);
        let kind = match classify(body, reg) {
            Ok(k) => k,
            Err(m) => { errs.push(ParseError { line: line_no, msg: m }); continue; }
        };
        let id = match (id, kind) {
            (_, Kind::End) => None,
            (Some(i), _) => Some(i),
            (None, _) => {
                errs.push(ParseError { line: line_no, msg: format!("missing requirement ID: {line}") });
                continue;
            }
        };
        if let Some(i) = &id {
            if !seen_ids.insert(i.clone()) {
                errs.push(ParseError { line: line_no, msg: format!("duplicate requirement ID {i}") });
                continue;
            }
            spec.ids.push(i.clone());
        }
        match kind {
            Kind::Call | Kind::Reply | Kind::Async | Kind::SelfCall => {
                let s = msg_from(id.unwrap(), body, kind, reg);
                sink(&mut root, &mut stack).push(s);
            }
            Kind::Note => {
                let t = body.trim();
                let colon = t.find(':');
                let (head, text) = match colon {
                    Some(c) => (&t[..c], t[c + 1..].trim()),
                    None => { errs.push(ParseError { line: line_no, msg: "note needs ':'".into() }); continue; }
                };
                let mut over: Vec<String> = reg.mentions(head).into_iter().map(|m| m.2).collect();
                over.dedup();
                if over.is_empty() {
                    errs.push(ParseError { line: line_no, msg: format!("note names no participant: {head}") });
                    continue;
                }
                over.truncate(2);
                let constraint = t.to_lowercase().starts_with("constraint on ");
                sink(&mut root, &mut stack).push(Stmt::Note { id: id.unwrap(), over, text: tidy(text.trim_end_matches('.')), constraint });
            }
            Kind::Alt | Kind::Loop | Kind::Opt | Kind::Par => {
                let label = strip_block_prefix(body, kind);
                stack.push((kind, vec![Branch { id: id.unwrap(), label, body: vec![] }], line_no));
            }
            Kind::Else => match stack.last_mut() {
                Some((k, br, _)) if matches!(k, Kind::Alt | Kind::Par) => {
                    br.push(Branch { id: id.unwrap(), label: strip_block_prefix(body, kind), body: vec![] });
                }
                _ => errs.push(ParseError { line: line_no, msg: "Otherwise/Meanwhile outside an If or In parallel block".into() }),
            },
            Kind::End => match stack.pop() {
                Some((k, branches, _)) => sink(&mut root, &mut stack).push(Stmt::Group { kind: k, branches }),
                None => errs.push(ParseError { line: line_no, msg: "End without an open block".into() }),
            },
        }
    }
    for (k, _, l) in stack.iter().rev() {
        errs.push(ParseError { line: *l, msg: format!("{} block opened here is never closed with End.", k.name()) });
    }
    if errs.is_empty() {
        spec.body = root;
        Ok(spec)
    } else {
        Err(errs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn reg() -> Registry { Registry::builtin() }

    #[test]
    fn ids() {
        assert_eq!(split_id("R4.2 x"), (Some("R4.2".into()), "x"));
        assert_eq!(split_id("AC-7: x"), (Some("AC-7".into()), "x"));
        assert_eq!(split_id("REQ-12) x"), (Some("REQ-12".into()), "x"));
        assert_eq!(split_id("Camera sends"), (None, "Camera sends"));
    }

    #[test]
    fn arrows() {
        let s = parse("R1. Camera streams gray frame to Detector.\nR2. Detector returns boxes to the cascade.\nR3. Detector receives config from Vesdb.", &reg()).unwrap();
        match &s.body[..] {
            [Stmt::Msg { from: f1, to: t1, arrow: a1, .. },
             Stmt::Msg { from: f2, to: t2, arrow: a2, .. },
             Stmt::Msg { from: f3, to: t3, arrow: a3, label: l3, .. }] => {
                assert_eq!((f1.as_str(), t1.as_str(), *a1), ("Camera", "Detector", "->>"));
                assert_eq!((f2.as_str(), t2.as_str(), *a2), ("Detector", "Cascade", "-->"));
                assert_eq!((f3.as_str(), t3.as_str(), *a3), ("Ledger", "Detector", "->"));
                assert_eq!(l3, "config");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn rejects_invented_service() {
        let e = parse("R1. PaymentService charges card.", &reg()).unwrap_err();
        assert!(e[0].msg.contains("no registered participant"));
    }

    #[test]
    fn unbalanced_and_orphan_else() {
        assert!(parse("R1. If hazard:\nR2. Cascade drops frame.", &reg()).is_err());
        assert!(parse("R1. Otherwise:\nEnd.", &reg()).is_err());
        assert!(parse("End.", &reg()).is_err());
    }

    #[test]
    fn missing_or_duplicate_id() {
        assert!(parse("Camera sends frame to Detector.", &reg()).is_err());
        assert!(parse("R1 Camera sends frame to Detector.\nR1 Detector returns boxes to Cascade.", &reg()).is_err());
    }
}
