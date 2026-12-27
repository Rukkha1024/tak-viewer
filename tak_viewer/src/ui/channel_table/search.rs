//! Finds a muscle from typed letters.
use crate::model::activity::targets::{Muscle, ALL};

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty())
}

/// Every typed word begins a word of the muscle's name or group. No initials and no letters from inside a
/// word: a short name like `EST` finds nothing instead of a wrong muscle. The best hits come first.
pub fn find(text: &str) -> Vec<&'static Muscle> {
    let text = text.to_lowercase();
    let typed: Vec<_> = words(&text).collect();
    let mut hits: Vec<_> = ALL.iter().filter_map(|m| {
        let name = m.name.to_lowercase();
        let rest = format!("{} {}", m.group, m.also).to_lowercase();
        let in_name = |w: &str| words(&name).any(|n| n.starts_with(w));
        if !typed.iter().all(|w| in_name(w) || words(&rest).any(|n| n.starts_with(w))) { return None; }
        let rank = match typed.first() {
            Some(w) if !name.starts_with(w) => 1 + u8::from(!typed.iter().all(|w| in_name(w))),
            _ => 0,
        };
        Some((rank, m))
    }).collect();
    hits.sort_by_key(|(rank, _)| *rank);
    hits.into_iter().map(|(_, m)| m).collect()
}

/// Whether Enter may take the first hit. Two letters are more often a short name (`PL`, `ST`) than the start
/// of a word, and the row's own short name never decides its muscle.
pub fn clear_enough(text: &str, short_name: &str) -> bool {
    let plain = |s: &str| words(&s.to_lowercase()).collect::<String>();
    let typed = plain(text);
    typed.chars().count() >= 3 && typed != plain(short_name)
}
