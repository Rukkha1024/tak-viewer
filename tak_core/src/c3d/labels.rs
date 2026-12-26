//! Names in a C3D file: which name a marker gets, and how the names fit the fields.
//! Rules: `docs/c3d-export.md#names`.

use std::collections::{HashMap, HashSet};

use super::NameSyntax;

/// Label fields have this width in Motive's files.
pub(super) const WIDTH: usize = 30;
/// The size of one array in a parameter is one byte.
pub(super) const LONGEST: usize = 255;
/// Labels in one parameter. More go on in LABELS2, LABELS3.
pub(super) const PER_LIST: usize = 255;
/// More than the head and the description of one list of labels take.
const LIST_HEAD: usize = 40;

/// A marker as it is called in the take.
pub(super) struct Name { pub own: String, pub asset: Option<String>, pub labeled: bool }

/// The names in the order of `markers`.
pub(super) fn written(markers: &[Name], syntax: NameSyntax) -> Vec<String> {
    let mut times: HashMap<&str, usize> = HashMap::new();
    for marker in markers { *times.entry(marker.own.trim_end()).or_default() += 1; }
    markers.iter().map(|marker| match (syntax, &marker.asset) {
        (NameSyntax::AssetColonMarker, Some(asset)) => format!("{asset}:{}", marker.own),
        (NameSyntax::AssetUnderscoreMarker, Some(asset)) => format!("{asset}_{}", marker.own),
        (NameSyntax::Unique, Some(asset)) if times[marker.own.trim_end()] > 1 => format!("{asset}_{}", marker.own),
        _ => marker.own.clone(),
    }).collect()
}

/// Names of at most `width` bytes, cut where a character ends. Where the cut makes two names
/// equal, the later one ends in `_2`, `_3`. With `all`, names that were equal before do too.
pub(super) fn distinct(names: Vec<String>, width: usize, all: bool) -> Vec<String> {
    let mut taken: HashSet<String> = names.iter().filter(|name| name.len() <= width).map(|name| name.trim_end().to_owned()).collect();
    let mut seen = HashSet::new();
    let mut last: HashMap<String, usize> = HashMap::new();
    names.into_iter().map(|name| {
        if name.len() <= width && (!all || seen.insert(name.trim_end().to_owned())) { return name; }
        let cut = |width: usize| name[..name.floor_char_boundary(width)].trim_end();
        let start = cut(width).to_owned();
        if name.len() > width && taken.insert(start.clone()) { return start; }
        let number = last.entry(start).or_insert(1);
        loop {
            *number += 1;
            let end = format!("_{number}");
            let tried = format!("{}{end}", cut(width.saturating_sub(end.len())));
            if taken.insert(tried.clone()) { return tried; }
        }
    }).collect()
}

/// Bytes that the labels take in the parameter section.
pub(super) fn size(names: usize, width: usize) -> usize { names * width + names.div_ceil(PER_LIST) * LIST_HEAD }

/// The names and their field width in at most `room` bytes. Fields are 30 wide, or as wide as
/// the longest name. When that does not fit: first no spare blanks, then `_0001` for the
/// unlabeled markers, then shorter names. Points after the last label have none.
pub(super) fn fit(mut names: Vec<String>, unlabeled: impl Fn(usize) -> bool, room: usize, all: bool) -> (Vec<String>, usize) {
    let longest = |names: &[String]| names.iter().map(String::len).max().unwrap_or(0).clamp(1, LONGEST);
    let count = names.len();
    let mut width = longest(&names).max(WIDTH);
    if size(count, width) > room { width = longest(&names); }
    if size(count, width) > room {
        let mut free = 0;
        for name in names.iter_mut().enumerate().filter(|(i, _)| unlabeled(*i)).map(|(_, name)| name) {
            free += 1;
            *name = format!("_{free:04}");
        }
        width = longest(&names);
    }
    if size(count, width) > room { width = width.min((room.saturating_sub(size(count, 0)) / count).max(8)); }
    names = distinct(names, width, all);
    names.truncate((0..=count).rev().find(|&kept| size(kept, width) <= room).unwrap_or(0));
    (names, width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(own: &str, asset: Option<&str>) -> Name { Name { own: own.into(), asset: asset.map(str::to_owned), labeled: asset.is_some() } }
    fn owned(names: &[&str]) -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() }

    #[test]
    fn only_a_name_that_comes_twice_gets_its_asset() {
        let mut markers = vec![marker("LASI", Some("A")), marker("LASI", Some("B")), marker("C7", Some("A")), marker("Unlabeled 7", None)];
        assert_eq!(written(&markers, NameSyntax::Unique), ["A_LASI", "B_LASI", "C7", "Unlabeled 7"]);
        assert_eq!(written(&markers, NameSyntax::Marker), ["LASI", "LASI", "C7", "Unlabeled 7"]);
        assert_eq!(written(&markers, NameSyntax::AssetColonMarker), ["A:LASI", "B:LASI", "A:C7", "Unlabeled 7"]);
        // The same names whatever the order.
        markers.reverse();
        assert_eq!(written(&markers, NameSyntax::Unique), ["Unlabeled 7", "C7", "B_LASI", "A_LASI"]);
    }

    #[test]
    fn equal_names_end_in_a_number_and_never_take_the_name_of_another() {
        assert_eq!(distinct(owned(&["A", "A", "A_2", "A", "B"]), 30, true), ["A", "A_3", "A_2", "A_4", "B"]);
        assert_eq!(distinct(owned(&["A", "A "]), 30, true), ["A", "A_2"], "trailing blanks do not show in a file");
        assert_eq!(distinct(owned(&["A", "A"]), 30, false), ["A", "A"], "a chosen form stays as it is");
        assert_eq!(distinct(owned(&["marker1", "marker2", "mark"]), 4, false), ["ma_2", "ma_3", "mark"]);
        assert_eq!(distinct(owned(&["무릎바깥", "무릎안쪽"]), 8, false), ["무릎", "무릎_2"], "a character is never cut in two");
    }

    #[test]
    fn the_field_grows_with_a_long_name_and_shrinks_only_without_room() {
        let names = |n: usize| (0..n).map(|i| format!("Unlabeled_{i}")).collect::<Vec<_>>();
        assert_eq!(fit(names(300), |_| true, 130_000, true).1, 30);
        assert_eq!(fit(vec!["x".repeat(45)], |_| true, 130_000, true), (vec!["x".repeat(45)], 45));
        assert_eq!(fit(vec!["x".repeat(400)], |_| true, 130_000, true).1, 255);
        assert_eq!(fit(vec![], |_| true, 130_000, true), (vec![], 30));
        for (count, width, first, kept) in [(6_000, 14, "Unlabeled_0", 6_000), (12_000, 6, "_0001", 12_000), (30_000, 6, "_0001", 21_000)] {
            let (labels, wide) = fit(names(count), |_| true, 130_000, true);
            assert_eq!((labels[0].as_str(), wide), (first, width), "{count}");
            assert!(labels.len() >= kept && size(labels.len(), wide) <= 130_000, "{count}: {}", labels.len());
            assert_eq!(labels.iter().collect::<HashSet<_>>().len(), labels.len());
        }
    }
}
