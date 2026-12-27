use super::*;
use std::collections::HashMap;
use tak_core::test_support::touch;

fn f(dir: &Path, name: &str) -> WsFile {
    WsFile { path: dir.join(name), name: name.into(), size: 0, modified: None }
}

#[test]
fn v2a_02_workspace_dropping_007_keeps_009_as_shift_start() {
    let rows: Vec<PathBuf> = (3..=10).map(|i| format!("{i:03}.c3d").into()).collect();
    let mut picks = Selection::default();
    for i in [0, 4, 6, 4] { picks.click(&rows, rows[i].clone(), i != 0, false); }
    picks.click(&rows, rows[7].clone(), false, true);
    assert_eq!(picks.selected, rows[6..].iter().cloned().collect());
    let deletable: Vec<_> = picks.selected.iter().filter(|p| can_change_file(p, &rows[..1])).cloned().collect();
    assert_eq!(deletable, rows[6..], "003 open, only 009 and 010 eligible");
}

#[test]
fn v2a_02_workspace_removing_anchor_uses_pick_order_after_rename() {
    let mut rows: Vec<PathBuf> = (1..=6).map(|i| format!("{i}.takm").into()).collect();
    let mut picks = Selection::default();
    for i in [0, 5, 2, 1] { picks.click(&rows, rows[i].clone(), true, false); }
    let renamed = PathBuf::from("3b.takm");
    picks.moved(&rows[2], &renamed);
    rows[2] = renamed;
    picks.click(&rows, rows[1].clone(), true, false);
    picks.click(&rows, rows[3].clone(), false, true);
    assert_eq!(picks.selected, rows[2..=3].iter().cloned().collect());
}

fn labels(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .map(|r| match r {
            Row::Root { name, open, .. } => format!("{}{}", if *open { "V " } else { "> " }, name),
            Row::Dir { depth, name, open, .. } => format!("{}{}{}", "  ".repeat(*depth), if *open { "v " } else { "> " }, name),
            Row::File { depth, file, .. } => format!("{}{}", "  ".repeat(*depth), file.name),
            Row::Note { depth, text } => format!("{}({})", "  ".repeat(*depth), text),
            Row::NewFolder { .. } | Row::EditError { .. } => unreachable!(),
        })
        .collect()
}

/// Saved folders /r and /other. /r = {input/{raw/r1.tak}, z.tak}; only /r and /r/input
/// are listed; /other is not listed at all.
fn sample() -> (Workspace, PathBuf, PathBuf) {
    let root = PathBuf::from("/r");
    let other = PathBuf::from("/other");
    let input = root.join("input");
    let raw = input.join("raw");
    let mut m = HashMap::new();
    m.insert(root.clone(), Listing::Ready { dirs: vec![input.clone()], files: vec![f(&root, "z.tak")] });
    m.insert(input.clone(), Listing::Ready { dirs: vec![raw.clone()], files: vec![f(&input, "in.tak")] });
    (Workspace::from_listings(vec![root.clone(), other.clone()], m), root, other)
}

#[test]
fn collapsed_saved_folders_show_one_row_each_and_read_nothing() {
    let ws = Workspace::from_listings(vec![PathBuf::from("/a"), PathBuf::from("/b")], HashMap::new());
    let st = ExplorerState::default();
    assert_eq!(labels(&tree_rows(&ws, &st)), vec!["> A", "> B"]);
    assert!(ws.listing(Path::new("/a")).is_none() && ws.listing(Path::new("/b")).is_none());
    assert!(!ws.is_loading());
}

#[test]
fn expanded_saved_folder_shows_contents_one_level_down() {
    let (mut ws, root, _) = sample();
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    assert_eq!(labels(&tree_rows(&ws, &st)), vec!["V R", "  > input", "  z.tak", "> OTHER"]);
    assert!(ws.listing(Path::new("/other")).is_none(), "collapsed folder stays unread");
}

#[test]
fn expanding_unlisted_folder_shows_loading_then_requests_only_it() {
    let (mut ws, root, _) = sample();
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    st.expand(&mut ws, &root.join("input"));
    st.expand(&mut ws, &root.join("input").join("raw"));
    assert_eq!(labels(&tree_rows(&ws, &st)), vec!["V R", "  v input", "    v raw", "      (Loading…)", "    in.tak", "  z.tak", "> OTHER"]);
    assert!(ws.listing(Path::new("/other")).is_none());
}

#[test]
fn open_dirs_are_only_the_visible_expanded_ones() {
    let (mut ws, root, _) = sample();
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root.join("input"));
    // /r itself is collapsed, so /r/input is hidden and must not be re-read.
    assert!(expanded_dirs(&ws, &st, false).is_empty());
    st.expand(&mut ws, &root);
    assert_eq!(expanded_dirs(&ws, &st, false), vec![root.clone(), root.join("input")]);
}

