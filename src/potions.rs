//! Auto pop: use picked potions from the Inventory when a picked biome starts.
use crate::game;
use crate::util::{Halt, Say, R};

pub const POTIONS: [&str; 24] = [
    "Heavenly Potion", "Oblivion Potion", "Godlike Potion", "Transcendent Potion", "Godly Potion", "Potion of Bound",
    "Warp Potion", "Jewelry Potion", "Zombie Potion", "Rage Potion", "Diver Potion", "Fortune Potion I", "Fortune Potion II",
    "Fortune Potion III", "Haste Potion I", "Haste Potion II", "Haste Potion III", "Lucky Potion", "Speed Potion",
    "Red Moon Potion I", "Red Moon Potion II", "Potion of the Dune", "Pump King's Blood", "Tear of the Goddess",
];
const TIERS: [(&str, [f64; 3]); 6] = [
    ("Fortune Potion I", [105.0, 255.0, 122.0]),
    ("Fortune Potion II", [52.0, 142.0, 64.0]),
    ("Fortune Potion III", [44.0, 101.0, 29.0]),
    ("Haste Potion I", [128.0, 187.0, 219.0]),
    ("Haste Potion II", [4.0, 175.0, 236.0]),
    ("Haste Potion III", [9.0, 137.0, 207.0]),
];
const GAP_S: f64 = 0.15;
pub const MAX_USES: u32 = 300;

/// None if the name colour fits `name`, else the tier it looks like (or "unreadable").
fn looks_like(slot: usize, name: &str) -> Option<&'static str> {
    TIERS.iter().find(|t| t.0 == name)?;
    let Some(rgb) = game::name_rgb(slot) else { return Some("unreadable") };
    let family = |n: &str| n.rsplit_once(' ').map(|p| p.0.to_string());
    let off = |t: &[f64; 3]| (0..3).map(|i| (rgb[i] - t[i]).powi(2)).sum::<f64>();
    let best = TIERS.iter().filter(|t| family(t.0) == family(name)).min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)))?;
    (best.0 != name).then_some(best.0)
}

/// Use up to `want` of potion `name` in as few Uses as the game takes; returns how many were used.
pub fn use_potion(name: &str, want: u32, halt: Halt, say: Say) -> R<u32> {
    if game::take_foreground(5).is_none() || !game::open_by_click("inventory", halt) {
        say(&format!("ERROR inventory_open_failed potion=\"{name}\""));
        return Ok(0);
    }
    if halt() || !game::press_point("items", 0.3) {
        return Ok(0);
    }
    let term = name.to_lowercase();
    let mut slot = None;
    for go in 1..=3 {
        slot = game::search_item(&term, say, halt)?;
        let Some(other) = slot.and_then(|s| looks_like(s, name)) else { break };
        say(&format!("WARN potion_tier_mismatch potion=\"{name}\" seen=\"{other}\" attempt={go}/3"));
        slot = None;
    }
    let Some(slot) = slot else {
        if !halt() {
            say(&format!("potion_not_found potion=\"{name}\""));
        }
        return Ok(0);
    };
    if game::searched().as_deref() != Some(&term) {
        return Ok(0); // Use only ever spends what was searched
    }
    let n = want.min(MAX_USES);
    let (mut used, mut chunk, mut ours) = (0, n, false);
    while used < n && chunk > 0 && !halt() {
        // all at once; a refused amount is halved
        chunk = chunk.min(n - used);
        if game::use_slot(slot, say, 0.3, halt, ours, chunk)? {
            used += chunk;
            game::paced(GAP_S);
        } else if chunk > 1 && !halt() && game::use_lit() {
            chunk /= 2; // refused, still picked
        } else {
            break; // none left, or Use won't take
        }
        ours = true;
    }
    say(&format!("potion_used potion=\"{name}\" n={used} asked={n}"));
    Ok(used)
}
