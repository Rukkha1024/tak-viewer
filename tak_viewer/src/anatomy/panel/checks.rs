//! Which parts of the body are chosen, and what the boxes of a row show for it. List, body, commands and
//! recordings ask here, so they always agree.
use super::Catalog;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A chosen part on the body, and a checked box in the list.
pub const BLUE: [f32; 3] = [0.18, 0.56, 1.];

/// The chosen structures. Cheap to copy and to compare for every picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen(Arc<BTreeSet<usize>>);

impl Chosen {
    pub fn is_empty(&self) -> bool { self.0.is_empty() }
    pub fn contains(&self, structure: usize) -> bool { self.0.contains(&structure) }
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ { self.0.iter().copied() }
    /// These alone.
    pub fn only(&mut self, parts: impl IntoIterator<Item = usize>) { self.0 = Arc::new(parts.into_iter().collect()); }
    /// Take these away when all of them are chosen, else add the rest of them. Returns whether they are chosen now.
    pub fn toggle(&mut self, parts: &[usize]) -> bool {
        let add = !parts.iter().all(|i| self.0.contains(i));
        let chosen = Arc::make_mut(&mut self.0);
        for i in parts { if add { chosen.insert(*i); } else { chosen.remove(i); } }
        add
    }
}

/// How much of a row is chosen on one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Check { None, Part, All }

/// The boxes of a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boxes {
    /// Left and right, `None` where the row has nothing on that side.
    Sides([Option<Check>; 2]),
    /// The breastbone and its like have one box between the two columns.
    Middle(Check),
}

impl Boxes {
    pub fn any_all(&self) -> bool {
        match self { Boxes::Sides(sides) => sides.contains(&Some(Check::All)), Boxes::Middle(check) => *check == Check::All }
    }
}

impl Catalog {
    #[cfg(test)]
    pub(crate) fn choice(&self, ids: &str) -> Chosen { let mut c = Chosen::default(); c.only(self.named(ids).unwrap()); c }

    /// The structures of a row: 0 left, 1 right, 2 middle, or all of them.
    pub fn parts(&self, row: usize, side: Option<usize>) -> Vec<usize> {
        let Some(row) = self.rows.get(row) else { return Vec::new() };
        row.sides.iter().enumerate().filter(|(s, _)| side.is_none_or(|side| side == *s))
            .flat_map(|(_, parts)| parts.iter().copied()).collect()
    }

    /// The muscle that a structure belongs to, on its own side.
    pub fn muscle(&self, structure: usize) -> Option<(usize, Vec<usize>)> {
        let row = self.leaf(structure)?;
        Some((row, self.parts(row, Some(self.sides[structure]))))
    }

