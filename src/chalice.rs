//! Auto Chalice: offer each biome's item at the Grail once; every new biome joins the boost and the hour starts again.
use crate::util::now;
use serde_json::Value;

pub const HOUR: f64 = 3600.0;
/// biome (as the logs name it), item offered, luck %, roll speed %
pub const BOOST: [(&str, &str, f64, f64); 9] = [
    ("WINDY", "Wind Essence", 2.0, 1.0), ("SNOWY", "Icicle", 2.0, 1.0), ("RAINY", "Rainy Bottle", 2.0, 1.0),
    ("SAND STORM", "Hour Glass", 3.0, 1.5), ("HELL", "Eternal Flame", 5.0, 2.5), ("STARFALL", "Piece of Star", 5.0, 2.5),
    ("HEAVEN", "Feather Vial", 5.0, 2.5), ("CORRUPTION", "Curruptaine", 10.0, 5.0), ("NULL", "NULL", 10.0, 5.0),
];

/// "(Event) Sand Storm" or "sandstorm" as "SAND STORM"; None if not a boost biome.
pub fn key(name: &str) -> Option<&'static str> {
    let n: String = name.to_uppercase().replace("(EVENT)", "").split_whitespace().collect();
    BOOST.iter().map(|b| b.0).find(|b| b.replace(' ', "") == n)
}

/// The biomes in the boost and when it runs out (wall clock, so a restart keeps it).
#[derive(Default, Clone)]
pub struct Boost {
    active: Vec<&'static str>,
    pub until: f64,
}

impl Boost {
    pub fn from_cfg() -> Boost {
        let c = crate::cfg::load();
        Boost {
            active: crate::cfg::names(c.get("chalice_active")).iter().filter_map(|n| BOOST.iter().find(|b| b.0 == n)).map(|b| b.0).collect(),
            until: c.get("chalice_until").and_then(Value::as_f64).unwrap_or(0.0),
        }
    }
    pub fn live(&mut self) -> &[&'static str] {
        if now() >= self.until {
            self.active.clear();
        }
        &self.active
    }
    /// A picked boost biome that isn't in the boost yet.
    pub fn due(&mut self, biome: &str, picked: &[String]) -> bool {
        !biome.is_empty() && picked.iter().any(|p| p == biome) && !self.live().contains(&biome)
    }
    pub fn offered(&mut self, biome: &'static str) {
        if !self.live().contains(&biome) {
            self.active.push(biome);
        }
        self.until = now() + HOUR;
    }
    pub fn left(&mut self) -> f64 {
        if self.live().is_empty() { 0.0 } else { (self.until - now()).max(0.0).floor() }
    }
    fn sum(&mut self, f: fn(&(&str, &str, f64, f64)) -> f64) -> f64 {
        self.live().iter().filter_map(|b| BOOST.iter().find(|x| x.0 == *b)).map(f).sum()
    }
    pub fn luck(&mut self) -> f64 {
        self.sum(|b| b.2)
    }
    pub fn speed(&mut self) -> f64 {
        self.sum(|b| b.3)
    }
    pub fn save(&self) {
        let _ = crate::cfg::save(serde_json::json!({"chalice_active": self.active, "chalice_until": self.until}));
    }
}
