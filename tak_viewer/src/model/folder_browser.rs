//! The folder part of the export window: the folder shown, its history, the tree, the list, the
//! search and the name of a new folder. The disk is asked by `storage::folder_reader` on workers;
//! `poll` takes its answers. Drawing is in `ui/folder_browser.rs`.

use crate::storage::file_ops::{check_name, Op};
use crate::storage::folder_reader::{Answer, Column, Disk, Folder, Reader, Sort};
use crate::storage::workspace::{ancestors_between, folder_name, MAX_ROOTS};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[cfg(test)]
pub(crate) mod tests;

/// The three parts of the tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group { Workspace, Recent, ThisPc }

/// A folder right under a part of the tree. `hint` = the folders above it, drawn dim.
#[derive(Clone, Debug, PartialEq)]
struct Top { path: PathBuf, name: String, hint: String }

/// One row of the tree. Without a path it is a heading (depth 0) or a note.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    pub group: Group,
    pub depth: usize,
    pub path: Option<PathBuf>,
    pub name: String,
    pub hint: String,
    /// `Some(open)` = an arrow.
    pub fold: Option<bool>,
    pub here: bool,
}

/// What the window opens with.
pub struct Start {
    /// Saved folders of the EXPLORER on this computer, with their shown names.
    pub workspace: Vec<(PathBuf, String)>,
    /// Folders of earlier exports, newest first.
    pub recent: Vec<PathBuf>,
    pub here: PathBuf,
    /// Opened instead when `here` cannot be read any more.
    pub fallback: Option<PathBuf>,
    /// File names to write, before a taken one gets its number.
    pub wanted: Vec<String>,
}

/// The new folder being named in the first row of the list.
#[derive(Debug, Default)]
pub struct Draft { pub name: String, pub focus: bool, pub pending: bool, error: Option<String> }

type Spot = (Group, PathBuf);
const LOADING: &str = "Loading…";

pub struct Browser {
    reader: Reader,
    tops: [Vec<Top>; 3],
    open_groups: [bool; 3],
    unfolded: HashSet<Spot>,
    folders: HashMap<PathBuf, Result<Arc<Folder>, String>>,
    group: Group,
    here: PathBuf,
    steps: Vec<(String, PathBuf)>,
    back: Vec<Spot>,
    forward: Vec<Spot>,
    fallback: Option<PathBuf>,
    tree: Vec<TreeRow>,
    tree_stale: bool,
    /// The tree scrolls to the folder shown once its row is there.
    pub reveal: bool,
    pub sort: Sort,
    rows: Option<(Arc<Folder>, Sort, Vec<u32>)>,
    ordering: Option<(Arc<Folder>, Sort)>,
    pub search: String,
    /// The text last given to the reader, and the hits of the last finished search.
    asked: String,
    found: Option<(String, Arc<Folder>)>,
    /// The row clicked last.
    pub picked: Option<PathBuf>,
    pub draft: Option<Draft>,
    wanted: Vec<String>,
    names: Vec<String>,
    /// Number of the last question about names and of the last answer.
    serial: u64,
    answered: u64,
    /// `here` has said whether it takes files.
    checked: bool,
    refused: Option<String>,
}

impl Browser {
    pub fn new(disk: Arc<dyn Disk>, wake: egui::Context, start: Start) -> Self {
        let workspace: Vec<Top> = start.workspace.into_iter().map(|(path, name)| Top { path, name, hint: String::new() }).collect();
        let recent = start.recent.into_iter().map(|path| {
            let mut above = crumbs(&workspace, &path);
            let name = above.pop().map_or_else(|| folder_name(&path), |(name, _)| name);
            Top { name, hint: above.into_iter().map(|(name, _)| name).collect::<Vec<_>>().join(" › "), path }
        }).collect();
        let mut browser = Browser {
            reader: Reader::new(disk, wake), tops: [workspace, recent, vec![]], open_groups: [true; 3], unfolded: HashSet::new(),
            folders: HashMap::new(), group: Group::Workspace, here: PathBuf::new(), steps: vec![], back: vec![], forward: vec![],
            fallback: None, tree: vec![], tree_stale: true, reveal: false, sort: Sort::default(), rows: None, ordering: None,
            search: String::new(), asked: String::new(), found: None, picked: None, draft: None, names: start.wanted.clone(),
            wanted: start.wanted, serial: 0, answered: 0, checked: false, refused: None,
        };
        browser.reader.this_pc();
        browser.show(None, start.here);
        browser.fallback = start.fallback.filter(|path| *path != browser.here);
        browser.update();
        browser
    }

