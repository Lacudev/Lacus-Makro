//! Python's difflib.SequenceMatcher (autojunk off): the cutoffs in this program were tuned against it.
use std::collections::HashMap;

/// 2 * matches / total length.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    ratio_c(&a, &b)
}

pub fn ratio_c(a: &[char], b: &[char]) -> f64 {
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    let mut at: HashMap<char, Vec<usize>> = HashMap::new();
    for (i, c) in b.iter().enumerate() {
        at.entry(*c).or_default().push(i);
    }
    let mut hits = 0;
    let mut todo = vec![(0, a.len(), 0, b.len())];
    while let Some((alo, ahi, blo, bhi)) = todo.pop() {
        let (i, j, k) = longest(a, &at, alo, ahi, blo, bhi);
        if k > 0 {
            hits += k;
            if alo < i && blo < j {
                todo.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                todo.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    2.0 * hits as f64 / total as f64
}

fn longest(a: &[char], at: &HashMap<char, Vec<usize>>, alo: usize, ahi: usize, blo: usize, bhi: usize) -> (usize, usize, usize) {
    let (mut bi, mut bj, mut bk) = (alo, blo, 0);
    let mut len: HashMap<usize, usize> = HashMap::new();
    for i in alo..ahi {
        let mut next = HashMap::new();
        if let Some(js) = at.get(&a[i]) {
            for &j in js {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let k = if j > 0 { len.get(&(j - 1)).copied().unwrap_or(0) } else { 0 } + 1;
                next.insert(j, k);
                if k > bk {
                    (bi, bj, bk) = (i + 1 - k, j + 1 - k, k);
                }
            }
        }
        len = next;
    }
    (bi, bj, bk)
}

/// The closest of `options` at `cutoff` or better.
pub fn closest<'a, S: AsRef<str>>(word: &str, options: &'a [S], cutoff: f64) -> Option<&'a str> {
    let mut best: Option<(&str, f64)> = None;
    for o in options {
        let r = ratio(o.as_ref(), word);
        // ties: get_close_matches keeps the largest string
        if r >= cutoff && best.map_or(true, |(s, v)| r > v || (r == v && o.as_ref() > s)) {
            best = Some((o.as_ref(), r));
        }
    }
    best.map(|b| b.0)
}
