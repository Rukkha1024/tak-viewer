//! Which view answers first when several show, wait for or lie over one file: the active tab by
//! slot, then the hidden tabs from left to right. Also where a new view goes, and what opening and
//! closing say while another view still needs the work of this one.
use crate::app::*;
use dock::{DropZone, EditorLayout};
use layout_tabs::TabId;

const SAME: &str = "same.tak";
const LATE: &str = "late.tak";

fn put(view: &mut View, name: &str, file_id: usize) {
    let (_tx, rx) = std::sync::mpsc::channel();
    view.show(views::sample_data(name, &["M"]), rx, file_id, 1.0, 0.0);
    view.analog_rx = None;
    view.comments_rx = None;
}

fn lay(view: &mut View, name: &str) {
    view.overlays[0] = Some(views::Overlay::from_data(name.into(), views::sample_data(name, &["M"])));
}

/// The middle one of three tabs is on screen.
fn three_tabs(ctx: &egui::Context) -> (TakViewerApp, [TabId; 3]) {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    let left = app.layout_tabs.active_id().unwrap();
    let middle = app.new_layout_tab();
    let right = app.new_layout_tab();
    app.switch_layout_tab_internal(middle);
    (app, [left, middle, right])
}

fn view(app: &mut TakViewerApp, (tab, slot): (TabId, usize)) -> &mut View {
    if app.layout_tabs.active_id() == Some(tab) { return &mut app.views[slot]; }
    &mut app.layout_tabs.tab_mut(tab).unwrap().layout.as_mut().unwrap().views[slot]
}

fn found(app: &mut TakViewerApp, exclude: usize) -> Option<tak_core::edit::DocumentId> {
    let mut reader = View::default();
    reader.show_shared_file(app.find_shared_file(Path::new(SAME), exclude)?, 1, 1.0, 0.0);
    reader.document_id()
}

#[test]
fn a_file_is_taken_from_the_active_tab_then_hidden_tabs_then_files_laid_over_a_view() {
    let ctx = egui::Context::default();
    let (mut app, [left, middle, right]) = three_tabs(&ctx);
    let own = [(middle, 0), (middle, 2), (left, 1), (left, 3), (right, 0)];
    let laid = [(middle, 1), (middle, 3), (left, 0), (right, 2)];
    // Independent copies of one file, put in from last to first.
    for (index, &place) in laid.iter().enumerate().rev() {
        put(view(&mut app, place), &format!("host_{index}.tak"), 30 + index);
        lay(view(&mut app, place), SAME);
    }
    for (index, &place) in own.iter().enumerate().rev() { put(view(&mut app, place), SAME, 10 + index); }
    let first = view(&mut app, own[1]).document_id();
    assert_eq!(found(&mut app, 0), first, "the view that asks is passed over");
    for place in own {
        let wanted = view(&mut app, place).document_id();
        assert!(wanted.is_some());
        assert_eq!(found(&mut app, usize::MAX), wanted, "{place:?}");
        *view(&mut app, place) = View::default();
    }
    for place in laid {
        let wanted = view(&mut app, place).overlay_document_id();
        assert!(wanted.is_some());
        assert_eq!(found(&mut app, usize::MAX), wanted, "laid over {place:?}");
        view(&mut app, place).overlays[0] = None;
    }
    assert_eq!(found(&mut app, usize::MAX), None);
}