    pub fn here(&self) -> &Path { &self.here }
    /// The folders on the way to the one shown, first the saved folder or drive.
    pub fn steps(&self) -> &[(String, PathBuf)] { &self.steps }
    pub fn tree(&self) -> &[TreeRow] { &self.tree }
    pub fn can_back(&self) -> bool { !self.back.is_empty() }
    pub fn can_forward(&self) -> bool { !self.forward.is_empty() }
    pub fn above(&self) -> Option<&Path> { self.here.parent().filter(|above| !above.as_os_str().is_empty()) }

    /// The folder can take the files.
    pub fn ready(&self) -> bool {
        self.checked && self.refused.is_none() && self.fallback.is_none() && !matches!(self.folders.get(&self.here), Some(Err(_)))
    }

    /// The names the files get here: taken ones carry a number.
    pub fn names(&self) -> &[String] { &self.names }
    /// `names` belong to this folder and to the names wanted now.
    pub fn names_known(&self) -> bool { self.answered == self.serial }
    pub fn wanted(&self) -> &[String] { &self.wanted }

    pub fn want(&mut self, wanted: Vec<String>) {
        if self.wanted == wanted { return; }
        self.wanted = wanted;
        self.check();
    }

    // ───────────────────────────── Moving ─────────────────────────────

    pub fn go(&mut self, group: Option<Group>, dir: PathBuf) {
        if dir == self.here {
            self.group = group.unwrap_or(self.group);
            self.tree_stale = true;
            self.update();
            return;
        }
        self.back.push((self.group, self.here.clone()));
        self.forward.clear();
        self.show(group, dir);
        self.update();
    }

    pub fn go_back(&mut self) {
        let Some((group, dir)) = self.back.pop() else { return };
        self.forward.push((self.group, self.here.clone()));
        self.show(Some(group), dir);
        self.update();
    }

    pub fn go_forward(&mut self) {
        let Some((group, dir)) = self.forward.pop() else { return };
        self.back.push((self.group, self.here.clone()));
        self.show(Some(group), dir);
        self.update();
    }

    fn show(&mut self, group: Option<Group>, dir: PathBuf) {
        self.group = group.unwrap_or_else(|| self.group_of(&dir));
        self.here = dir;
        self.fallback = None;
        (self.rows, self.ordering, self.found, self.picked, self.draft) = (None, None, None, None, None);
        self.search.clear();
        if matches!(self.folders.get(&self.here), Some(Err(_))) { self.folders.remove(&self.here); }
        // Also a folder seen before is read again; its old list stays until then.
        self.reader.read_again(&self.here);
        (self.checked, self.refused) = (false, None);
        self.check();
        self.find_steps();
        self.unfold_to_here();
        self.reveal = true;
    }

    fn check(&mut self) {
        self.serial += 1;
        self.reader.check(self.serial, self.here.clone(), self.wanted.clone());
    }

    fn find_steps(&mut self) {
        let from = if top_of(&self.tops[0], &self.here).is_some() { 0 } else { 2 };
        self.steps = crumbs(&self.tops[from], &self.here);
    }

