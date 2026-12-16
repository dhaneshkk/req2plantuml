use req2plantuml::{convert, grammar_card, mcc, registry::Registry, server};
use std::process::ExitCode;

const USAGE: &str = "req2plantuml — requirements -> PlantUML sequence diagrams (participants = dhaneshkk/* repos)

USAGE:
  req2plantuml convert <requirements.txt> [-o out.puml] [--registry FILE]
  req2plantuml check   <diagram.puml> <requirements.txt> [--registry FILE]   gate an edited/LLM .puml
  req2plantuml eval    <gold.tsv> [--registry FILE]                           MCC of the statement classifier
  req2plantuml serve   [--addr 0.0.0.0:8088] [--registry FILE]                OpenAI-compatible /v1/chat/completions
  req2plantuml draft   <prose.txt> --endpoint URL --model NAME [-o out.puml]  (build with --features llm; key from OPENAI_API_KEY)
  req2plantuml registry [--registry FILE]                                     print participants + grammar card
  (--features lemmalog)
  req2plantuml lint    <files.req...> [--why] [--coverage] [--no-vg360] [--rules FILE] [--fail-on violation|warning]
  req2plantuml why     <file.req> <req-id>                                    facts + findings that depend on one requirement
  req2plantuml watch   <files.req...> [--interval ms]                         re-lint on save, scoped retraction
";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1).cloned())
}

fn read(p: &str) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))
}

fn run(args: Vec<String>) -> Result<(), String> {
    let reg = match flag(&args, "--registry") {
        Some(f) => Registry::parse(&read(&f)?)?,
        None => Registry::builtin(),
    };
    let cmd = args.get(1).map(String::as_str).unwrap_or("");
    let pos = |i: usize| args.get(i).filter(|a| !a.starts_with("--")).cloned().ok_or(USAGE.to_string());
    let write_out = |s: &str| -> Result<(), String> {
        match flag(&args, "-o") {
            Some(o) => std::fs::write(&o, s).map_err(|e| format!("{o}: {e}")).map(|_| eprintln!("wrote {o}")),
            None => { print!("{s}"); Ok(()) }
        }
    };
    match cmd {
        "convert" => {
            let src = read(&pos(2)?)?;
            let p = convert(&src, &reg).map_err(|e| format!("REJECTED\n- {}", e.join("\n- ")))?;
            write_out(&p)
        }
        "check" => {
            let puml = read(&pos(2)?)?;
            let spec = req2plantuml::parse::parse(&read(&pos(3)?)?, &reg)
                .map_err(|e| e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n"))?;
            let g = req2plantuml::emit::gate(&puml, &spec);
            if g.is_empty() { println!("OK: balanced, all {} requirement IDs traced once, closed world", spec.ids.len()); Ok(()) }
            else { Err(format!("GATE FAILED\n- {}", g.join("\n- "))) }
        }
        "eval" => {
            let r = mcc::evaluate(&read(&pos(2)?)?, &reg)?;
            println!("n = {}   multiclass MCC (R_K) = {:.4}", r.n, r.mcc);
            println!("{:<6} {:>7} {:>8}", "class", "support", "MCC");
            for (k, s, m) in &r.per_class {
                if *s > 0 { println!("{:<6} {:>7} {:>8.4}", k.name(), s, m); }
            }
            for (l, g, p, t) in &r.misses { println!("MISS line {l}: gold={} pred={p}  {t}", g.name()); }
            Ok(())
        }
        "serve" => {
            let addr = flag(&args, "--addr").unwrap_or_else(|| "0.0.0.0:8088".into());
            server::serve(&addr, reg).map_err(|e| e.to_string())
        }
        #[cfg(feature = "lemmalog")]
        "lint" => req2plantuml::cli_lint::lint(&args, &reg),
        #[cfg(feature = "lemmalog")]
        "why" => req2plantuml::cli_lint::why(&args, &reg),
        #[cfg(feature = "lemmalog")]
        "watch" => req2plantuml::cli_lint::watch(&args, &reg),
        #[cfg(not(feature = "lemmalog"))]
        "lint" | "why" | "watch" => Err("rebuild with `cargo build --release --features lemmalog`".into()),
        "registry" => { print!("{}", grammar_card(&reg)); Ok(()) }
        #[cfg(feature = "llm")]
        "draft" => {
            let prose = read(&pos(2)?)?;
            let ep = flag(&args, "--endpoint").ok_or("--endpoint required")?;
            let model = flag(&args, "--model").ok_or("--model required")?;
            let key = std::env::var("OPENAI_API_KEY").ok();
            let d = req2plantuml::llm::draft(&prose, &reg, &ep, &model, key.as_deref())?;
            eprintln!("accepted after {} round(s); requirements:\n{}\n", d.rounds, d.requirements);
            write_out(&d.puml)
        }
        #[cfg(not(feature = "llm"))]
        "draft" => Err("rebuild with `cargo build --release --features llm`".into()),
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run(std::env::args().collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
    }
}
