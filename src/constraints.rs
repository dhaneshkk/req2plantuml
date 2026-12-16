//! Constraint proposals from the reader, and their approval.
//!
//! The reader may only *propose* a constraint (`proposed_constraint`); no
//! rule reads that predicate. A person approves one with
//! `req2plantuml constraints approve`, which appends a row to the approvals
//! file; `lint` loads approved rows as `constraint` facts whose provenance
//! names the approver and date.

use crate::facts::{Arg, Fact};
use crate::lint::Store;
use crate::reader::{Proposal, Reader};
use crate::reader::ScopedFixture;
use lemmalog::extract::{RelationBackend, SentenceAnalysis};

pub const DEFAULT_FILE: &str = "constraints.approved";

/// Any backend the CLI can select with `--reader`.
pub enum AnyBackend {
    Fixture(ScopedFixture),
    #[cfg(feature = "gliner")]
    Gline(Box<lemmalog::extract::gline::GlineBackend>),
}

impl RelationBackend for AnyBackend {
    fn analyse(&mut self, s: &[String]) -> Result<Vec<SentenceAnalysis>, String> {
        match self {
            AnyBackend::Fixture(b) => b.analyse(s),
            #[cfg(feature = "gliner")]
            AnyBackend::Gline(b) => b.analyse(s),
        }
    }
}

/// `--reader fixture:FILE` or `--reader gliner[:MODEL_DIR]`.
pub fn backend(spec: &str) -> Result<AnyBackend, String> {
    if let Some(path) = spec.strip_prefix("fixture:") {
        let t = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        return Ok(AnyBackend::Fixture(crate::reader::fixture_from_tsv(&t)?));
    }
    if spec == "gliner" || spec.starts_with("gliner:") {
        #[cfg(feature = "gliner")]
        {
            return crate::gliner_backend::load(spec.strip_prefix("gliner:")).map(|b| AnyBackend::Gline(Box::new(b)));
        }
        #[cfg(not(feature = "gliner"))]
        return Err("rebuild with `--features gliner` for the GLiNER backend".into());
    }
    Err(format!("unknown --reader {spec}; use fixture:FILE or gliner[:DIR]"))
}

pub fn reader_from_args(args: &[String], reg: &crate::registry::Registry) -> Result<Option<Reader<AnyBackend>>, String> {
    let Some(spec) = crate::cli_lint::flag_one(args, "--reader") else { return Ok(None) };
    // the threshold is set after the first span-level MCC run (plan, Phase 5)
    let thr = crate::cli_lint::flag_one(args, "--reader-threshold").and_then(|x| x.parse().ok()).unwrap_or(0.5);
    Ok(Some(Reader::new(backend(&spec)?, reg, thr)))
}

pub fn proposal_facts(doc: &str, props: &[Proposal]) -> Vec<Fact> {
    props
        .iter()
        .map(|p| Fact {
            pred: "proposed_constraint".into(),
            args: vec![
                Arg::S(p.constraint.clone()),
                Arg::S(p.participant.clone()),
                Arg::S(format!("{doc}#{}", p.req)),
            ],
            conf_milli: (p.score * 1000.0).round() as u32,
            prov: format!("{doc}#{}", p.req),
        })
        .collect()
}

/// Rows: doc#req <TAB> constraint <TAB> participant <TAB> approver <TAB> date
pub fn load_approved(st: &mut Store, args: &[String]) -> Result<usize, String> {
    let path = crate::cli_lint::flag_one(args, "--approved").unwrap_or_else(|| DEFAULT_FILE.into());
    let Ok(text) = std::fs::read_to_string(&path) else { return Ok(0) };
    let mut facts = Vec::new();
    for (n, l) in text.lines().enumerate() {
        if l.trim().is_empty() || l.starts_with('#') {
            continue;
        }
        let c: Vec<&str> = l.split('\t').collect();
        let [req, con, part, by, date] = c.as_slice() else {
            return Err(format!("{path} line {}: expected 5 tab-separated columns", n + 1));
        };
        facts.push(Fact {
            pred: "constraint".into(),
            args: vec![Arg::S(con.to_string()), Arg::S(part.to_string()), Arg::S(req.to_string())],
            conf_milli: 1000,
            prov: format!("approved by {by} on {date} {req}"),
        });
    }
    let n = facts.len();
    st.set_doc("__approved__", facts);
    Ok(n)
}

