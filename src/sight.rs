//! The stored pictures of labels and buttons (assets/sight.json).
use crate::img::Gray;
use base64::Engine;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

pub struct Label {
    /// Letter coverage, 0 to 1, at font size REF.
    pub mask: Gray,
    pub adv: f64,
    pub chars: Vec<f64>,
}

/// A button picture: where the button sits in it, and the picture.
pub struct Pic {
    pub l: f64,
    pub t: f64,
    pub w: f64,
    pub h: f64,
    pub grey: Gray,
}

pub struct Sight {
    pub reference: f64,
    pub labels: HashMap<String, Label>,
    pub buttons: HashMap<String, Vec<Pic>>,
}

fn grey(v: &Value) -> Gray {
    let png = base64::engine::general_purpose::STANDARD.decode(v.as_str().unwrap_or("")).unwrap_or_default();
    Gray::from_png(&png).unwrap_or_default()
}

pub static SIGHT: LazyLock<Sight> = LazyLock::new(|| {
    let v: Value = serde_json::from_str(include_str!("../assets/sight.json")).unwrap_or_default();
    let n = |v: &Value| v.as_f64().unwrap_or(0.0);
    let rows = |k: &str| v[k].as_object().cloned().unwrap_or_default();
    Sight {
        reference: n(&v["ref"]),
        labels: rows("labels")
            .iter()
            .map(|(k, l)| {
                let chars = l["chars"].as_array().map(|a| a.iter().map(n).collect()).unwrap_or_default();
                (k.clone(), Label { mask: grey(&l["png"]).map(|v| v / 255.0), adv: n(&l["adv"]), chars })
            })
            .collect(),
        buttons: rows("buttons")
            .iter()
            .map(|(k, pics)| {
                let pics = pics.as_array().into_iter().flatten();
                (k.clone(), pics.map(|p| Pic { l: n(&p[0]), t: n(&p[1]), w: n(&p[2]), h: n(&p[3]), grey: grey(&p[4]) }).collect())
            })
            .collect(),
    }
});
