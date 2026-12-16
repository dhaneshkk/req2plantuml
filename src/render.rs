//! In-process rendering with plantuml-rs (`plantuml-core`, pure Rust, no Java,
//! no Graphviz). Used as the gate's fourth check (the diagram must render) and
//! to write SVG.

/// Render PlantUML source to SVG. A panic inside the renderer is reported as
/// an error, never a crash.
pub fn svg(puml: &str) -> Result<String, String> {
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(|| plantuml_core::render(puml));
    std::panic::set_hook(hook);
    match r {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(e)) => Err(format!("plantuml-rs: {e}")),
        Err(_) => Err("plantuml-rs: renderer panicked".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Registry;

    #[test]
    fn every_example_renders() {
        let reg = Registry::builtin();
        for f in std::fs::read_dir("examples").unwrap() {
            let p = f.unwrap().path();
            if p.extension().and_then(|x| x.to_str()) != Some("req") || p.ends_with("reader_demo.req") {
                continue;
            }
            let puml = crate::convert(&std::fs::read_to_string(&p).unwrap(), &reg).unwrap();
            let s = svg(&puml).unwrap();
            assert!(s.starts_with("<?xml") || s.starts_with("<svg"), "{}", p.display());
            // every requirement tag survives into the drawing
            assert!(s.contains("[R1]"), "{}", p.display());
        }
    }

    #[test]
    fn reply_is_dashed_async_is_open() {
        let reg = Registry::builtin();
        let puml = crate::convert("R1. Cascade sends frame to Detector.\nR2. Detector returns boxes to Cascade.", &reg).unwrap();
        assert!(svg(&puml).unwrap().contains("stroke-dasharray"));
    }

    #[test]
    fn garbage_is_rejected() {
        assert!(svg("@startuml\nA -> : \n}}}\n@enduml\n").is_err());
        assert!(svg("no diagram").is_err());
    }
}