#[test]
fn views_waiting_for_one_read_are_served_in_that_order() {
    let ctx = egui::Context::default();
    let (mut app, [left, middle, right]) = three_tabs(&ctx);
    let places = [(middle, 1), (middle, 3), (left, 0), (left, 2), (right, 0)];
    let laid = [(middle, 0), (left, 1), (right, 3)];
    let wait = |app: &mut TakViewerApp| for (index, &place) in places.iter().enumerate().rev() {
        put(view(app, place), &format!("before_{index}.tak"), 10 + index);
        view(app, place).wait_for_shared(LATE.into(), None);
    };
    let waiting = |app: &mut TakViewerApp| -> Vec<_> {
        places.into_iter().filter(|&place| view(app, place).waiting_shared_path().is_some()).collect()
    };
    wait(&mut app);
    for (index, &place) in laid.iter().enumerate().rev() {
        put(view(&mut app, place), &format!("host_{index}.tak"), 30 + index);
        view(&mut app, place).wait_overlay_shared(0, LATE.into(), false);
    }
    // The reader closed: one waiting view at a time reads the file itself.
    for index in 0..places.len() {
        app.promote_shared_waiter(&ctx, Path::new(LATE));
        assert_eq!(waiting(&mut app), places[index + 1..]);
        let reader = view(&mut app, places[index]);
        assert_eq!(reader.loading.as_ref().map(|(path, _)| path.as_path()), Some(Path::new(LATE)));
        app.promote_shared_waiter(&ctx, Path::new(LATE));
        assert_eq!(waiting(&mut app), places[index + 1..], "one reader is enough");
        view(&mut app, places[index]).cancel_load();
    }
    for place in laid {
        app.promote_shared_waiter(&ctx, Path::new(LATE));
        assert!(view(&mut app, place).overlay_reading_path_at(0).is_some(), "laid over {place:?}");
        view(&mut app, place).cancel_overlay_load(0);
    }
    // The read ended well, then badly.
    wait(&mut app);
    put(&mut app.views[2], LATE, 40);
    app.next_file_id = 100;
    app.attach_shared_waiters(&ctx, Path::new(LATE));
    let numbers: Vec<_> = places.into_iter().map(|place| view(&mut app, place).file_id).collect();
    assert_eq!(numbers, [101, 102, 103, 104, 105]);
    assert!(places.into_iter().all(|place| view(&mut app, place).path() == Some(Path::new(LATE))));
    wait(&mut app);
    app.fail_shared_waiters(Path::new(LATE));
    assert!(waiting(&mut app).is_empty());
}

/// `filled` views with a file each, at these slots.
fn app_with(ctx: &egui::Context, filled: &[usize]) -> TakViewerApp {
    let mut app = TakViewerApp::build(ctx, None, vec![], None, None);
    app.hold_loads = true;
    for &slot in filled {
        put(&mut app.views[slot], &format!("open_{slot}.tak"), 10 + slot);
        if !app.open_views().contains(&slot) { dock::add_view(&mut app.dock, slot as u8, dock::NOMINAL_AREA); }
    }
    app
}

#[test]
fn a_new_file_takes_the_empty_view_or_the_first_free_slot() {
    let ctx = egui::Context::default();
    let full = |app: &TakViewerApp| app.notice.as_deref() == Some("한 탭에는 3D 화면을 4개까지 열 수 있어요.\n화면 이름표의 ✕로 하나 닫거나 화면 가운데에 놓아서 파일을 바꾸세요.\n\n열려던 파일:\nnew.tak");
    let new = || PathBuf::from("new.tak");
    let shown = |app: &TakViewerApp| (0..MAX_VIEWS).filter(|&slot| app.views[slot].target() == Some(Path::new("new.tak"))).collect::<Vec<_>>();
    // Beside: (views with a file, slot that gets the new one, views after).
    for (filled, slot, after) in [(&[][..], 0, 1), (&[0], 1, 2), (&[0, 1, 3], 2, 4)] {
        for zone in [None, Some(DropZone::Left), Some(DropZone::Below)] {
            let mut app = app_with(&ctx, filled);
            match zone {
                None => app.open_side(&ctx, new()),
                Some(zone) => app.drop_file(&ctx, 0, zone, new()),
            }
            assert_eq!((shown(&app), app.open_views().len(), app.active), (vec![slot], after, slot), "{filled:?} {zone:?}");
            assert!(app.notice.is_none());
        }
    }
    // Nothing on screen at all.
    for zone in [None, Some(DropZone::Left), Some(DropZone::Center)] {
        let mut app = app_with(&ctx, &[]);
        dock::set_editor_layout(&mut app.dock, &EditorLayout::Empty);
        match zone {
            None => app.open_side(&ctx, new()),
            Some(zone) => app.drop_file(&ctx, 0, zone, new()),
        }
        assert_eq!((shown(&app), app.open_views()), (vec![0], vec![0]), "{zone:?}");
    }
    // Four views: beside is refused, the middle still replaces.
    for zone in [None, Some(DropZone::Right), Some(DropZone::Center)] {
        let mut app = app_with(&ctx, &[0, 1, 2, 3]);
        app.activate(0);
        match zone {
            None => app.open_side(&ctx, new()),
            Some(zone) => app.drop_file(&ctx, 2, zone, new()),
        }
        let replaced = zone == Some(DropZone::Center);
        assert_eq!((shown(&app), app.active), (if replaced { vec![2] } else { vec![] }, if replaced { 2 } else { 0 }), "{zone:?}");
        assert_eq!((full(&app), app.open_views().len()), (!replaced, 4));
        assert!(replaced || app.identity_candidate.borrow().is_none());
    }
    // A view that is not on screen has no edge to put the file at: nothing happens, no message.
    let mut app = app_with(&ctx, &[0, 1]);
    app.drop_file(&ctx, 3, DropZone::Left, new());
    assert_eq!((shown(&app), app.open_views(), app.active), (vec![], vec![0, 1], 0));
    assert!(app.notice.is_none() && app.identity_candidate.borrow().is_none());
}

