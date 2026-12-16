use req2plantuml::{convert, grammar_card, mcc, registry::Registry, server};
use std::process::ExitCode;

const USAGE: &str = "req2plantuml — requirements -> PlantUML sequence diagrams (participants = dhaneshkk/* repos)

USAGE:
  req2plantuml convert <requirements.txt> [-o out.puml] [--svg out.svg] [--registry FILE]
  req2plantuml render  <diagram.puml> [-o out.svg]                            SVG via plantuml-rs (in-process, no Java)
  req2plantuml check   <diagram.puml> <requirements.txt> [--registry FILE]   gate an edited/LLM .puml
  req2plantuml eval    <gold.tsv> [--registry FILE]                           MCC of the statement classifier
  req2plantuml serve   [--addr 0.0.0.0:8088] [--registry FILE]                OpenAI-compatible /v1/chat/completions
  req2plantuml draft   <prose.txt> --endpoint URL --model NAME [-o out.puml]  (build with --features llm; key from OPENAI_API_KEY)
  req2plantuml registry [--registry FILE]                                     print participants + grammar card
  (--features lemmalog)
  req2plantuml lint    <files.req...> [--why] [--coverage] [--no-vg360] [--rules FILE] [--fail-on violation|warning]
  req2plantuml why     <file.req> <req-id>                                    facts + findings that depend on one requirement
  req2plantuml watch   <files.req...> [--interval ms]                         re-lint on save, scoped retraction
  (--features reader; gliner for the real model)
  --reader fixture:FILE | gliner[:MODEL_DIR]  [--reader-threshold 0.5]       on convert, lint, eval
  req2plantuml eval    <gold_spans.tsv> --spans [--reader SPEC]                span-level MCC (lemmalog gold format)
  req2plantuml constraints list <files.req...> --reader SPEC                  reader-proposed constraints
  req2plantuml constraints approve <file.req> <req-id> --participant P [--constraint read_only] [--by NAME]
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
    // a flag this build cannot honour is an error, never silently ignored
    for (flag_name, feature, on) in [
        ("--reader", "reader", cfg!(feature = "reader")),
        ("--svg", "render", cfg!(feature = "render")),
        ("--endpoint", "llm", cfg!(feature = "llm")),
    ] {
        if args.iter().any(|a| a == flag_name) && !on {
            return Err(format!("{flag_name} needs a build with `--features {feature}`"));
        }
    }
    let pos = |i: usize| args.get(i).filter(|a| !a.starts_with("--")).cloned().ok_or(USAGE.to_string());
    let write_out = |s: &str| -> Result<(), String> {
        match flag(&args, "-o") {
            Some(o) => std::fs::write(&o, s).map_err(|e| format!("{o}: {e}")).map(|_| eprintln!("wrote {o}")),
            None => { print!("{s}"); Ok(()) }
        }
    };
    #[cfg(feature = "render")]
    let write_svg = |puml: &str| -> Result<(), String> {
        if let Some(path) = flag(&args, "--svg") {
            let svg = req2plantuml::render::svg(puml)?;
            std::fs::write(&path, svg).map_err(|e| format!("{path}: {e}"))?;
            eprintln!("wrote {path}");
        }
        Ok(())
    };
    #[cfg(not(feature = "render"))]
    let write_svg = |_: &str| -> Result<(), String> { Ok(()) };
    match cmd {
        #[cfg(feature = "reader")]
        "convert" if flag(&args, "--reader").is_some() => {
            let src = read(&pos(2)?)?;
            let mut rd = req2plantuml::constraints::reader_from_args(&args, &reg)?.unwrap();
            let (out, rep) = req2plantuml::reader::convert_with_reader(&src, &reg, &mut rd);
            for p in &rep.proposals {
                eprintln!("PROPOSED  {} on {} from {} (conf {:.2})", p.constraint, p.participant, p.req, p.score);
            }
            let p = out.map_err(|e| format!("REJECTED\n- {}", e.join("\n- ")))?;
            if !rep.overrides.is_empty() {
                eprintln!("{} arrow(s) read by the second reader (marked via=gliner)", rep.overrides.len());
            }
            write_svg(&p)?;
            write_out(&p)
        }
        "convert" => {
            let src = read(&pos(2)?)?;
            let p = convert(&src, &reg).map_err(|e| format!("REJECTED\n- {}", e.join("\n- ")))?;
            write_svg(&p)?;
            write_out(&p)
        }
        "check" => {
            let puml = read(&pos(2)?)?;
            let spec = req2plantuml::parse::parse(&read(&pos(3)?)?, &reg)
                .map_err(|e| e.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("\n"))?;
            let g = req2plantuml::emit::gate(&puml, &spec);
            if g.is_empty() { println!("OK: balanced, all {} requirement IDs traced once, closed world{}", spec.ids.len(), if cfg!(feature = "render") { ", renders" } else { "" }); Ok(()) }
            else { Err(format!("GATE FAILED\n- {}", g.join("\n- "))) }
        }
        #[cfg(feature = "reader")]
        "eval" if args.iter().any(|a| a == "--spans") => {
            let gold = lemmalog::extract::eval::Gold::parse(&read(&pos(2)?)?)?;
            let reader = req2plantuml::constraints::reader_from_args(&args, &reg)?;
            let label = flag(&args, "--reader").unwrap_or_else(|| "none (rule parser only)".into());
            let mut x = req2plantuml::reader::LineExtractor { reg: &reg, reader };
            let c = lemmalog::extract::eval::score(&mut x, &gold);
            println!("span-level, reader: {label}");
            println!("episodes {}  tp {}  tn {}  fp {} (spurious {})  fn {}", gold.episodes.len(), c.tp, c.tn, c.fp, c.spurious, c.fn_);
            println!("MCC {:.4}   labelled MCC {:.4}   precision {:.3}   recall {:.3}", c.mcc(), c.labelled_mcc(), c.precision(), c.recall());
            for m in &c.misses { println!("MISS {m:?}"); }
            Ok(())
        }
        "eval" => {
            let gold = read(&pos(2)?)?;
            #[cfg(feature = "reader")]
            let r = match req2plantuml::constraints::reader_from_args(&args, &reg)? {
                Some(mut rd) => {
                    println!("with second reader: {}", flag(&args, "--reader").unwrap_or_default());
                    mcc::evaluate_with(&gold, &mut |b| req2plantuml::reader::classify_with(b, &reg, &mut rd))?
                }
                None => mcc::evaluate(&gold, &reg)?,
            };
            #[cfg(not(feature = "reader"))]
            let r = mcc::evaluate(&gold, &reg)?;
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
        #[cfg(feature = "reader")]
        "constraints" => req2plantuml::constraints::cli(&args, &reg),
        #[cfg(not(feature = "reader"))]
        "constraints" => Err("rebuild with `--features reader`".into()),
        #[cfg(not(feature = "lemmalog"))]
        "lint" | "why" | "watch" => Err("rebuild with `cargo build --release --features lemmalog`".into()),
        #[cfg(feature = "render")]
        "render" => {
            let puml = read(&pos(2)?)?;
            let svg = req2plantuml::render::svg(&puml)?;
            match flag(&args, "-o") {
                Some(o) => std::fs::write(&o, svg).map_err(|e| format!("{o}: {e}")).map(|_| eprintln!("wrote {o}")),
                None => { print!("{svg}"); Ok(()) }
            }
        }
        #[cfg(not(feature = "render"))]
        "render" => Err("rebuild with `--features render` (default)".into()),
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
    // Exit quietly when stdout is closed early (`req2plantuml eval ... | head`)
    // instead of panicking with "failed printing to stdout: Broken pipe".
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        if msg.contains("Broken pipe") {
            std::process::exit(0);
        }
        default_hook(info);
    }));
    match run(std::env::args().collect()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => { eprintln!("{e}"); ExitCode::FAILURE }
    }
}
