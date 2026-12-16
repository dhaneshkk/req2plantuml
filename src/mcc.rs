//! Multiclass Matthews Correlation Coefficient (Gorodkin's R_K) over the
//! statement classifier, plus one-vs-rest binary MCC per class.
//!
//! Gold file: TSV, `kind<TAB>requirement line`, kind in Kind::name().

use crate::parse::{classify, split_id, Kind};
use crate::registry::Registry;

pub struct Report {
    pub n: usize,
    pub mcc: f64,
    pub per_class: Vec<(Kind, usize, f64)>,
    pub misses: Vec<(usize, Kind, String, String)>, // line, gold, predicted, text
}

/// R_K = (c*s - Σ p_k t_k) / sqrt((s² - Σ p_k²)(s² - Σ t_k²))
pub fn mcc_multiclass(pairs: &[(usize, usize)], k: usize) -> f64 {
    let mut cm = vec![vec![0f64; k]; k];
    for &(g, p) in pairs {
        cm[g][p] += 1.0;
    }
    let s: f64 = pairs.len() as f64;
    let c: f64 = (0..k).map(|i| cm[i][i]).sum();
    let t: Vec<f64> = (0..k).map(|i| cm[i].iter().sum()).collect();
    let p: Vec<f64> = (0..k).map(|j| (0..k).map(|i| cm[i][j]).sum()).collect();
    let pt: f64 = (0..k).map(|i| p[i] * t[i]).sum();
    let pp: f64 = p.iter().map(|x| x * x).sum();
    let tt: f64 = t.iter().map(|x| x * x).sum();
    let den = ((s * s - pp) * (s * s - tt)).sqrt();
    if den == 0.0 { 0.0 } else { (c * s - pt) / den }
}

pub fn mcc_binary(tp: f64, tn: f64, fp: f64, fn_: f64) -> f64 {
    let den = ((tp + fp) * (tp + fn_) * (tn + fp) * (tn + fn_)).sqrt();
    if den == 0.0 { 0.0 } else { (tp * tn - fp * fn_) / den }
}

pub fn evaluate(gold: &str, reg: &Registry) -> Result<Report, String> {
    evaluate_with(gold, &mut |body| classify(body, reg))
}

/// Same report with any line classifier (e.g. rule parser + second reader).
pub fn evaluate_with(gold: &str, predict: &mut dyn FnMut(&str) -> Result<Kind, String>) -> Result<Report, String> {
    // class index K = Kind::ALL.len() is reserved for "parse error"
    let k = Kind::ALL.len() + 1;
    let idx = |kd: Kind| Kind::ALL.iter().position(|x| *x == kd).unwrap();
    let mut pairs = Vec::new();
    let mut misses = Vec::new();
    for (n, raw) in gold.lines().enumerate() {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let (g, text) = line.split_once('\t').ok_or(format!("gold line {}: need kind<TAB>text", n + 1))?;
        let gk = Kind::from_name(g.trim()).ok_or(format!("gold line {}: unknown kind {g}", n + 1))?;
        let (_, body) = split_id(text.trim());
        let (pi, pname) = match predict(body) {
            Ok(pk) => (idx(pk), pk.name().to_string()),
            Err(_) => (k - 1, "error".to_string()),
        };
        if pi != idx(gk) {
            misses.push((n + 1, gk, pname, text.trim().to_string()));
        }
        pairs.push((idx(gk), pi));
    }
    if pairs.is_empty() {
        return Err("empty gold set".into());
    }
    let per_class = Kind::ALL
        .iter()
        .map(|&kd| {
            let i = idx(kd);
            let (mut tp, mut tn, mut fp, mut fn_) = (0., 0., 0., 0.);
            let mut support = 0;
            for &(g, p) in &pairs {
                if g == i { support += 1; }
                match (g == i, p == i) {
                    (true, true) => tp += 1.,
                    (false, false) => tn += 1.,
                    (false, true) => fp += 1.,
                    (true, false) => fn_ += 1.,
                }
            }
            (kd, support, mcc_binary(tp, tn, fp, fn_))
        })
        .collect();
    Ok(Report { n: pairs.len(), mcc: mcc_multiclass(&pairs, k), per_class, misses })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn perfect_and_inverted() {
        assert!((mcc_multiclass(&[(0, 0), (1, 1), (2, 2)], 3) - 1.0).abs() < 1e-12);
        assert!((mcc_binary(0., 0., 5., 5.) + 1.0).abs() < 1e-12);
        // binary case of R_K equals binary MCC
        let pairs = [(1, 1), (1, 1), (1, 0), (0, 0), (0, 0), (0, 1), (0, 0)];
        let b = mcc_binary(2., 3., 1., 1.);
        assert!((mcc_multiclass(&pairs, 2) - b).abs() < 1e-12);
    }
}
