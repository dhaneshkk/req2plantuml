//! Requirements as a lemmalog deductive store: lint, why, watch.
//!
//! `Store` keeps one engine for every loaded document. Re-loading a document
//! diffs its new base facts against the old ones and only retracts/declares
//! the difference, so lemmalog's scoped recompute withdraws exactly the
//! findings that depended on changed requirements.

use crate::facts::{registry_facts, Arg, Fact};
use crate::registry::Registry;
use lemmalog::{Ann, Engine, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const CORE: &str = include_str!("../rules/core.dl");
pub const VG360: &str = include_str!("../rules/vg360.dl");
pub const COVERAGE: &str = include_str!("../rules/coverage.dl");

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub severity: String, // violation | warning
    pub kind: String,
    pub subject: String,
    pub conf_milli: u32,
    pub prov: Vec<String>,
}

pub struct Store {
    pub engine: Engine<Ann>,
    docs: BTreeMap<String, BTreeSet<Fact>>,
}

impl Store {
    /// `packs`: rule-pack sources, installed in order.
    pub fn new(reg: &Registry, packs: &[&str]) -> Result<Self, String> {
        let mut engine: Engine<Ann> = Engine::new();
        // Work-around for lemmalog b237be4: `X \= "c"` never holds while the
        // symbol "c" is not yet interned (resolve_term returns None). Intern
        // every quoted constant in the packs first. Upstream fix:
        // patches/lemmalog-ne-uninterned.patch
        for p in packs {
            for (i, part) in p.split('"').enumerate() {
                if i % 2 == 1 {
                    engine.sym(part);
                }
            }
        }
        for p in packs {
            engine.install_program(p).map_err(|e| format!("rule pack: {e}"))?;
        }
        let mut st = Store { engine, docs: BTreeMap::new() };
        for f in registry_facts(reg) {
            st.declare(&f);
        }
        st.engine.run();
        Ok(st)
    }

    fn values(&mut self, f: &Fact) -> Vec<Value> {
        f.args
            .iter()
            .map(|a| match a {
                Arg::S(s) => self.engine.sym(s),
                Arg::I(i) => Value::Int(*i),
            })
            .collect()
    }

    fn declare(&mut self, f: &Fact) {
        let v = self.values(f);
        self.engine.declare(&f.pred, &v, Ann::base(f.conf_milli as f64 / 1000.0, [f.prov.clone()]));
    }

    fn retract(&mut self, f: &Fact) {
        let v = self.values(f);
        self.engine.retract(&f.pred, &v);
    }

    /// Load or reload one document's facts; returns (declared, retracted).
    /// Facts are diffed by (pred, args, conf, prov), so an unchanged
    /// requirement in an edited file keeps its old fact (its provenance
    /// carries the file revision, so a changed file re-declares
    /// all of its facts unless `stable_prov` strips the revision first).
    pub fn set_doc(&mut self, doc: &str, facts: Vec<Fact>) -> (usize, usize) {
        let new: BTreeSet<Fact> = facts.into_iter().map(stable_prov).collect();
        let old = self.docs.remove(doc).unwrap_or_default();
        let gone: Vec<Fact> = old.difference(&new).cloned().collect();
        let added: Vec<Fact> = new.difference(&old).cloned().collect();
        for f in &gone {
            self.retract(f);
        }
        for f in &added {
            self.declare(f);
        }
        self.docs.insert(doc.to_string(), new);
        self.engine.run();
        (added.len(), gone.len())
    }

    pub fn remove_doc(&mut self, doc: &str) {
        if let Some(old) = self.docs.remove(doc) {
            for f in &old {
                self.retract(f);
            }
            self.engine.run();
        }
    }