    /// Muscles by atlas ID, separated by commas. Without `_l` or `_r` both sides. `Err` names the unknown one.
    pub fn named<'a>(&self, ids: &'a str) -> Result<Vec<usize>, &'a str> {
        let mut parts = Vec::new();
        for id in ids.split(',').map(str::trim) {
            let found: Vec<_> = [id.to_owned(), format!("{id}_l"), format!("{id}_r")].iter()
                .filter_map(|id| self.muscle(self.index(id)?)).flat_map(|(_, parts)| parts).collect();
            if found.is_empty() { return Err(id); }
            parts.extend(found);
        }
        Ok(parts)
    }

    /// The first name that is no structure, with or without `_l` or `_r`. `none` stands alone.
    pub fn unknown<'a>(&self, ids: &'a str) -> Option<&'a str> {
        if ids == "none" { return None; }
        ids.split(',').map(str::trim).find(|id| ["", "_l", "_r"].iter().all(|side| self.index(&format!("{id}{side}")).is_none()))
    }

    /// One side of a row: 0 left, 1 right, 2 middle. A side without structures is `None`.
    pub fn check(&self, chosen: &Chosen, row: usize, side: usize) -> Check {
        if chosen.is_empty() { return Check::None; }
        let mut parts = self.rows[row].sides[side].iter().map(|&i| chosen.contains(i));
        let Some(first) = parts.next() else { return Check::None };
        if parts.any(|chosen| chosen != first) { Check::Part }
        else if first { Check::All } else { Check::None }
    }

    /// A group with a chosen part in the middle has a dash in both boxes.
    pub fn boxes(&self, chosen: &Chosen, row: usize) -> Boxes {
        let sides = &self.rows[row].sides;
        let middle = self.check(chosen, row, 2);
        if sides[0].is_empty() && sides[1].is_empty() { return Boxes::Middle(middle); }
        Boxes::Sides([0, 1].map(|side| (!sides[side].is_empty()).then(|| match self.check(chosen, row, side) {
            Check::None if middle != Check::None => Check::Part,
            check => check,
        })))
    }

    /// Every row with something chosen, for commands.
    pub fn checked_rows<'a>(&'a self, chosen: &'a Chosen) -> impl Iterator<Item = (usize, [Check; 3])> + 'a {
        (0..self.rows.len()).map(move |row| (row, std::array::from_fn(|side| self.check(chosen, row, side))))
            .filter(|(_, sides)| *sides != [Check::None; 3])
    }

    /// The deepest row that is chosen alone, with its side, or `None` for the whole row.
    pub fn single(&self, chosen: &Chosen) -> Option<(usize, Option<usize>)> {
        let first = chosen.iter().next()?;
        let same = |row, side| { let parts = self.parts(row, side); parts.len() == chosen.0.len() && parts.iter().all(|&i| chosen.contains(i)) };
        std::iter::successors(self.leaf(first), |&row| self.parent(row))
            .find_map(|row| [Some(0), Some(1), Some(2), None].into_iter().find(|&side| same(row, side)).map(|side| (row, side)))
    }

    /// The sides on which this row says what is chosen. A group stands for its rows only where it covers
    /// two or more of them: the sacrum alone is not `Pelvis`.
    fn speaks(&self, chosen: &Chosen, row: usize) -> [bool; 3] {
        let r = &self.rows[row];
        let all = std::array::from_fn(|side| self.check(chosen, row, side) == Check::All);
        if r.children.is_empty() || all == [false; 3] { return all; }
        let whole = r.children.len() > 1 && (0..3).all(|side| all[side] || r.sides[side].is_empty());
        std::array::from_fn(|side| all[side]
            && (whole || r.children.iter().filter(|&&c| !self.rows[c].sides[side].is_empty()).count() > 1))
    }

    /// What is chosen in few words: a group instead of its muscles, at most three names.
    pub fn chosen_name(&self, chosen: &Chosen) -> Option<String> {
        if chosen.is_empty() { return None; }
        let speaks: Vec<_> = (0..self.rows.len()).map(|row| self.speaks(chosen, row)).collect();
        let names: Vec<_> = (0..self.rows.len()).filter(|&row| (0..3).any(|side| speaks[row][side]
            && !std::iter::successors(self.parent(row), |&up| self.parent(up)).any(|up| speaks[up][side])))
            .map(|row| self.rows[row].name.as_str()).collect();
        let more = names.len().saturating_sub(3);
        let text = names[..names.len() - more].join(", ");
        match (names.len(), more) { (0, _) => None, (_, 0) => Some(text), _ => Some(format!("{text} +{more}")) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Catalog { Catalog::new(&tak_core::anatomy::Model::bundled().unwrap()) }
    fn row(catalog: &Catalog, id: &str) -> usize { catalog.leaf(catalog.index(id).unwrap()).unwrap() }

    #[test]
    fn a_group_is_part_checked_when_one_of_its_muscles_is() {
        let catalog = catalog();
        let (muscle, sister) = (row(&catalog, "rectus_femoris_r"), row(&catalog, "vastus_lateralis_r"));
        let group = catalog.parent(muscle).unwrap();
        let region = catalog.parent(group).unwrap();
        use Check::*;
        let boxes = |c: &Chosen, row| match catalog.boxes(c, row) { Boxes::Sides(s) => s.map(Option::unwrap), b => panic!("{b:?}") };

        let mut c = catalog.choice("rectus_femoris_r");
        assert_eq!([muscle, group, region, sister].map(|r| boxes(&c, r)), [[None, All], [None, Part], [None, Part], [None, None]]);
        assert_eq!(catalog.checked_rows(&c).map(|(row, _)| row).collect::<BTreeSet<_>>(), [region, group, muscle].into());
        assert!(catalog.boxes(&c, muscle).any_all() && !catalog.boxes(&c, group).any_all());

        // The box of a part checked group completes it, the next press empties it. The other side stays.
        let left = catalog.parts(sister, Some(0));
        assert!(c.toggle(&left));
        let right = catalog.parts(group, Some(1));
        assert!(c.toggle(&right));
        assert_eq!([group, muscle, sister].map(|r| boxes(&c, r)), [[Part, All], [None, All], [All, All]]);
        assert!(!c.toggle(&right));
        assert_eq!([group, muscle, sister].map(|r| boxes(&c, r)), [[Part, None], [None, None], [All, None]]);
        assert!(!c.toggle(&left) && c.is_empty());
        assert_eq!(catalog.checked_rows(&c).count(), 0);
    }

    /// Every row, every side: its own box is full, and exactly its own structures are chosen.
    #[test]
    fn every_box_chooses_its_row_and_side_and_nothing_else() {
        let catalog = catalog();
        for row in 0..catalog.rows.len() {
            for side in 0..3 {
                let parts = catalog.parts(row, Some(side));
                assert_eq!(parts, catalog.rows[row].sides[side]);
                if parts.is_empty() { continue; }
                let mut c = Chosen::default();
                assert!(c.toggle(&parts));
                assert_eq!(c.iter().collect::<BTreeSet<_>>(), parts.iter().copied().collect());
                assert_eq!(catalog.check(&c, row, side), Check::All);
                assert!((0..3).all(|other| other == side || catalog.check(&c, row, other) == Check::None));
                assert!(!c.toggle(&parts) && c.is_empty());
            }
        }
        assert!(catalog.parts(usize::MAX, None).is_empty());
    }

    /// The breastbone and its like have neither left nor right.
    #[test]
    fn a_part_in_the_middle_has_one_box_and_a_dash_in_its_groups() {
        let catalog = catalog();
        let sacrum = row(&catalog, "sacrum");
        let mut c = Chosen::default();
        assert_eq!(catalog.boxes(&c, sacrum), Boxes::Middle(Check::None));
        c.toggle(&catalog.parts(sacrum, Some(2)));
        assert_eq!(catalog.boxes(&c, sacrum), Boxes::Middle(Check::All));
        let mut up = catalog.parent(sacrum);
        let mut both = 0;
        while let Some(row) = up {
            match catalog.boxes(&c, row) {
                Boxes::Sides(sides) => { both += 1; assert!(sides.iter().flatten().all(|s| *s == Check::Part), "{}", catalog.rows[row].name); }
                Boxes::Middle(check) => assert_ne!(check, Check::None),
            }
            up = catalog.parent(row);
        }
        assert!(both > 0);
    }

    #[test]
    fn names_of_a_command_and_of_the_pointer() {
        let catalog = catalog();
        assert_eq!(catalog.choice("soleus"), catalog.choice("soleus_l, soleus_r"));
        assert_eq!(catalog.named("soleus_r,nothing"), Err("nothing"));
        assert_eq!(catalog.named(""), Err(""));
        for (ids, unknown) in [("soleus_r, sacrum", None), ("soleus", None), ("none", None), ("soleus,none", Some("none")),
            ("gluteus_maximus_r,no_such_part", Some("no_such_part")), ("soleus,", Some(""))] {
            assert_eq!(catalog.unknown(ids), unknown, "{ids}");
        }
        let name = |ids: &str| catalog.chosen_name(&catalog.choice(ids)).unwrap();
        assert_eq!(name("rectus_femoris_r"), "Rectus femoris");
        assert_eq!(name("rectus_femoris_r,vastus_lateralis_l"), "Rectus femoris, Vastus lateralis");
        assert!(name("rectus_femoris,vastus_lateralis,soleus,tibialis_anterior,sacrum").ends_with(" +2"));
        let group = catalog.parent(row(&catalog, "rectus_femoris_r")).unwrap();
        let mut c = Chosen::default();
        c.only(catalog.parts(group, None));
        assert_eq!(catalog.chosen_name(&c).as_deref(), Some("Quads"));
        assert_eq!(catalog.chosen_name(&Chosen::default()), None);
    }

    /// A bone that is the only one of its group in the middle or on its side too.
    #[test]
    fn the_name_of_one_part_is_its_own() {
        let catalog = catalog();
        let mut count = 0;
        for part in 0..catalog.sides.len() {
            let Some((row, parts)) = catalog.muscle(part) else { continue };
            let mut c = Chosen::default();
            c.only(parts);
            assert_eq!(catalog.chosen_name(&c).as_ref(), Some(&catalog.rows[row].name));
            count += 1;
        }
        assert!(count > 200);
        for (group, r) in catalog.rows.iter().enumerate().filter(|(_, r)| r.children.len() > 1) {
            let mut c = Chosen::default();
            c.only(catalog.parts(group, None));
            assert_eq!(catalog.chosen_name(&c).as_ref(), Some(&r.name));
        }
        let name = |ids: &str| catalog.chosen_name(&catalog.choice(ids)).unwrap();
        assert_eq!(name("sacrum,rectus_femoris_r"), "Sacrum, Rectus femoris");
        assert_eq!(name("sacrum,hip_bone"), "Pelvis");
    }
}
