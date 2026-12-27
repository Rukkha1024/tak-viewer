use super::*;
use super::super::{close_wait_until, file_identity::link_folder, wait_for_close_edit};
use crate::storage::take_progress::{read_pick, saved, Pick, Stamp, State, Target};
use std::fs;

const CHANGED: &str = "파일이 바뀌었어요. 다시 연 뒤 진행 상태를 바꿔 주세요.";
const NEXT: State = State(Some(3));

fn disk(path: &Path) -> State {
    saved(&tak_core::tak::read_take(path).unwrap()).unwrap()
}

fn set_time(path: &Path, time: std::time::SystemTime) {
    fs::OpenOptions::new().write(true).open(path).unwrap().set_modified(time).unwrap();
}

struct Pair {
    a: PathBuf,
    b: PathBuf,
    row: PathBuf,
}

impl Pair {
    fn new(dir: &HomeDir) -> Self {
        let a = dir.0.join("first/a.takm");
        let b = dir.0.join("other/a.takm");
        for path in [&a, &b] {
            fs::create_dir(path.parent().unwrap()).unwrap();
            make_takm(path);
        }
        set_time(&b, Stamp::at(&a).unwrap().modified);
        assert_eq!(Stamp::at(&a), Stamp::at(&b));
        let link = dir.0.join("workspace");
        link_folder(a.parent().unwrap(), &link);
        Self { a, b, row: link.join("a.takm") }
    }

    fn unlink(&self) {
        let link = self.row.parent().unwrap();
        #[cfg(unix)]
        fs::remove_file(link).unwrap();
        #[cfg(windows)]
        fs::remove_dir(link).unwrap();
    }

    fn redirect(&self) {
        self.unlink();
        link_folder(self.b.parent().unwrap(), self.row.parent().unwrap());
    }

    fn replace(&self) {
        let old = self.a.with_file_name("old.takm");
        fs::rename(&self.a, &old).unwrap();
        fs::copy(&self.b, &self.a).unwrap();
        set_time(&self.a, Stamp::at(&old).unwrap().modified);
        assert_eq!(Stamp::at(&self.a), Stamp::at(&old));
    }

    fn pick(&self) -> Pick {
        read_pick(self.row.clone(), NEXT).unwrap()
    }
}

fn opened(ctx: &egui::Context, path: &Path) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.open_in(ctx, 0, path.to_owned());
    close_wait_until(ctx, &mut app, |app| app.views[0].data.is_some() && !app.views[0].busy());
    wait_comment_ids(ctx, &mut app, 0);
    app
}

fn edited(ctx: &egui::Context, app: &mut TakViewerApp, frame: i64) {
    app.views[0].select(0, false);
    app.views[0].pb.frame = frame;
    app.observe(true);
    let revision = app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision();
    app.delete_selected(ctx, 0);
    wait_for_close_edit(ctx, app, revision);
    assert!(app.views[0].marker_dirty());
}

fn finish(ctx: &egui::Context, app: &mut TakViewerApp) {
    close_wait_until(ctx, app, |app| app.progress_job.is_none() && app.progress_batch.is_none());
}

fn refused(ctx: &egui::Context, app: &mut TakViewerApp, pair: &Pair, pick: Pick, between: Option<fn(&Pair)>) {
    let history = app.history.kinds();
    let before = pick.before;
    let bytes = fs::read(&pair.a).unwrap();
    let view = app.views[0].path().unwrap().to_owned();
    let bound = app.bound_in_views(&view);
    app.pick_progress(ctx, pick);
    if let Some(change) = between {
        app.progress_job.as_mut().unwrap().after_resolution(&pair.a, || change(pair));
    }
    finish(ctx, app);
    assert_eq!((disk(&pair.a), disk(&pair.b), app.views[0].take_progress()),
        (before, before, Some(before)), "{}", takm_note(app));
    assert!(fs::read(&pair.a).unwrap() == bytes && fs::read(&pair.b).unwrap() == bytes);
    assert_eq!(app.bound_in_views(&view), bound);
    assert_eq!(takm_note(app), CHANGED);
    assert_eq!(app.history.kinds(), history);
}

#[test]
fn s4f_stale_row_cannot_borrow_the_open_views_stamp() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("stale_progress_row");
    let pair = Pair::new(&d);
    set_time(&pair.b, Stamp::at(&pair.a).unwrap().modified - Duration::from_secs(120));
    let mut app = opened(&ctx, &pair.b);
    let pick = pair.pick();
    assert_ne!(pick.stamp, Stamp::at(&pair.b));
    pair.redirect();
    refused(&ctx, &mut app, &pair, pick, None);
}

fn while_resolved(name: &str, change: fn(&Pair)) {
    let ctx = egui::Context::default();
    let d = HomeDir::new(name);
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    let pick = Pick { target: Target::Local(pair.row.clone()), before: disk(&pair.a), after: NEXT, stamp: None };
    refused(&ctx, &mut app, &pair, pick, Some(change));
}

#[test]
fn s4f_equal_stamp_link_redirected_after_resolution() {
    while_resolved("redirect_progress", Pair::redirect);
}

#[test]
fn s4f_link_removed_after_resolution() {
    while_resolved("removed_progress", Pair::unlink);
}