    pub fn findings(&self) -> Vec<Finding> {
        let mut out = Vec::new();
        for sev in ["violation", "warning"] {
            for k in self.engine.relation_keys(sev) {
                let disp: Vec<String> = k.iter().map(|v| self.engine.interner.display(v)).collect();
                let (conf, prov) = match self.engine.fact(sev, &k) {
                    Some(f) => ((f.ann.conf * 1000.0).round() as u32, f.ann.prov.iter().cloned().collect()),
                    None => (0, vec![]),
                };
                out.push(Finding {
                    severity: sev.into(),
                    kind: disp.first().cloned().unwrap_or_default(),
                    subject: disp.get(1).cloned().unwrap_or_default(),
                    conf_milli: conf,
                    prov,
                });
            }
        }
        out.sort();
        out
    }

    /// Reader-proposed constraints awaiting approval: (constraint, participant, req, conf).
    pub fn proposed(&self) -> Vec<(String, String, String, f64)> {
        self.engine
            .relation_keys("proposed_constraint")
            .into_iter()
            .map(|k| {
                let d: Vec<String> = k.iter().map(|v| self.engine.interner.display(v)).collect();
                let conf = self.engine.fact("proposed_constraint", &k).map(|f| f.ann.conf).unwrap_or(0.0);
                (d[0].clone(), d[1].clone(), d[2].clone(), conf)
            })
            .collect()
    }

    pub fn why(&mut self, f: &Finding) -> String {
        let a = [self.engine.sym(&f.kind), self.engine.sym(&f.subject)];
        self.engine.why(&f.severity, &a)
    }

    /// Proof trees of the base facts asserted by one requirement.
    pub fn why_req(&self, doc: &str, req: &str) -> String {
        let q = format!("{doc}#{req}");
        let mut out = String::new();
        if let Some(facts) = self.docs.get(doc) {
            for f in facts.iter().filter(|f| matches!(f.args.first(), Some(Arg::S(s)) if *s == q)) {
                out.push_str(&format!("{}  (conf {:.3}, prov {})\n", f.render(), f.conf_milli as f64 / 1000.0, f.prov));
            }
        }
        out
    }
}

/// Provenance without the content revision (`doc@rev#R1` -> `doc#R1`), so
/// editing one line of a file does not re-declare every other line.
fn stable_prov(mut f: Fact) -> Fact {
    if let (Some(at), Some(hash)) = (f.prov.find('@'), f.prov.find('#')) {
        if at < hash {
            f.prov = format!("{}{}", &f.prov[..at], &f.prov[hash..]);
        }
    }
    f
}