#[test]
fn opening_and_closing_name_the_work_to_wait_for() {
    let ctx = egui::Context::default();
    let busy = |view: &mut View| view.comments_rx = Some(std::sync::mpsc::channel().1);
    // Views 0 and 1 show or carry one file, and both still read it: neither can take over.
    let shared = |own: bool, other_own: bool| {
        let mut app = app_with(&ctx, &[0, 1]);
        let mut source = View::default();
        put(&mut source, SAME, 5);
        let shared = source.shared_file().unwrap();
        for (slot, own) in [(0, own), (1, other_own)] {
            if own {
                app.views[slot].show_shared_file(shared.clone(), 20 + slot, 1.0, 0.0);
                busy(&mut app.views[slot]);
            } else {
                app.views[slot].overlays[0] = Some(views::Overlay::from_shared(shared.clone()).unwrap());
                busy(app.views[slot].overlay_owner_mut().unwrap());
            }
        }
        app
    };
    for (own, other_own, open) in [
        (true, true, "읽기나 편집을 마친 뒤 다시 열어 주세요."),
        (true, false, "겹쳐 본 파일의 읽기나 저장을 마친 뒤 다시 열어 주세요."),
        (false, true, "겹쳐 본 파일의 읽기를 마친 뒤 다시 열어 주세요."),
    ] {
        // An undo step opens without the first check of the last reference.
        let mut app = shared(own, other_own);
        app.restoring_layout = true;
        app.open_in(&ctx, 0, "next.tak".into());
        assert_eq!(app.notice.as_deref(), Some(open));
        assert_ne!(app.views[0].target(), Some(Path::new("next.tak")));
        assert!(app.identity_candidate.borrow().is_none());
        let mut app = shared(own, other_own);
        app.close_view(0);
        assert_eq!(app.notice.as_deref(), Some("읽기나 저장을 마친 뒤 다시 닫아 주세요."));
        assert_eq!(app.open_views().len(), 2);
    }
    // A Comment of a shared file that could not be written.
    for close in [false, true] {
        let mut app = shared(true, true);
        for view in &mut app.views[..2] { view.comments_rx = None; }
        app.views[0].comments.failed = Some("no room".into());
        if close { app.close_view(0); } else { app.open_in(&ctx, 0, "next.tak".into()); }
        assert_eq!(app.notice.as_deref(), Some(if close { "Comment 저장을 마친 뒤 다시 닫아 주세요." } else { "Comment 저장을 마친 뒤 다시 열어 주세요." }));
        assert_eq!((app.open_views().len(), app.views[0].path()), (2, Some(Path::new(SAME))));
    }
    // Work that the other view can take over moves there, and the view closes.
    let mut app = shared(true, true);
    app.views[1].comments_rx = None;
    app.close_view(0);
    assert_eq!((app.notice.as_deref(), app.open_views()), (None, vec![1]));
    assert!(app.views[1].comments_rx.is_some());
}

#[test]
fn a_closed_view_comes_back_only_to_its_own_place() {
    let ctx = egui::Context::default();
    let mut app = app_with(&ctx, &[0, 1]);
    let tab = app.layout_tabs.active_id().unwrap();
    app.close_view(1);
    assert_eq!(app.layout_tabs.closed_len(), 1);
    let path = Path::new("open_1.tak");
    for (tab, slot, path, file_id) in [(tab + 1, 1, path, 11), (tab, 2, path, 11), (tab, 1, Path::new("open_0.tak"), 11), (tab, 1, path, 12)] {
        assert!(!app.restore_closed_view_for_history(&ctx, tab, slot, path, file_id));
        assert_eq!(app.layout_tabs.closed_len(), 1);
    }
    assert!(app.restore_closed_view_for_history(&ctx, tab, 1, path, 11));
    assert_eq!((app.layout_tabs.closed_len(), app.views[1].file_id, app.views[1].path()), (0, 11, Some(path)));
}
