//! Walks from spawn after the Collection camera squaring: Stella's cauldron, Stella, Fischl, Memory Match.
use crate::fishing::{Move, Route};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// To the cauldron: holds on the bridge; Space held up the tall grass steps.
const ROUTE: [(f64, bool, &str); 34] = [
    (0.0, true, "s"), (0.0, true, "a"), (3.0, false, "a"), (5.65, false, "s"), (5.7, true, "d"), (6.5, false, "d"),
    (6.55, true, "a"), (7.15, false, "a"), (7.2, true, "w"), (7.27, false, "w"), (7.32, true, " "), (7.32, true, "s"),
    (7.37, false, " "), (14.27, false, "s"), (14.32, true, "a"), (15.92, false, "a"), (15.97, true, "s"),
    (17.37, true, "a"), (17.45, false, "a"), (20.05, false, "s"), (20.1, true, "a"), (20.25, false, "a"),
    (20.4, true, "d"), (20.5, false, "d"), (20.55, true, " "), (20.55, true, "a"), (21.95, false, " "),
    (24.35, false, "a"), (24.4, true, "s"), (26.4, false, "s"), (27.4, true, "a"), (29.0, false, "a"),
    (29.05, true, "f"), (29.08, false, "f"),
];
/// Abyssal Hunter + VIP walks faster: the same way, retimed.
const ABYSSAL: [(f64, bool, &str); 32] = [
    (0.0, true, "s"), (0.0, true, "a"), (2.0, false, "a"), (3.767, true, "d"), (3.767, false, "s"), (4.3, false, "d"),
    (4.334, true, "a"), (4.734, false, "a"), (4.8, true, " "), (4.883, false, " "), (4.9, true, "s"),
    (9.467, true, "a"), (9.483, false, "s"), (10.533, true, "s"), (10.583, false, "a"), (11.416, true, "a"),
    (11.469, false, "a"), (12.736, true, "a"), (13.153, false, "s"), (13.286, false, "a"), (13.486, true, " "),
    (13.533, true, "d"), (13.586, true, "a"), (13.603, false, "d"), (14.269, false, " "), (16.153, true, "s"),
    (16.169, false, "a"), (17.436, false, "s"), (19.1, true, "a"), (20.167, false, "a"), (20.2, true, "f"),
    (20.22, false, "f"),
];
/// The cave walk ends against the cauldron; Stella is a step back and west of it.
const STELLA: [(f64, bool, &str); 36] = [
    (0.0, true, "s"), (0.0, true, "a"), (3.0, false, "a"), (5.65, false, "s"), (5.7, true, "d"), (6.5, false, "d"),
    (6.55, true, "a"), (7.15, false, "a"), (7.2, true, "w"), (7.27, false, "w"), (7.32, true, " "), (7.32, true, "s"),
    (7.37, false, " "), (14.27, false, "s"), (14.32, true, "a"), (15.92, false, "a"), (15.97, true, "s"),
    (17.37, true, "a"), (17.45, false, "a"), (20.05, false, "s"), (20.1, true, "a"), (20.25, false, "a"),
    (20.4, true, "d"), (20.5, false, "d"), (20.55, true, " "), (20.55, true, "a"), (21.95, false, " "),
    (24.35, false, "a"), (24.4, true, "s"), (26.4, false, "s"), (27.4, true, "a"), (29.0, false, "a"),
    (29.1, true, "d"), (29.25, false, "d"), (29.35, true, "w"), (29.65, false, "w"),
];
/// Fischl (the daily shop): ends on his far side, in front of the camera.
const FISCHL: [(f64, bool, &str); 22] = [
    (0.0, true, "s"), (0.0, true, "a"), (3.0, false, "a"), (5.65, false, "s"), (5.7, true, "d"), (6.5, false, "d"),
    (6.55, true, "a"), (7.15, false, "a"), (7.2, true, "w"), (7.27, false, "w"), (7.32, true, " "), (7.32, true, "s"),
    (7.37, false, " "), (14.27, false, "s"), (14.32, true, "d"), (16.32, false, "d"), (16.37, true, "s"),
    (17.22, false, "s"), (17.27, true, "d"), (17.92, false, "d"), (17.97, true, "w"), (18.12, false, "w"),
];
/// Memory Match stand.
const MEMORY: [(f64, bool, &str); 10] = [
    (0.0, true, "w"), (0.8, true, "a"), (9.0, false, "a"), (9.0, false, "w"), (9.2, true, "s"), (9.35, false, "s"),
    (9.45, true, "d"), (12.0, false, "d"), (12.1, true, "w"), (12.9, false, "w"),
];
/// The same without VIP.
const MEMORY_FREE: [(f64, bool, &str); 10] = [
    (0.0, true, "w"), (1.4, true, "a"), (9.0, false, "a"), (9.0, false, "w"), (9.2, true, "s"), (9.35, false, "s"),
    (9.45, true, "d"), (12.64, false, "d"), (12.74, true, "w"), (13.54, false, "w"),
];

fn made(r: &[(f64, bool, &str)], k: f64) -> Route {
    r.iter().map(|(t, down, key)| Move { t: (t * k * 1e4).round() / 1e4, down: *down, key: key.to_string() }).collect()
}

static ALL: LazyLock<BTreeMap<&'static str, Route>> = LazyLock::new(|| {
    // no VIP walks 1.25x as long
    BTreeMap::from([
        ("cauldron", made(&ROUTE, 1.0)),
        ("cauldron_free", made(&ROUTE, 1.25)),
        ("cauldron_abyssal", made(&ABYSSAL, 1.0)),
        ("stella", made(&STELLA, 1.0)),
        ("stella_free", made(&STELLA, 1.25)),
        ("fischl", made(&FISCHL, 1.0)),
        ("fischl_free", made(&FISCHL, 1.25)),
        ("memory", made(&MEMORY, 1.0)),
        ("memory_free", made(&MEMORY_FREE, 1.0)),
    ])
});

/// A walk by name; the "_free" one without VIP.
pub fn walk(name: &str, vip: bool) -> &'static Route {
    let key = if vip { name.to_string() } else { format!("{name}_free") };
    ALL.get(key.as_str()).unwrap_or(&ALL["cauldron"])
}
pub fn abyssal() -> &'static Route {
    &ALL["cauldron_abyssal"]
}