#[test]
fn search_only_in_listed_folders_and_names_the_saved_folder() {
    let (ws, _, _) = sample();
    let hits = search_rows(&ws, "tak");
    let shown: Vec<(String, Option<String>)> = hits
        .iter()
        .map(|r| match r {
            Row::File { file, folder, .. } => (file.name.clone(), folder.clone()),
            _ => panic!("file rows only"),
        })
        .collect();
    assert_eq!(shown, vec![("in.tak".to_owned(), Some("r/input".to_owned())), ("z.tak".to_owned(), Some("r".to_owned()))]);
    assert!(search_rows(&ws, "r1").is_empty());
}

#[test]
fn a_tak_and_its_takm_are_two_rows_with_full_names_in_the_tree_and_in_search() {
    use crate::storage::workspace::{split_entries, RawEntry};
    let root = PathBuf::from("/t");
    let raw = |name: &str| RawEntry { name: name.into(), is_dir: false, size: 1, modified: None };
    let (dirs, files) = split_entries(&root, vec![raw("b.tak"), raw("a.takm"), raw("a.tak"), raw("a.json"), raw("B.TAKM")]);
    let mut ws = Workspace::from_listings(vec![root.clone()], HashMap::from([(root.clone(), Listing::Ready { dirs, files })]));
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    assert_eq!(labels(&tree_rows(&ws, &st)), vec!["V T", "  a.tak", "  a.takm", "  b.tak", "  B.TAKM"]);
    let found = |needle: &str| labels(&search_rows(&ws, needle));
    // (Search hits keep their path order, as before: capitals first.)
    assert_eq!(found("takm"), vec!["B.TAKM", "a.takm"], "the search box finds the .takm by its ending");
    assert_eq!(found("a.tak"), vec!["a.tak", "a.takm"]);
    assert_eq!(found("tak").len(), 4, "every listed file of both kinds is counted");
    assert!(found("json").is_empty());
}

#[test]
fn given_name_shows_as_typed_and_in_search() {
    let (mut ws, root, _) = sample();
    ws.set_name(&root, "보행 KJH");
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    assert_eq!(labels(&tree_rows(&ws, &st))[..2], ["V 보행 KJH".to_owned(), "  > input".to_owned()]);
    assert!(matches!(&tree_rows(&ws, &st)[0], Row::Root { named: true, .. }));
    assert!(matches!(&tree_rows(&ws, &st)[3], Row::Root { named: false, .. }), "OTHER has no given name");
    let folders: Vec<Option<String>> = search_rows(&ws, "tak")
        .into_iter()
        .map(|r| match r {
            Row::File { folder, .. } => folder,
            _ => None,
        })
        .collect();
    assert_eq!(folders, vec![Some("보행 KJH/input".to_owned()), Some("보행 KJH".to_owned())]);
}

#[test]
fn rename_starts_with_current_name_and_counts_as_editing() {
    let (mut ws, root, other) = sample();
    let mut st = ExplorerState::default();
    assert!(!st.is_renaming(10));
    st.start_rename(&ws, &other);
    assert_eq!(st.renaming.as_ref().map(|(_, b)| b.as_str()), Some("other"), "own name, not capitals");
    assert!(st.is_renaming(10), "editing from the first frame");
    ws.set_name(&root, "보행");
    st.start_rename(&ws, &root);
    assert_eq!(st.renaming.as_ref().map(|(_, b)| b.as_str()), Some("보행"));
    st.rename_started = false;
    st.rename_drawn = 10;
    assert!(st.is_renaming(11));
    assert!(!st.is_renaming(12), "box no longer on screen (pane closed) = not editing");
    st.remove_root(&mut ws, &root);
    assert!(st.renaming.is_none());
}

#[test]
fn removing_saved_folder_forgets_its_expanded_folders() {
    let (mut ws, root, other) = sample();
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    st.expand(&mut ws, &root.join("input"));
    st.remove_root(&mut ws, &root);
    assert_eq!(ws.roots(), &[other]);
    assert!(st.expanded.is_empty());
    assert!(st.open_roots(&ws).is_empty());
}

// ───────────── Following the disk (folder watcher) ─────────────

fn temp(name: &str) -> tak_core::test_support::TempDir {
    tak_core::test_support::TempDir::new(&format!("tak_viewer_explorer_watch_{name}"))
}