    /// The part of the tree the folder is shown in: where the person is now, if it is there too.
    fn group_of(&self, dir: &Path) -> Group {
        let holds = |group: Group| match group {
            Group::Recent => self.tops[1].iter().any(|top| top.path == dir),
            _ => top_of(&self.tops[group as usize], dir).is_some(),
        };
        [self.group, Group::Workspace, Group::ThisPc, Group::Recent].into_iter().find(|&group| holds(group)).unwrap_or(Group::ThisPc)
    }

    fn unfold_to_here(&mut self) {
        self.tree_stale = true;
        self.open_groups[self.group as usize] = true;
        if self.group == Group::Recent { return; }
        let Some(top) = top_of(&self.tops[self.group as usize], &self.here) else { return };
        for dir in ancestors_between(&top.path, &self.here.join("x")).unwrap_or_default() { self.unfolded.insert((self.group, dir)); }
    }

    /// The arrow of a tree row.
    pub fn fold(&mut self, group: Group, dir: Option<PathBuf>) {
        match dir {
            None => self.open_groups[group as usize] ^= true,
            Some(dir) => {
                if matches!(self.folders.get(&dir), Some(Err(_))) { self.folders.remove(&dir); }
                let spot = (group, dir);
                if !self.unfolded.remove(&spot) { self.unfolded.insert(spot); }
            }
        }
        self.tree_stale = true;
        self.update();
    }

    // ───────────────────────────── List ─────────────────────────────

    /// A click on a column: names from A, dates and sizes from the newest and largest. Again = the other way.
    pub fn sort_by(&mut self, column: Column) {
        self.sort = if self.sort.column == column { Sort { column, down: !self.sort.down } } else { Sort { column, down: column != Column::Name } };
        self.update();
    }

    /// What stands in the middle of the list instead of its rows. Only errors stand there: an
    /// empty folder is just empty (user).
    pub fn problem(&self) -> Option<&str> {
        if let Some(error) = self.draft.as_ref().and_then(|draft| draft.error.as_deref()) { return Some(error); }
        if self.fallback.is_some() { return None; }
        match self.folders.get(&self.here) { Some(Err(error)) => Some(error), _ => self.refused.as_deref() }
    }

    /// The folder or the hits, and the order of its rows. `None` = not read yet.
    pub fn rows(&self) -> Option<(&Arc<Folder>, &[u32])> { self.rows.as_ref().map(|(folder, _, rows)| (folder, &rows[..])) }

    pub fn is_search(&self) -> bool { self.found.is_some() }
    fn needle(&self) -> String { self.search.trim().to_lowercase() }
    fn found_all(&self) -> bool { self.found.as_ref().is_some_and(|(needle, _)| *needle == self.needle()) }

    /// Beside the column `Name`: a folder is being read, or how a search goes.
    pub fn progress(&self) -> Option<String> {
        if self.needle().is_empty() { return (self.rows.is_none() && self.problem().is_none()).then(|| LOADING.to_owned()); }
        let Some((_, hits)) = self.found.as_ref().filter(|_| self.found_all()) else { return Some("Searching…".into()) };
        Some(format!("{} found{}", hits.entries.len(), if hits.cut { ", not every folder searched" } else { "" }))
    }

    // ───────────────────────────── New folder ─────────────────────────────

    pub fn can_name_folder(&self) -> bool { self.ready() && self.draft.is_none() }

    pub fn start_draft(&mut self) {
        let taken = |name: &str| matches!(self.folders.get(&self.here), Some(Ok(folder)) if folder.entries.iter().any(|entry| entry.name.eq_ignore_ascii_case(name)));
        let name = (1..).map(|k| if k == 1 { "New Folder".to_owned() } else { format!("New Folder {k}") }).find(|name| !taken(name)).expect("a free name");
        self.draft = Some(Draft { name, focus: true, ..Default::default() });
    }

