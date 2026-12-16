//! CLI commands backed by the lemmalog store: lint, why, watch.

use crate::facts::{doc_name, spec_facts};
use crate::lint::{self, Finding, Store};
use crate::parse::parse;
use crate::registry::Registry;
use std::collections::BTreeSet;

/// Flags that take a value (so their value is not taken as a file).
pub const VALUED: &[&str] = &["--fail-on", "--rules", "--registry", "-o", "--addr", "--approved", "--interval", "--reader", "--reader-threshold", "--participant", "--constraint", "--by", "--endpoint", "--model", "--svg"];

pub fn positionals(args: &[String], from: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = from;
    while i < args.len() {
        let a = &args[i];
        if VALUED.contains(&a.as_str()) {
            i += 2;
            continue;
        }
        if !a.starts_with("--") {
            out.push(a.clone());
        }
        i += 1;
    }
    out
}

fn flag_all(args: &[String], name: &str) -> Vec<String> {
    args.windows(2).filter(|w| w[0] == name).map(|w| w[1].clone()).collect()
}

/// Build a store with the selected packs and load every file.
pub fn build(args: &[String], reg: &Registry, files: &[String]) -> Result<Store, String> {
    let extra: Vec<String> = flag_all(args, "--rules")
        .iter()
        .map(|f| std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}")))
        .collect::<Result<_, _>>()?;
    let mut packs: Vec<&str> = vec![lint::CORE];
    if !args.iter().any(|a| a == "--no-vg360") {
        packs.push(lint::VG360);
    }
    if args.iter().any(|a| a == "--coverage") {
        packs.push(lint::COVERAGE);
    }
    packs.extend(extra.iter().map(String::as_str));
    let mut st = Store::new(reg, &packs)?;
    for f in files {
        load(&mut st, reg, f, args)?;
    }
    #[cfg(feature = "reader")]
    crate::constraints::load_approved(&mut st, args)?;
    Ok(st)
}

/// Parse one file (with the second reader when `--reader` is given) and
/// (re)load its facts. Returns (declared, retracted).
pub fn load(st: &mut Store, reg: &Registry, path: &str, args: &[String]) -> Result<(usize, usize), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let rejected = |e: Vec<String>| format!("{path}: REJECTED\n- {}", e.join("\n- "));
    #[cfg(feature = "reader")]
    if let Some(mut rd) = crate::constraints::reader_from_args(args, reg)? {
        let rep = crate::reader::read_source(&text, reg, &mut rd);
        if !rep.human.is_empty() {
            return Err(rejected(rep.human.iter().map(|(i, w)| format!("{i}: NEEDS HUMAN — {w}")).collect()));
        }
        let mut spec = parse(&rep.source, reg).map_err(|e| rejected(e.iter().map(|x| x.to_string()).collect()))?;
        crate::reader::apply_overrides(&mut spec, &rep.overrides);
        let doc = doc_name(path);
        st.set_doc(&format!("{doc}__proposals"), crate::constraints::proposal_facts(&doc, &rep.proposals));
        return Ok(st.set_doc(&doc, spec_facts(path, &text, &spec)));
    }
    let _ = args;
    let spec = parse(&text, reg).map_err(|e| rejected(e.iter().map(|x| x.to_string()).collect()))?;
    Ok(st.set_doc(&doc_name(path), spec_facts(path, &text, &spec)))
}

pub fn lint(args: &[String], reg: &Registry) -> Result<(), String> {
    let files = positionals(args, 2);
    if files.is_empty() {
        return Err("lint needs at least one requirements file".into());
    }
    let mut st = build(args, reg, &files)?;
    let fs = st.findings();
    if fs.is_empty() {
        println!("lint: no findings in {} file(s)", files.len());
    } else {
        print!("{}", lint::render(&fs));
        if args.iter().any(|a| a == "--why") {
            for f in &fs {
                println!("\n{} {} {}", f.severity, f.kind, f.subject);
                print!("{}", st.why(f));
            }
        }
    }
    for (c, p, r, conf) in st.proposed() {
        println!("PROPOSED  {c} on {p} from {r} (conf {conf:.2}) — no effect until `req2plantuml constraints approve`");
    }
    let v = fs.iter().filter(|f| f.severity == "violation").count();
    let w = fs.len() - v;
    eprintln!("{v} violation(s), {w} warning(s)");
    match crate::cli_lint::flag_one(args, "--fail-on").as_deref() {
        Some("violation") if v > 0 => Err(format!("{v} violation(s)")),
        Some("warning") if !fs.is_empty() => Err(format!("{} finding(s)", fs.len())),
        _ => Ok(()),
    }
}

pub fn flag_one(args: &[String], name: &str) -> Option<String> {
    flag_all(args, name).into_iter().next()
}

pub fn why(args: &[String], reg: &Registry) -> Result<(), String> {
    let p = positionals(args, 2);
    let (file, req) = match p.as_slice() {
        [f, r] => (f.clone(), r.clone()),
        _ => return Err("usage: req2plantuml why <file.req> <req-id>".into()),
    };
    let mut st = build(args, reg, &[file.clone()])?;
    let doc = doc_name(&file);
    println!("facts asserted by {doc}#{req}:");
    print!("{}", st.why_req(&doc, &req));
    let q = format!("{doc}#{req}");
    let hits: Vec<Finding> = st
        .findings()
        .into_iter()
        .filter(|f| f.subject == q || f.prov.iter().any(|p| p.ends_with(&format!("#{req}"))))
        .collect();
    println!("\nfindings that depend on it: {}", hits.len());
    for f in hits {
        println!("\n{} {} {}", f.severity, f.kind, f.subject);
        print!("{}", st.why(&f));
    }
    Ok(())
}

/// Re-lint on save. Only the changed document is re-declared, and only its
/// changed facts; lemmalog's scoped recompute updates derived findings.
pub fn watch(args: &[String], reg: &Registry) -> Result<(), String> {
    let files = positionals(args, 2);
    if files.is_empty() {
        return Err("watch needs at least one requirements file".into());
    }
    let interval = flag_one(args, "--interval").and_then(|x| x.parse().ok()).unwrap_or(1000u64);
    let mut st = build(args, reg, &files)?;
    let key = |f: &Finding| (f.severity.clone(), f.kind.clone(), f.subject.clone());
    let mut prev: BTreeSet<_> = st.findings().iter().map(key).collect();
    print!("{}", lint::render(&st.findings()));
    let mtime = |f: &str| std::fs::metadata(f).and_then(|m| m.modified()).ok();
    let mut seen: Vec<_> = files.iter().map(|f| mtime(f)).collect();
    eprintln!("watching {} file(s); Ctrl-C to stop", files.len());
    loop {
        std::thread::sleep(std::time::Duration::from_millis(interval));
        for (i, f) in files.iter().enumerate() {
            let m = mtime(f);
            if m == seen[i] {
                continue;
            }
            seen[i] = m;
            match load(&mut st, reg, f, args) {
                Ok((added, gone)) => {
                    let now: BTreeSet<_> = st.findings().iter().map(key).collect();
                    println!("{f}: {added} fact(s) declared, {gone} retracted");
                    for x in now.difference(&prev) {
                        println!("  + {} {} {}", x.0, x.1, x.2);
                    }
                    for x in prev.difference(&now) {
                        println!("  - {} {} {}", x.0, x.1, x.2);
                    }
                    prev = now;
                }
                Err(e) => println!("{e}"),
            }
        }
    }
}
