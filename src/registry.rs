//! Participant registry. Every participant is one of your own repos (or a
//! clearly external party such as the F&G panel). A requirement sentence that
//! names nothing in the registry is rejected, so neither a writer nor an LLM
//! can invent a microservice.

#[derive(Debug, Clone, PartialEq)]
pub struct Participant {
    pub kind: String,  // actor | participant | boundary | control | database | queue | collections | entity
    pub id: String,    // PlantUML alias used in arrows
    pub label: String, // display name (may contain \n)
    pub repo: String,  // e.g. dhaneshkk/tamserve-boxes, or "external"
    pub aliases: Vec<String>, // lower-case phrases matched in prose
}

#[derive(Debug, Clone, Default)]
pub struct Registry {
    pub parts: Vec<Participant>,
}

const KINDS: &[&str] = &[
    "actor", "participant", "boundary", "control", "database", "queue", "collections", "entity",
];

/// Built-in registry: the VisionGuard360 edge-to-evidence stack as it exists
/// under github.com/dhaneshkk. Edit or override with `--registry FILE`.
pub const BUILTIN: &str = r#"
# kind        id          "label"                                   repo                          aliases (| separated, lower-case)
actor         Operator    "HSE Operator"                            external                      operator|hse operator|hse officer|supervisor
participant   Editor      "iogp-editor\n(test1_logpeditor)"         dhaneshkk/test1_logpeditor    iogp-editor|rule editor|editor|rule studio
participant   Ape         "ape-rs on Scryer\n(scryer-prolog)"       dhaneshkk/scryer-prolog       ape-rs|ape|scryer|controlled-english parser|ace parser
boundary      Camera      "IP Camera\n(onvif-rs)"                   dhaneshkk/onvif-rs            camera|onvif client|onvif|ip camera
control       Guard       "camera_guard\n(test_clifford)"           dhaneshkk/test_clifford       camera guard|camera_guard|clifford|test_clifford
participant   Detector    "tamserve-boxes\nYOLOX-Nano CPU"          dhaneshkk/tamserve-boxes      detector|tamserve-boxes|yolox|object detector
participant   Hand        "UHD / hand detector"                     dhaneshkk/UHD                 uhd|hand detector|human detector
participant   Ppc         "PPC\nphone-possession"                   dhaneshkk/PPC                 ppc|phone classifier|phone-possession classifier
participant   Cascade     "muti-modal\nneuro-symbolic cascade"      dhaneshkk/muti-modal          cascade|muti-modal|fusion|neuro-symbolic cascade
control       Rules       "iogp-runtime"                            dhaneshkk/test1_logpeditor    iogp-runtime|rule engine|rules engine
queue         Broker      "rumqttd\n(PQ-TLS MQTT)"                  dhaneshkk/rumqtt              broker|mqtt broker|rumqtt|rumqttd|mqtt
participant   Bridge      "modbus-mqtt-bridge"                      dhaneshkk/modbus-mqtt-bridge  modbus bridge|modbus-mqtt-bridge|bridge
entity        Panel       "Fire & Gas / ESD panel"                  external                      f&g panel|fire and gas panel|esd panel|panel|plc
database      Ledger      "Vesdb\n(test1_vesdb)"                    dhaneshkk/test1_vesdb         vesdb|ledger|evidence ledger|audit log|evidence store
participant   Twin        "dtw digital twin\n(test_digitaltwin)"    dhaneshkk/test_digitaltwin    digital twin|dtw|twin
participant   Vector      "zvec on-site search"                     dhaneshkk/zvec                zvec|vector search|on-site search
participant   Graph       "NeuG site graph"                         dhaneshkk/neug                neug|site graph|graph db
"#;

impl Registry {
    pub fn builtin() -> Self {
        Self::parse(BUILTIN).expect("builtin registry is valid")
    }

