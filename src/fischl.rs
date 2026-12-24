//! Fischl's daily shop: open it, look at every card the player can buy, buy all but the skipped ones.
use crate::game::{self, nap};
use crate::util::{sleep, Halt, Say, R};
use crate::{merchant, ocr, points};

/// Everything his shop can sell.
pub const ITEMS: [&str; 30] = [
    "Lucky Potion", "Lucky Potion L", "Lucky Potion XL", "Fortune Potion I", "Fortune Potion II", "Fortune Potion III",
    "Speed Potion", "Speed Potion L", "Speed Potion XL", "Haste Potion I", "Haste Potion II", "Haste Potion III", "Mixed Potion",
    "Rage Potion", "Diver Potion", "Jewelry Potion", "Zombie Potion", "Godly Potion (Zeus)", "Godly Potion (Hades)",
    "Godly Potion (Poseidon)", "Potion of Bound", "Heavenly Potion", "Godlike Potion", "Oblivion Potion", "Strange Potion I",
    "Strange Potion II", "Warp Potion", "Stella's Candle", "Portable Device", "Rune of Eclipse",
];
const REVEAL_S: f64 = 1.5; // a hidden card flips open
const BUY_S: f64 = 2.0; // the shop answers a buy

/// The card's empty left edge: a hidden card flips open there, an open one ignores it.
fn card_spot(i: usize) -> Option<(i32, i32)> {
    let b = points::get(&format!("dailyShopCard[{i}]"))?;
    let at = |o: i32, n: i32, f: f64| (o as f64 + f * n as f64).round() as i32;
    Some((at(b.0, b.2 - b.0, 0.06), at(b.1, b.3 - b.1, 0.45)))
}

/// The card's name as read, without its "[x15]" count.
fn read_card(i: usize) -> String {
    let text = points::grab(&format!("dailyShopCardName[{i}]")).map_or(String::new(), |g| ocr::text(&g.zoom(2).pad_edge(16)));
    re!(r"\s*\[.*$").replace(&text, "").trim().to_string()
}

/// The entry of `names` the card shows; look-alikes ("Lucky Potion L" for "Lucky Potion") don't count.
fn listed<'a>(seen: &str, names: &[&'a str]) -> Option<String> {
    if seen.is_empty() || names.is_empty() {
        return None;
    }
    let mut all: Vec<&'a str> = names.to_vec();
    for n in ITEMS.iter().copied().chain(merchant::known()) {
        if !names.contains(&n) {
            all.push(n);
        }
    }
    merchant::identify(seen, &all).filter(|i| names.contains(i)).map(String::from)
}

/// Seconds until the shop changes, from its HH:MM:SS timer, or None.
fn restock_left() -> Option<f64> {
    let t = ocr::lines(&points::grab("dailyShopTimer")?).concat().replace(['o', 'O'], "0");
    let m = re!(r"(\d{1,2})\D*(\d{2})\D*(\d{2})").captures(&t)?;
    let n = |i: usize| m[i].parse::<f64>().unwrap_or(0.0);
    Some(n(1) * 3600.0 + n(2) * 60.0 + n(3))
}

fn shop_up() -> bool {
    points::grab("dailyShopTitle").map_or(false, |g| ocr::text(&g).to_lowercase().contains("daily"))
}

/// (page, card) pairs to look at: pages 1-2 are free, page 3 is VIP on the left and VIP+ on the other two.
/// A locked card is never clicked (its lock opens a Robux prompt).
fn cards(vip: bool, vip_plus: bool) -> Vec<(u32, usize)> {
    let mut out = vec![(1, 1), (1, 2), (1, 3), (2, 1), (2, 2), (2, 3)];
    if vip {
        out.push((3, 1));
    }
    if vip_plus {
        out.extend([(3, 2), (3, 3)]);
    }
    out
}

/// Standing by Fischl: buy every card but the `skip` ones, with Points for the `pay_points` ones and Coins for the rest.
/// (names bought, seconds till it changes), or None if it never opened.
pub fn shop(
    skip: &[String], pay_points: &[String], halt: Halt, say: Say, vip: bool, vip_plus: bool,
) -> R<Option<(Vec<String>, Option<f64>)>> {
    if !merchant::open_shop(halt, say)? && !shop_up() {
        say("WARN daily_shop_open_failed");
        return Ok(None);
    }
    if !nap(1.0, halt) || !shop_up() {
        say("WARN daily_shop_not_seen");
        points::leave_dialogue(true);
        return Ok(None);
    }
    let _end = crate::util::Defer(|| {
        points::click("dailyShopCloseButton", 0.5);
        points::leave_dialogue(true);
    });
    let (skip, pay_points): (Vec<&str>, Vec<&str>) =
        (skip.iter().map(String::as_str).collect(), pay_points.iter().map(String::as_str).collect());
    let all: Vec<&str> = ITEMS.iter().copied().chain(merchant::known()).collect();
    let (mut bought, left, mut on) = (Vec::new(), restock_left(), 1);
    say(&format!("daily_shop_restock_s={}", left.map_or("None".into(), |l| l.to_string())));
    for (page, i) in cards(vip, vip_plus) {
        while on < page {
            points::click("dailyShopNextPage", 1.0);
            on += 1;
        }
        let Some(at) = card_spot(i).filter(|_| !halt()) else { return Ok(Some((bought, left))) };
        merchant::press(at, game::LIMIT.get());
        sleep(REVEAL_S);
        let seen = read_card(i);
        let buy = !seen.is_empty() && listed(&seen, &skip).is_none(); // an unread card is never bought
        let pay = if listed(&seen, &pay_points).is_some() { "Points" } else { "Coins" };
        say(&format!("daily_shop_card page={page} card={i} read=\"{}\" buy={buy} pay={pay}", seen.replace('"', "'")));
        if buy && points::click(&format!("dailyShopCard{pay}[{i}]"), BUY_S) {
            bought.push(listed(&seen, &all).unwrap_or(seen)); // its name, not the misread
        }
    }
    Ok(Some((bought, left)))
}