    /// The folder to make, or `None` when the name cannot be used.
    pub fn commit_draft(&mut self) -> Option<Op> {
        let draft = self.draft.as_mut().filter(|draft| !draft.pending)?;
        match check_name(&draft.name) {
            Ok(name) => {
                let op = Op::NewFolder { parent: self.here.clone(), name: name.to_owned() };
                (draft.pending, draft.error) = (true, None);
                Some(op)
            }
            Err(why) => { (draft.error, draft.focus) = (Some(why), true); None }
        }
    }

    /// `Ok` = the new folder, which opens. `Err` = why there is none.
    pub fn draft_done(&mut self, made: Result<PathBuf, String>) {
        let Some(draft) = self.draft.as_mut().filter(|draft| draft.pending) else { return };
        match made {
            Err(why) => (draft.pending, draft.focus, draft.error) = (false, true, Some(why)),
            Ok(dir) => {
                if let Some(parent) = dir.parent() { self.reader.read_again(parent); }
                self.go(Some(self.group).filter(|&group| group != Group::Recent), dir);
            }
        }
    }

    // ───────────────────────────── Answers ─────────────────────────────

    /// Workers have not told everything the window shows.
    pub fn is_waiting(&self) -> bool {
        !self.names_known() || self.ordering.is_some() || (!self.needle().is_empty() && !self.found_all())
            || (self.rows.is_none() && self.problem().is_none()) || self.tree.iter().any(|row| row.path.is_none() && row.name == LOADING)
    }

    /// Every frame: take what the workers finished and ask for what is missing. Never waits.
    pub fn poll(&mut self) {
        while let Some(answer) = self.reader.poll() {
            match answer {
                Answer::Folder(dir, result) => {
                    if dir == self.here {
                        if let (Err(_), Some(fallback)) = (&result, self.fallback.take()) {
                            self.show(None, fallback);
                            continue;
                        }
                    }
                    self.tree_stale = true;
                    self.folders.insert(dir, result);
                }
                Answer::Target { serial, refused, names } if serial == self.serial => {
                    (self.checked, self.refused, self.names, self.answered) = (true, refused, names, serial);
                }
                Answer::Target { .. } => {}
                Answer::Found { dir, needle, result } if dir == self.here && needle == self.needle() => match result {
                    Ok(hits) => self.found = Some((needle, hits)),
                    // The folder itself went away: the same words as for any lost folder.
                    Err(why) => {
                        self.search.clear();
                        self.tree_stale = true;
                        self.folders.insert(dir, Err(why));
                    }
                },
                Answer::Found { .. } => {}
                Answer::Order(folder, sort, rows) => {
                    if self.ordering.take_if(|(asked, by)| Arc::ptr_eq(asked, &folder) && *by == sort).is_some() { self.rows = Some((folder, sort, rows)); }
                }
                Answer::ThisPc(places) => {
                    self.tops[2] = places.into_iter().map(|(path, name)| Top { path, name, hint: String::new() }).collect();
                    self.find_steps();
                    self.unfold_to_here();
                }
            }
        }
        self.update();
    }

    fn update(&mut self) {
        let needle = self.needle();
        if needle.is_empty() {
            if !self.asked.is_empty() { self.reader.stop_search(); }
            self.asked.clear();
            self.found = None;
        } else if self.asked != needle && self.reader.search(&self.here, &needle) {
            self.asked = needle;
        }
        self.arrange();
        if std::mem::take(&mut self.tree_stale) { self.build_tree(); }
    }

    /// Put the list in order. Another order than by name is made on a worker, the old list stays until then.
    fn arrange(&mut self) {
        let Some(folder) = self.found.as_ref().map(|(_, hits)| hits).or_else(|| self.folders.get(&self.here).and_then(|read| read.as_ref().ok())) else { return };
        let same = |known: &Arc<Folder>, by: Sort| Arc::ptr_eq(known, folder) && by == self.sort;
        if self.rows.as_ref().is_some_and(|(known, by, _)| same(known, *by)) { return; }
        if self.sort == Sort::default() {
            self.ordering = None;
            self.rows = Some((folder.clone(), self.sort, folder.order(self.sort)));
        } else if !self.ordering.as_ref().is_some_and(|(known, by)| same(known, *by)) {
            self.reader.order(folder.clone(), self.sort);
            self.ordering = Some((folder.clone(), self.sort));
        }
    }