    /// Line format: `kind id "label" repo alias|alias|...`
    pub fn parse(src: &str) -> Result<Self, String> {
        let mut parts = Vec::new();
        for (n, raw) in src.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let err = |m: &str| format!("registry line {}: {m}: {line}", n + 1);
            let (kind, rest) = split_word(line).ok_or_else(|| err("missing kind"))?;
            if !KINDS.contains(&kind) {
                return Err(err("unknown kind"));
            }
            let (id, rest) = split_word(rest).ok_or_else(|| err("missing id"))?;
            if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                return Err(err("id must be [A-Za-z0-9_]"));
            }
            let rest = rest.trim_start();
            let rest = rest.strip_prefix('"').ok_or_else(|| err("label must be quoted"))?;
            let close = rest.find('"').ok_or_else(|| err("unterminated label"))?;
            let label = rest[..close].to_string();
            let (repo, rest) = split_word(&rest[close + 1..]).ok_or_else(|| err("missing repo"))?;
            let aliases: Vec<String> = rest
                .trim()
                .split('|')
                .map(|a| a.trim().to_lowercase())
                .filter(|a| !a.is_empty())
                .collect();
            if aliases.is_empty() {
                return Err(err("at least one alias required"));
            }
            parts.push(Participant {
                kind: kind.into(),
                id: id.into(),
                label,
                repo: repo.into(),
                aliases,
            });
        }
        // ids unique; aliases unique across participants
        let mut seen = std::collections::HashMap::new();
        for p in &parts {
            for a in std::iter::once(&p.id.to_lowercase()).chain(p.aliases.iter()) {
                if let Some(other) = seen.insert(a.clone(), p.id.clone()) {
                    if other != p.id {
                        return Err(format!("alias '{a}' used by both {other} and {}", p.id));
                    }
                }
            }
        }
        Ok(Registry { parts })
    }

    pub fn get(&self, id: &str) -> Option<&Participant> {
        self.parts.iter().find(|p| p.id == id)
    }

    /// Find participant mentions in `text`, left to right, non-overlapping,
    /// longest alias wins, whole-word match. Returns (start, end, id).
    pub fn mentions(&self, text: &str) -> Vec<(usize, usize, String)> {
        let lower = text.to_lowercase();
        // (alias, id), longest first
        let mut pats: Vec<(String, &str)> = Vec::new();
        for p in &self.parts {
            pats.push((p.id.to_lowercase(), &p.id));
            for a in &p.aliases {
                pats.push((a.clone(), &p.id));
            }
        }
        pats.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        let bytes = lower.as_bytes();
        let mut out: Vec<(usize, usize, String)> = Vec::new();
        let mut i = 0;
        while i < bytes.len() {
            let at_word_start = i == 0 || !is_word(bytes[i - 1]);
            let mut hit = None;
            if at_word_start {
                for (a, id) in &pats {
                    if lower[i..].starts_with(a.as_str()) {
                        let e = i + a.len();
                        if e == bytes.len() || !is_word(bytes[e]) {
                            hit = Some((i, e, id.to_string()));
                            break;
                        }
                    }
                }
            }
            match hit {
                Some(h) => {
                    i = h.1;
                    out.push(h);
                }
                None => {
                    // advance one char (utf-8 safe)
                    i += lower[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                }
            }
        }
        out
    }
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn split_word(s: &str) -> Option<(&str, &str)> {
    let s = s.trim_start();
    if s.is_empty() {
        return None;
    }
    match s.find(char::is_whitespace) {
        Some(i) => Some((&s[..i], &s[i..])),
        None => Some((s, "")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builtin_loads_and_matches_longest() {
        let r = Registry::builtin();
        let m = r.mentions("The camera guard alerts the HSE Operator via the MQTT broker.");
        let ids: Vec<_> = m.iter().map(|x| x.2.as_str()).collect();
        assert_eq!(ids, ["Guard", "Operator", "Broker"]);
    }
    #[test]
    fn whole_words_only() {
        let r = Registry::builtin();
        assert!(r.mentions("cameraman twinkle").is_empty());
    }
    #[test]
    fn rejects_duplicate_alias() {
        let src = "actor A \"a\" external x\nactor B \"b\" external x";
        assert!(Registry::parse(src).is_err());
    }
}