pub fn render(findings: &[Finding]) -> String {
    let mut s = String::new();
    for f in findings {
        s.push_str(&format!(
            "{:<9} {:<15} {:<34} conf {:.2}  from {}\n",
            f.severity.to_uppercase(),
            f.kind,
            f.subject,
            f.conf_milli as f64 / 1000.0,
            f.prov.join(", ")
        ));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::spec_facts;
    use crate::parse::parse;

    fn store_with(docs: &[(&str, &str)], packs: &[&str]) -> Store {
        let reg = Registry::builtin();
        let mut st = Store::new(&reg, packs).unwrap();
        for (name, text) in docs {
            let spec = parse(text, &reg).unwrap();
            st.set_doc(name, spec_facts(name, text, &spec));
        }
        st
    }
    fn has(st: &Store, kind: &str, subj: &str) -> bool {
        st.findings().iter().any(|f| f.kind == kind && f.subject == subj)
    }

    // obligation: REQ-LINT-read_only
    #[test]
    fn read_only_fires_and_not() {
        let w = "R1. Constraint on Vesdb: read-only.\nR2. Cascade sends clip to Vesdb.";
        let r = "R1. Constraint on Vesdb: read-only.\nR2. Cascade reads clip from Vesdb.";
        assert!(has(&store_with(&[("w", w)], &[CORE]), "read_only", "w#R2"));
        assert!(store_with(&[("r", r)], &[CORE]).findings().is_empty());
    }

    // obligation: REQ-LINT-vg360-panel
    #[test]
    fn vg360_pack_makes_panel_read_only_everywhere() {
        let d = "R1. Bridge sends setpoint to the F&G panel.";
        assert!(!has(&store_with(&[("d", d)], &[CORE]), "read_only", "d#R1"));
        assert!(has(&store_with(&[("d", d)], &[CORE, VG360]), "read_only", "d#R1"));
    }

    // obligation: REQ-LINT-orphan_reply
    #[test]
    fn orphan_reply_fires_and_not() {
        let bad = "R1. Detector returns boxes to Cascade.";
        let ok = "R1. Cascade sends frame to Detector.\nR2. Detector returns boxes to Cascade.";
        assert!(has(&store_with(&[("b", bad)], &[CORE]), "orphan_reply", "b#R1"));
        assert!(store_with(&[("o", ok)], &[CORE]).findings().is_empty());
    }

    // obligation: REQ-LINT-no_else
    #[test]
    fn no_else_fires_and_not() {
        let bad = "R1. If hazard:\nR1.1 Cascade sends event to Rules.\nEnd.";
        let ok = "R1. If hazard:\nR1.1 Cascade sends event to Rules.\nR2. Otherwise:\nR2.1 Cascade drops frame.\nEnd.";
        assert!(has(&store_with(&[("b", bad)], &[CORE]), "no_else", "b#R1"));
        assert!(store_with(&[("o", ok)], &[CORE]).findings().is_empty());
    }

    // obligation: REQ-LINT-unsealed_alert
    #[test]
    fn unsealed_alert_fires_and_not() {
        let bad = "R1. If gas:\nR1.1 Rules publishes alert to the broker.\nR2. Otherwise:\nR2.1 Rules drops it.\nEnd.";
        let ok = "R1. If gas:\nR1.1 Rules publishes alert to the broker.\nR1.2 Rules sends incident to Vesdb.\nR2. Otherwise:\nR2.1 Rules drops it.\nEnd.";
        assert!(has(&store_with(&[("b", bad)], &[CORE, VG360]), "unsealed_alert", "b#R1.1"));
        assert!(!has(&store_with(&[("o", ok)], &[CORE, VG360]), "unsealed_alert", "o#R1.1"));
    }

    // obligation: REQ-LINT-kind_clash
    #[test]
    fn kind_clash_across_documents() {
        let a = "R1. Rules publishes gas alert to the broker.";
        let b = "R1. Rules sends gas alert to the broker.";
        let st = store_with(&[("a", a), ("b", b)], &[CORE]);
        assert!(has(&st, "kind_clash", "a#R1") && has(&st, "kind_clash", "b#R1"));
        assert!(store_with(&[("a", a)], &[CORE]).findings().is_empty());
    }

    // obligation: REQ-WATCH-scoped
    #[test]
    fn watch_equals_rebuild() {
        let reg = Registry::builtin();
        let v1 = "R1. Detector returns boxes to Cascade.\nR2. If gas:\nR2.1 Rules publishes alert to the broker.\nEnd.";
        let v2 = "R0. Cascade sends frame to Detector.\nR1. Detector returns boxes to Cascade.\nR2. If gas:\nR2.1 Rules publishes alert to the broker.\nR2.2 Rules sends incident to Vesdb.\nEnd.";
        let mut inc = store_with(&[("d", v1)], &[CORE, VG360]);
        assert!(has(&inc, "orphan_reply", "d#R1") && has(&inc, "unsealed_alert", "d#R2.1"));
        let spec2 = parse(v2, &reg).unwrap();
        let (added, gone) = inc.set_doc("d", spec_facts("d", v2, &spec2));
        assert!(added > 0 && gone < added + 10);
        let full = store_with(&[("d", v2)], &[CORE, VG360]);
        let strip = |v: Vec<Finding>| v.into_iter().map(|f| (f.severity, f.kind, f.subject)).collect::<Vec<_>>();
        assert_eq!(strip(inc.findings()), strip(full.findings()));
        assert!(!has(&inc, "orphan_reply", "d#R1") && !has(&inc, "unsealed_alert", "d#R2.1"));
    }

    #[test]
    fn why_reaches_requirement() {
        let mut st = store_with(&[("b", "R1. Detector returns boxes to Cascade.")], &[CORE]);
        let f = st.findings().into_iter().next().unwrap();
        let w = st.why(&f);
        assert!(w.contains("b#R1") && w.contains("asserted"), "{w}");
    }
}