fn today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86400).unwrap_or(0) as i64;
    // civil-from-days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `constraints list|approve`.
pub fn cli(args: &[String], reg: &crate::registry::Registry) -> Result<(), String> {
    let p = crate::cli_lint::positionals(args, 3);
    match args.get(2).map(String::as_str) {
        Some("list") => {
            let mut rd = reader_from_args(args, reg)?.ok_or("constraints list needs --reader")?;
            for f in &p {
                let src = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
                let rep = crate::reader::read_source(&src, reg, &mut rd);
                for pr in rep.proposals {
                    println!("PROPOSED  {}  {}  {}#{}  conf {:.2}", pr.constraint, pr.participant, crate::facts::doc_name(f), pr.req, pr.score);
                }
            }
            Ok(())
        }
        Some("approve") => {
            let [file, req] = p.as_slice() else {
                return Err("usage: constraints approve <file.req> <req-id> --participant P [--constraint read_only] [--by NAME]".into());
            };
            let part = crate::cli_lint::flag_one(args, "--participant").ok_or("--participant required")?;
            if reg.get(&part).is_none() {
                return Err(format!("{part} is not a registry participant"));
            }
            let con = crate::cli_lint::flag_one(args, "--constraint").unwrap_or_else(|| "read_only".into());
            let by = crate::cli_lint::flag_one(args, "--by").or_else(|| std::env::var("USER").ok()).unwrap_or_else(|| "unknown".into());
            let path = crate::cli_lint::flag_one(args, "--approved").unwrap_or_else(|| DEFAULT_FILE.into());
            let row = format!("{}#{req}\t{con}\t{part}\t{by}\t{}\n", crate::facts::doc_name(file), today());
            use std::io::Write;
            std::fs::OpenOptions::new().create(true).append(true).open(&path)
                .and_then(|mut f| f.write_all(row.as_bytes()))
                .map_err(|e| format!("{path}: {e}"))?;
            print!("approved: {row}");
            Ok(())
        }
        _ => Err("usage: req2plantuml constraints list <files> --reader SPEC | approve <file> <req-id> --participant P".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint::{CORE, VG360};
    use crate::registry::Registry;

    // obligation: REQ-CONSTRAINT-approval-gate
    #[test]
    fn proposed_constraint_changes_no_lint_until_approved() {
        let reg = Registry::builtin();
        let d = "R1. Cascade sends clip to Vesdb.";
        let spec = crate::parse::parse(d, &reg).unwrap();
        let mut st = Store::new(&reg, &[CORE, VG360]).unwrap();
        st.set_doc("d", crate::facts::spec_facts("d", d, &spec));
        let prop = Proposal { req: "R9".into(), constraint: "read_only".into(), participant: "Ledger".into(), score: 0.99 };
        st.set_doc("d_proposals", proposal_facts("d", &[prop]));
        assert!(st.findings().is_empty(), "proposal must not fire rules");
        let dir = std::env::temp_dir().join(format!("r2p-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("approved.tsv");
        std::fs::write(&f, "d#R9\tread_only\tLedger\tDhanesh\t2026-12-16\n").unwrap();
        let args = vec!["x".into(), "lint".into(), "--approved".into(), f.to_string_lossy().to_string()];
        assert_eq!(load_approved(&mut st, &args).unwrap(), 1);
        let fs = st.findings();
        assert!(fs.iter().any(|x| x.kind == "read_only" && x.subject == "d#R1"), "{fs:?}");
        assert!(fs.iter().any(|x| x.prov.iter().any(|p| p.contains("approved by Dhanesh"))));
    }

    #[test]
    fn today_is_iso() {
        let t = today();
        assert_eq!(t.len(), 10);
        assert_eq!(&t[4..5], "-");
    }
}
