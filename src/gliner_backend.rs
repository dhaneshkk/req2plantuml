//! Real GLiNER backend (feature `gliner`): lemmalog's `GlineBackend` with a
//! req2plantuml relation schema (component labels, message relations).
//! Model and ONNX Runtime are found exactly as lemmalog finds them
//! (`LEMMALOG_GLINER_DIR`, `ORT_DYLIB_PATH`, ~/.lemmalog/lib).

use crate::reader::{ENTITY_LABELS, RELATIONS};
use gliner::model::input::relation::schema::RelationSchema;
use lemmalog::extract::gline::GlineBackend;
use lemmalog::extract::GlinerConfig;

pub fn schema() -> RelationSchema {
    let mut s = RelationSchema::new();
    for (label, _, _) in RELATIONS {
        s.push_with_allowed_labels(label, ENTITY_LABELS, ENTITY_LABELS);
    }
    s
}

/// `dir`: model directory (tokenizer.json, onnx/model.onnx); default from lemmalog's config.
pub fn load(dir: Option<&str>) -> Result<GlineBackend, String> {
    let mut cfg = GlinerConfig::from_env()?;
    if let Some(d) = dir {
        cfg.tokenizer = format!("{d}/tokenizer.json");
        cfg.model = format!("{d}/onnx/model.onnx");
    }
    let missing = cfg.missing();
    if !missing.is_empty() {
        return Err(format!("GLiNER files not found: {} (see lemmalog README: huggingface-cli download onnx-community/gliner-multitask-large-v0.5)", missing.join(", ")));
    }
    if let Some(p) = &cfg.ort_dylib {
        if std::env::var_os("ORT_DYLIB_PATH").is_none() {
            std::env::set_var("ORT_DYLIB_PATH", p);
        }
    }
    let labels = ENTITY_LABELS.iter().map(|s| s.to_string()).collect();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let r = std::panic::catch_unwind(|| GlineBackend::with_schema(&cfg.tokenizer, &cfg.model, labels, schema()));
    std::panic::set_hook(hook);
    // the reader applies its own threshold; let the model report low scores too
    r.map_err(|_| "ONNX Runtime could not be loaded (set ORT_DYLIB_PATH or run lemmalog's scripts/install.sh)".to_string())?
        .map(|b| b.with_threshold(0.3))
}