#[test]
fn s4f_same_name_size_time_replacement_after_resolution() {
    while_resolved("replaced_progress", Pair::replace);
}

#[test]
fn s4f_same_name_size_time_replacement_after_row_read() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("replaced_progress_row");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    let pick = pair.pick();
    pair.replace();
    refused(&ctx, &mut app, &pair, pick, None);
}

#[test]
fn s4f_row_time_required_even_with_prepared_marker_version() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("stale_progress_prepared");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    edited(&ctx, &mut app, 10);
    let mut pick = pair.pick();
    pick.stamp.as_mut().unwrap().modified -= Duration::from_secs(120);
    refused(&ctx, &mut app, &pair, pick, None);
    assert!(app.views[0].marker_dirty());
}

#[test]
fn s4f_two_rows_one_progress_write_and_one_undo() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("two_progress_rows");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    let before = disk(&pair.a);
    let picks = vec![pair.pick(), read_pick(pair.a.clone(), NEXT).unwrap()];
    app.set_progress_many(&ctx, picks);
    finish(&ctx, &mut app);
    assert_eq!(takm_note(&app), "Cleaned · 1 file");
    assert_eq!((disk(&pair.a), disk(&pair.b), app.views[0].take_progress()), (NEXT, before, Some(NEXT)));
    assert_eq!(app.history.kinds().last().unwrap(), "Progress");
    undo_key(&ctx, &mut app);
    finish(&ctx, &mut app);
    assert_eq!((disk(&pair.a), app.views[0].take_progress()), (before, Some(before)));
}

#[test]
fn s4f_saved_alias_keeps_pending_edit_and_only_updates_the_written_view() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("saved_progress_dirty");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.row);
    edited(&ctx, &mut app, 10);
    app.save_markers(&ctx, 0, false, false);
    close_wait_until(&ctx, &mut app, |app| !app.marker_saving(0));
    assert!(!app.views[0].marker_dirty());
    assert_eq!(app.views[0].path(), Some(fs::canonicalize(&pair.a).unwrap().as_path()));
    edited(&ctx, &mut app, 11);
    let tab = app.layout_tabs.active_id().unwrap();
    next_empty_tab(&mut app);
    app.open_in(&ctx, 0, pair.b.clone());
    close_wait_until(&ctx, &mut app, |app| app.views[0].data.is_some() && !app.views[0].busy());
    let before = disk(&pair.b);
    app.pick_progress(&ctx, pair.pick());
    finish(&ctx, &mut app);
    assert_eq!((disk(&pair.b), app.views[0].take_progress()), (before, Some(before)));
    assert!(app.switch_layout_tab_internal(tab));
    assert_eq!((disk(&pair.a), app.views[0].take_progress()), (NEXT, Some(NEXT)));
    assert!(app.views[0].marker_dirty());
    app.save_markers(&ctx, 0, false, false);
    close_wait_until(&ctx, &mut app, |app| !app.marker_saving(0));
    assert!(!app.views[0].marker_dirty(), "{}", takm_note(&app));
    assert_eq!(disk(&pair.a), NEXT);
}

#[test]
fn s4f_cached_badge_keeps_its_address_when_equal_stamp_link_changes() {
    use crate::storage::take_progress::Cache;
    let ctx = egui::Context::default();
    let d = HomeDir::new("cached_progress_row");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.b);
    let mut cache = Cache::default();
    let stamp = Stamp::at(&pair.row).unwrap();
    cache.show();
    assert!(cache.visible_row(&pair.row, stamp).is_none());
    cache.finish_frame(&ctx, false);
    let watchdog = crate::platform::work_queue::TestWatchdog::new();
    while cache.has_work() {
        cache.begin_frame();
        watchdog.pause(|| "waiting for workspace badge".into());
    }
    let (stamp, before) = cache.visible_row(&pair.row, stamp).unwrap();
    pair.redirect();
    assert_eq!(Stamp::at(&pair.row), Some(stamp));
    let pick = Pick { target: cache.target(&pair.row), before, after: NEXT, stamp: Some(stamp) };
    refused(&ctx, &mut app, &pair, pick, None);
}

#[test]
fn s4f_original_progress_must_also_match() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("changed_progress_value");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    let mut pick = pair.pick();
    let initial = pick.before;
    pick.before = State(Some(1));
    app.pick_progress(&ctx, pick);
    finish(&ctx, &mut app);
    assert_eq!(takm_note(&app), CHANGED);
    assert_eq!((disk(&pair.a), app.views[0].take_progress()), (initial, Some(initial)));
}

#[test]
fn s4f_undo_does_not_follow_a_retargeted_row() {
    let ctx = egui::Context::default();
    let d = HomeDir::new("undo_retargeted_progress");
    let pair = Pair::new(&d);
    let mut app = opened(&ctx, &pair.a);
    app.pick_progress(&ctx, pair.pick());
    finish(&ctx, &mut app);
    assert_eq!(disk(&pair.a), NEXT);
    fs::copy(&pair.a, &pair.b).unwrap();
    pair.redirect();
    let history = app.history.kinds();
    undo_key(&ctx, &mut app);
    finish(&ctx, &mut app);
    assert_eq!(takm_note(&app), CHANGED);
    assert_eq!(app.history.kinds(), history);
    assert_eq!((disk(&pair.a), disk(&pair.b)), (NEXT, NEXT));
}
