//! Screen reads put right: each read word that is a known word's look-alike ("Roiny" as "Rainy"), two known words read as
//! one, and long words with the last letter cut off. Short words, plurals and words with digits are left as read.
use crate::game::fold;
use crate::{chalice, clipper, crafter, merchant, potions, questboard, selector, stats};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const UI: [&str; 63] = [
    "Purchase", "Confirm", "Sell", "All", "Claim", "Rewards", "Accept", "Dismiss", "Offer", "required", "Inventory", "Quests",
    "Quest", "Collection", "Exit", "Open", "Shop", "Buy", "Amount", "Search", "Equip", "Unequip", "Close", "Auto", "Craft",
    "Cauldron", "Biome", "Selector", "Fishing", "Catch", "Daily", "Skip", "Click", "Leave", "Teleport", "Merchant", "Lucky",
    "Points", "Aura", "Storage", "Items", "Potions", "Hour", "Glass", "Essence", "Bottle", "Eternal", "Feather", "Grail",
    "Resonance", "Breakthrough", "Delivery", "Player", "Hunt", "Meditation", "Fisher", "Angler", "Hunter", "Legendary",
    "Uncommon", "Common", "Rare", "Epic",
];
const MORE: [&str; 3] = ["Mythic", "Exotic", "Divine"];
const LONG: usize = 6; // cut-off fixes only for reads this long
const SHORT: usize = 5; // look-alike swaps only for words this long (Roman numerals aside)

/// Folded word and the word; None for a fold two different words share.
static VOCAB: LazyLock<HashMap<String, Option<String>>> = LazyLock::new(|| {
    let mut names: Vec<String> = UI
        .iter()
        .chain(&MORE)
        .chain(&potions::POTIONS)
        .chain(&crafter::CRAFTABLE)
        .chain(&questboard::NAME_WORDS)
        .chain(&stats::MERCHANTS)
        .chain(&stats::ITEMS)
        .copied()
        .chain(merchant::known())
        .chain(questboard::NPCS.iter().map(|n| n.1))
        .chain(selector::DRIVES.iter().flat_map(|d| [d.0, d.1]))
        .chain(chalice::BOOST.iter().flat_map(|b| [b.0, b.1]))
        .chain(crate::biomes::COLOURS.iter().map(|b| b.0))
        .map(String::from)
        .collect();
    names.extend(clipper::names());
    let mut out: HashMap<String, Option<String>> = HashMap::new();
    for w in names.iter().flat_map(|n| re!(r"[^A-Za-z']+").split(n)).filter(|w| w.len() >= 2) {
        let f = fold(w);
        if f.is_empty() {
            continue;
        }
        let new = match out.get(&f) {
            Some(None) => None,
            Some(Some(old)) if !old.eq_ignore_ascii_case(w) => None,
            Some(Some(old)) if *w == w.to_uppercase() => Some(old.clone()), // same word in two cases: not the capitals
            _ => Some(w.to_string()),
        };
        out.insert(f, new);
    }
    out
});

static WORDS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

/// The known word in the read word's case: SELL stays shouty, sell stays small.
fn style(read: &str, word: &str) -> String {
    let upper = |s: &str| s == s.to_uppercase() && s != s.to_lowercase();
    let lower = |s: &str| s == s.to_lowercase() && s != s.to_uppercase();
    if upper(read) && read.len() > 1 {
        return word.to_uppercase();
    }
    if lower(read) {
        return word.to_lowercase();
    }
    if upper(&read[..1]) {
        if upper(word) && word.len() > 3 {
            return word[..1].to_uppercase() + &word[1..].to_lowercase();
        }
        if lower(word) {
            return word[..1].to_uppercase() + &word[1..];
        }
    }
    word.to_string()
}

fn word(w: &str) -> String {
    let core = w.trim_matches(|c| ".,!?:;\"()[]".contains(c));
    if core.len() < 2 || !re!(r"^[A-Za-z']+$").is_match(core) {
        return w.to_string(); // digits, Shift+S, -ON: as read
    }
    let (v, f) = (&*VOCAB, fold(core));
    let get = |k: &str| v.get(k).and_then(Option::as_deref);
    let mut fix = get(&f).filter(|x| f.len() >= SHORT || re!(r"^[IVX]+$").is_match(x)).map(String::from); // an/on: too short
    if fix.is_none() && f.len() >= 6 {
        // two known words run together
        fix = (3..f.len() - 2).find_map(|i| Some(format!("{} {}", get(&f[..i])?, get(&f[i..])?)));
    }
    if fix.is_none() && f.len() >= LONG {
        // last letter cut off: ENTROP, cauldro
        let ends: HashSet<&String> =
            v.iter().filter(|(k, _)| k.len() == f.len() + 1 && k.starts_with(&f)).filter_map(|(_, w)| w.as_ref()).collect();
        fix = if ends.len() == 1 { ends.into_iter().next().cloned() } else { None };
    }
    match fix {
        Some(x) if !x.eq_ignore_ascii_case(core) => w.replacen(core, &style(core, &x), 1),
        _ => w.to_string(),
    }
}

/// A read line with every word put right.
pub fn fix(text: &str) -> String {
    let one = |w: &str| {
        if let Some(got) = WORDS.lock().get(w) {
            return got.clone();
        }
        let got = word(w);
        let mut c = WORDS.lock();
        if c.len() > 4096 {
            c.clear();
        }
        c.insert(w.to_string(), got.clone());
        got
    };
    text.split(' ').map(one).collect::<Vec<_>>().join(" ")
}