/// Take finished background reads until nothing is loading (max 10 s).
fn settle(ws: &mut Workspace) {
    let t0 = std::time::Instant::now();
    loop {
        ws.poll();
        if !ws.is_loading() {
            return;
        }
        assert!(t0.elapsed() < std::time::Duration::from_secs(10), "folder read did not finish");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// A saved folder on disk, expanded and read, with a (test) watcher that runs a round only
/// on `round_now`.
fn watched(root: &Path, st: &mut ExplorerState) -> Workspace {
    let mut ws = Workspace::new(egui::Context::default());
    ws.add_root(root.to_path_buf());
    st.expand(&mut ws, root);
    settle(&mut ws);
    ws.start_test_watch();
    keep_watch(st, &mut ws);
    ws
}

/// One UI frame's watcher part, then one round, then the UI frame takes the result.
fn round(ws: &mut Workspace, st: &mut ExplorerState) -> bool {
    keep_watch(st, ws);
    ws.round_now();
    let changed = ws.poll();
    keep_watch(st, ws);
    settle(ws);
    changed
}

#[test]
fn tree_follows_the_disk_in_place_and_forgets_a_vanished_expanded_folder() {
    // The reported case: an expanded folder's .takm files move into new subject folders.
    let _root_guard = temp("regroup");
    let root = _root_guard.to_path_buf();
    let trial = root.join("trials");
    std::fs::create_dir_all(&trial).unwrap();
    touch(&trial.join("S01_001.takm"));
    touch(&root.join("z.tak"));
    let mut st = ExplorerState::default();
    let mut ws = watched(&root, &mut st);
    st.expand(&mut ws, &trial);
    settle(&mut ws);
    let name = folder_name(&root).to_uppercase();
    assert_eq!(labels(&tree_rows(&ws, &st)), vec![format!("V {name}"), "  v trials".into(), "    S01_001.takm".into(), "  z.tak".into()]);
    assert!(!round(&mut ws, &mut st), "nothing changed = no change taken");

    touch(&root.join("a_new.takm"));
    keep_watch(&mut st, &mut ws);
    ws.round_now();
    // Until the UI frame takes it, the old listing stays on screen (no loading row).
    assert!(!ws.is_loading());
    assert_eq!(labels(&tree_rows(&ws, &st)).len(), 4);
    assert!(ws.poll());
    assert_eq!(labels(&tree_rows(&ws, &st)), vec![format!("V {name}"), "  v trials".into(), "    S01_001.takm".into(), "  a_new.takm".into(), "  z.tak".into()]);

    std::fs::create_dir_all(root.join("S01_S01")).unwrap();
    std::fs::rename(trial.join("S01_001.takm"), root.join("S01_S01").join("S01_001.takm")).unwrap();
    std::fs::remove_dir(&trial).unwrap();
    assert!(round(&mut ws, &mut st));
    assert_eq!(labels(&tree_rows(&ws, &st)), vec![format!("V {name}"), "  > S01_S01".into(), "  a_new.takm".into(), "  z.tak".into()]);
    assert!(ws.listing(&trial).is_none(), "the vanished folder's listing is forgotten");
    assert!(!ws.is_loading());
    assert!(st.expanded.contains(&trial), "folds are not touched (the app's own doing is no undo action)");
    assert_eq!(ws.loaded_files().len(), 2, "search sees only what is there now");

    // It comes back: shown expanded again and read once.
    std::fs::create_dir_all(&trial).unwrap();
    touch(&trial.join("back.takm"));
    assert!(round(&mut ws, &mut st));
    assert_eq!(labels(&tree_rows(&ws, &st))[1..4], ["  > S01_S01".to_owned(), "  v trials".into(), "    back.takm".into()]);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn expanding_and_collapsing_changes_what_the_next_round_reads() {
    let _root_guard = temp("folds");
    let root = _root_guard.to_path_buf();
    let sub = root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let mut st = ExplorerState::default();
    let mut ws = watched(&root, &mut st);
    touch(&sub.join("1.takm"));
    assert!(!round(&mut ws, &mut st), "collapsed sub-folder: not read, nothing to report");
    assert!(ws.listing(&sub).is_none());
    st.expand(&mut ws, &sub);
    settle(&mut ws);
    touch(&sub.join("2.takm"));
    assert!(round(&mut ws, &mut st), "expanded now: the next round reads it");
    assert_eq!(ws.siblings(&sub.join("2.takm")).unwrap().len(), 2);
    st.expanded.remove(&sub);
    st.folds_rev += 1;
    touch(&sub.join("3.takm"));
    assert!(!round(&mut ws, &mut st), "collapsed again: not read");
    assert_eq!(ws.siblings(&sub.join("3.takm")).unwrap().len(), 2, "its old listing just stays");
    let _ = std::fs::remove_dir_all(&root);
}

/// Texts painted in one frame of the Explorer pane alone.
fn painted(ctx: &egui::Context, ws: &mut Workspace, st: &mut ExplorerState) -> Vec<String> {
    let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(360.0, 400.0));
    let out = ctx.run(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ctx| {
        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
            show(ui, ws, None, &[], st, &mut crate::storage::ssh::SshManager::new(ctx, Default::default()), MenuOptions::default());
        });
    });
    fn walk(shape: &Shape, found: &mut Vec<String>) {
        match shape {
            Shape::Text(t) => found.push(t.galley.text().to_owned()),
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found
}

#[test]
fn rows_of_a_long_list_and_a_free_folder_name_are_there_before_the_window_wakes() {
    use crate::platform::work_queue::TestWakes;
    let root = temp("explorer_wakes");
    let files = (0..600).map(|n| f(&root, &format!("{n}.tak"))).collect();
    let mut ws = Workspace::from_listings(vec![root.to_path_buf()], [(root.to_path_buf(), Listing::Ready { dirs: vec![], files })].into());
    let mut st = ExplorerState::default();
    st.expand(&mut ws, &root);
    let ui = egui::Context::default();
    let (ctx, wakes) = TestWakes::new();
    assert!(cached_rows(&ctx, &ws, &mut st, "", None).rows.is_empty(), "a worker builds them");
    assert_eq!(wakes.next(|| assert_eq!(cached_rows(&ui, &ws, &mut st, "", None).files.len(), 600)), None);

    std::fs::create_dir(root.join("New Folder")).unwrap();
    let mut ws = Workspace::from_listings(vec![root.to_path_buf()], HashMap::new());
    let mut st = ExplorerState::default();
    let (ctx, wakes) = TestWakes::new();
    st.start_disk_edit(&ctx, EditKind::NewFolder, root.to_path_buf());
    assert_eq!(st.draft(), Some(("", None, false)));
    assert_eq!(wakes.next(|| { painted(&ui, &mut ws, &mut st); }), None);
    assert_eq!(st.draft(), Some(("New Folder 2", None, false)));
}

#[test]
fn a_saved_folder_gone_from_disk_stays_dim_with_a_note_and_comes_back_by_itself() {
    let _root_guard = temp("gone_root");
    let root = _root_guard.to_path_buf();
    touch(&root.join("a.tak"));
    let mut st = ExplorerState::default();
    let mut ws = watched(&root, &mut st);
    let name = folder_name(&root).to_uppercase();
    std::fs::remove_dir_all(&root).unwrap();
    assert!(round(&mut ws, &mut st));
    assert!(ws.is_missing(&root));
    assert_eq!(ws.roots(), &[root.clone()], "kept in the list (the user's setting)");
    assert_eq!(labels(&tree_rows(&ws, &st)), vec![format!("> {name}")], "no children, not open");
    assert!(ws.listing(&root).is_none());
    assert!(st.open_roots(&ws).contains(&root), "its saved fold is kept for when it comes back");
    let ctx = egui::Context::default();
    painted(&ctx, &mut ws, &mut st);
    let texts = painted(&ctx, &mut ws, &mut st);
    let at = texts.iter().position(|t| *t == name).expect("name painted");
    assert_eq!(texts[at + 1], MISSING_NOTE, "plain text right after its name, no mouse needed: {texts:?}");
    assert!(!round(&mut ws, &mut st), "said once");

    std::fs::create_dir_all(&root).unwrap();
    touch(&root.join("b.takm"));
    assert!(round(&mut ws, &mut st));
    assert!(!ws.is_missing(&root));
    assert_eq!(labels(&tree_rows(&ws, &st)), vec![format!("V {name}"), "  b.takm".into()], "normal again, still expanded, read again");
    let texts = painted(&ctx, &mut ws, &mut st);
    assert!(!texts.iter().any(|t| t == MISSING_NOTE));
    // Taking it off the list works as before, missing or not.
    std::fs::remove_dir_all(&root).unwrap();
    round(&mut ws, &mut st);
    st.remove_root(&mut ws, &root);
    assert!(ws.roots().is_empty() && !ws.is_missing(&root));
}

#[test]
fn remove_mark_keeps_its_two_strokes() {
    let place = Rect::from_center_size(pos2(20.25, 10.0), vec2(20.0, 20.0));
    let stroke = Stroke::new(1.2_f32, ICON_FG);
    assert_eq!(crate::ui::theme::drawn(|ui| draw_icon(ui.painter(), place, Icon::Remove, ICON_FG)), [
        Shape::line_segment([pos2(16.25, 6.0), pos2(24.25, 14.0)], stroke),
        Shape::line_segment([pos2(16.25, 14.0), pos2(24.25, 6.0)], stroke),
    ]);
}