    fn build_tree(&mut self) {
        let mut tree = Vec::new();
        let mut needed = Vec::new();
        for group in [Group::Workspace, Group::Recent, Group::ThisPc] {
            let (tops, open) = (&self.tops[group as usize], self.open_groups[group as usize]);
            let row = |name: String, depth| TreeRow { group, depth, path: None, name, hint: String::new(), fold: None, here: false };
            let title = match group {
                Group::Workspace => format!("WORKSPACE ({}/{MAX_ROOTS})", tops.len()),
                Group::Recent => "Recent Folders".into(),
                Group::ThisPc => "This PC".into(),
            };
            tree.push(TreeRow { fold: Some(open), ..row(title, 0) });
            if !open { continue; }
            match group {
                Group::Workspace if tops.is_empty() => tree.push(row("No saved folders".into(), 1)),
                Group::Recent if tops.is_empty() => tree.push(row("No recent folders".into(), 1)),
                _ => for top in tops { self.push_folder(group, 1, &top.path, &top.name, &top.hint, &mut tree, &mut needed); }
            }
        }
        self.tree = tree;
        self.reader.keep_only(|dir| dir == self.here || needed.iter().any(|needed| needed == dir));
        for dir in needed { if !self.folders.contains_key(&dir) { self.reader.read(&dir); } }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_folder(&self, group: Group, depth: usize, path: &Path, name: &str, hint: &str, tree: &mut Vec<TreeRow>, needed: &mut Vec<PathBuf>) {
        let read = self.folders.get(path);
        let unfolded = group != Group::Recent && self.unfolded.contains(&(group, path.to_path_buf()));
        // No arrow when there is nothing below. A folder that was never read may have something.
        let leaf = group == Group::Recent || matches!(read, Some(Ok(folder)) if folder.dirs().next().is_none());
        tree.push(TreeRow {
            group, depth, path: Some(path.to_path_buf()), name: name.to_owned(), hint: hint.to_owned(),
            fold: (!leaf).then_some(unfolded && !matches!(read, Some(Err(_)))), here: group == self.group && path == self.here,
        });
        if !unfolded { return; }
        needed.push(path.to_path_buf());
        match read {
            Some(Ok(folder)) => for dir in folder.dirs() { self.push_folder(group, depth + 1, &dir.path, &dir.name, "", tree, needed); },
            Some(Err(_)) => {}
            None => tree.push(TreeRow { group, depth: depth + 1, path: None, name: LOADING.into(), hint: String::new(), fold: None, here: false }),
        }
    }
}

/// The deepest of `tops` that holds `dir`.
fn top_of<'a>(tops: &'a [Top], dir: &Path) -> Option<&'a Top> {
    tops.iter().filter(|top| dir.starts_with(&top.path)).max_by_key(|top| top.path.components().count())
}

/// Names and paths from the top folder, or else from the start of the path, down to `dir`.
fn crumbs(tops: &[Top], dir: &Path) -> Vec<(String, PathBuf)> {
    let named = |path: PathBuf| (folder_name(&path), path);
    match top_of(tops, dir) {
        Some(top) => {
            let below = ancestors_between(&top.path, &dir.join("x")).unwrap_or_default();
            below.into_iter().enumerate().map(|(k, path)| if k == 0 { (top.name.clone(), path) } else { named(path) }).collect()
        }
        None => {
            let mut steps: Vec<_> = dir.ancestors().filter(|path| !path.as_os_str().is_empty()).map(|path| named(path.to_path_buf())).collect();
            steps.reverse();
            steps
        }
    }
}
