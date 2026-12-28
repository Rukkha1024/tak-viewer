//! Deleting recordings with × and taking them back, clicked and typed as a person does.
use super::*;
use super::bar_tests::{click_at, draw, list_rect, opened, press, record, show, tidy, Drawn, SIZE};
use super::final_store::{layout2, notes, start, stop, wait, wait_still};
use egui::{pos2, Color32, Event, Key};
use tak_core::takm::{self, actions};

mod files;

fn settled(app: &TakViewerApp) -> bool { !app.recording_job() }

fn used(app: &TakViewerApp, id: &str) -> bool { app.recordings_in_use().iter().any(|u| u.0 == id) }

fn tap(run: &mut Run, key: Key, m: u8) {
    for pressed in [true, false] {
        let events = vec![Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: mods(m) }];
        run.t += 1. / 60.;
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE.into())), focused: true, events,
            modifiers: mods(m), time: Some(run.t), ..Default::default() };
        eframe::App::raw_input_hook(&mut run.app, &run.ctx, &mut raw);
        let _ = run.ctx.run(raw, |ctx| run.app.frame(ctx));
    }
}
const CTRL: u8 = 1;
fn undo(run: &mut Run) { tap(run, Key::Z, CTRL); assert!(wait(run, "undo", settled)); caught_up(run); }
fn redo(run: &mut Run) { tap(run, Key::Y, CTRL); assert!(wait(run, "redo", settled)); caught_up(run); }

/// The list says what is in the file. Behind it are a list that is not read yet and what others wrote,
/// for up to a second. While × or Undo still waits for the file, the list is ahead on purpose.
fn caught_up(run: &mut Run) {
    let Some(path) = run.app.recordings_path().filter(|_| settled(&run.app)) else { return };
    let same = |a: &TakViewerApp| actions::list(&path).ok().zip(a.listed_recordings())
        .is_none_or(|(file, list)| file.iter().map(|r| r.number).eq(list.iter().map(|r| r.number)));
    if same(&run.app) { return; }
    let numbers_of = |rows: Option<Vec<usize>>| rows.unwrap_or_default();
    let first = (numbers(&path), numbers_of(run.app.listed_recordings().map(|l| l.iter().map(|r| r.number).collect())),
        numbers_of(run.app.active_recordings().map(|l| l.iter().map(|r| r.number).collect())));
    let begun = Instant::now();
    assert!(wait(run, "the list", same), "{:?} {:?}", numbers(&path), run.app.listed_recordings().map(|l| l.iter().map(|r| r.number).collect::<Vec<_>>()));
    println!("LATE the list was right after {} ms, {}: file {:?}, list {:?}, last read {:?}", begun.elapsed().as_millis(),
        std::thread::current().name().unwrap_or("?").rsplit("::").next().unwrap_or("?"), first.0, first.1, first.2);
}

fn numbers(path: &Path) -> Vec<usize> { actions::list(path).unwrap().iter().map(|r| r.number).collect() }
fn holds(path: &Path, id: &str) -> bool { std::fs::read(path).unwrap().windows(id.len()).any(|w| w == id.as_bytes()) }
fn shown(run: &mut Run) -> Vec<String> {
    caught_up(run);
    let d = show(run);
    d.list(run).into_iter().map(|t| t.0).filter(|t| t.starts_with("Recording ")).collect()
}

fn open_list(run: &mut Run) {
    if run.app.action_log.recordings.list.open { return; }
    let d = show(run);
    let at = d.texts.iter().find(|t| t.0.starts_with("Recordings ")).unwrap().1.center();
    click_at(run, at);
    assert!(run.app.action_log.recordings.list.open);
}
/// The middle of × in the row of this recording.
fn close_at(run: &mut Run, number: usize) -> Pos2 {
    caught_up(run);
    let row = { let d = show(run); d.list(run).iter().find(|t| t.0 == format!("Recording {number}")).unwrap_or_else(|| panic!("no row {number}")).1 };
    let rect = list_rect(run);
    pos2(rect.right() - 7. - 11., rect.top() + 7. + 22. + 24. * ((row.center().y - rect.top() - 29.) / 24.).floor() + 12.)
}
fn delete(run: &mut Run, number: usize) {
    open_list(run);
    let at = close_at(run, number);
    click_at(run, at);
}
fn crosses(d: &Drawn, rect: Rect) -> Vec<Rect> {
    let mut found: Vec<Rect> = d.lines.iter().filter(|l| (l.width() - 8.).abs() < 0.1 && (l.height() - 8.).abs() < 0.1 && l.left() > rect.right() - 30. && rect.contains(l.center())).copied().collect();
    found.dedup();
    found
}
/// Move there and rest.
fn hover(run: &mut Run, at: Pos2) -> Drawn {
    for n in 0..5 { draw(run, SIZE, vec![Event::PointerMoved(at - egui::vec2(0., 4. - n as f32))], 1. / 60.); }
    for _ in 0..70 { draw(run, SIZE, vec![], 1. / 60.); }
    show(run)
}
fn undo_button(d: &Drawn, run: &Run) -> Pos2 { d.list(run).iter().find(|t| t.0 == "Undo").expect("Undo").1.center() }
fn save(run: &mut Run) {
    let c = run.ctx.clone();
    run.app.save_markers(&c, 0, false, false);
    assert!(wait(run, "save", |a| !a.marker_saving(0)));
    assert!(!run.app.views[0].marker_dirty(), "{}", notes(&run.app));
}

#[test]
fn delete_and_take_back() {
    let root = TempDir::new("del_click");
    let (mut run, path, ids) = opened(&root, &[(185_000, true), (47_200, false), (84_000, true), (17_000, true)]);
    let raw = actions::read(&path, &ids[1]).unwrap();
    open_list(&mut run);
    let at = close_at(&mut run, 2);
    draw(&mut run, SIZE, vec![Event::PointerGone], 0.1);
    let d = show(&mut run);
    assert!(crosses(&d, list_rect(&run)).is_empty(), "no × without the pointer");
    // Over the name, then over × itself.
    for x in [at.x - 380., at.x] {
        draw(&mut run, SIZE, vec![Event::PointerMoved(pos2(x, at.y))], 0.1);
        let d = show(&mut run);
        let found = crosses(&d, list_rect(&run));
        assert!(found.len() == 1 && (found[0].center() - at).length() < 1., "{found:?} {at:?}");
        assert_eq!(d.fill_at(d.at("Recording 2")), crate::ui::explorer::ACTIVE_SEL_BG);
    }
    let d = hover(&mut run, at);
    assert!(d.has("Delete"), "hover text {:?}", d.texts.iter().rev().take(20).collect::<Vec<_>>());
    draw(&mut run, SIZE, vec![press(at, true)], 1. / 60.);
    draw(&mut run, SIZE, vec![press(at, false)], 1. / 60.);
    // At once, before the file is written.
    let d = draw(&mut run, SIZE, vec![], 1. / 60.);
    assert!(d.has("Recording 2 deleted") && d.has("Undo") && d.has("Recordings 3") && d.has("THIS FILE (3)"));
    assert!(wait(&mut run, "delete", settled));
    let d = show(&mut run);
    let expected = if cfg!(target_os = "macos") { "Recording 2 deleted · Cmd+Z" } else { "Recording 2 deleted · Ctrl+Z" };
    assert!(d.has(expected), "{}", notes(&run.app));
    assert!(run.app.action_log.recordings.played.is_empty(), "× never plays");
    assert_eq!(numbers(&path), [4, 3, 1]);
    assert!(!holds(&path, &ids[1]));
    let texts = d.list(&run);
    tidy(&texts, list_rect(&run));
    assert_eq!(shown(&mut run), ["Recording 4", "Recording 3", "Recording 2 deleted", "Recording 1"]);
    // A click beside Undo does nothing.
    let row = d.at("Recording 2 deleted").center();
    click_at(&mut run, row);
    assert!(run.app.action_log.recordings.played.is_empty() && numbers(&path) == [4, 3, 1]);

    let at = undo_button(&show(&mut run), &run);
    click_at(&mut run, at);
    let d = draw(&mut run, SIZE, vec![], 1. / 60.);
    assert!(d.has("Recordings 4") && !d.has("Undo"), "back at once");
    assert!(wait(&mut run, "undo", settled));
    assert_eq!(numbers(&path), [4, 3, 2, 1]);
    assert_eq!(actions::read(&path, &ids[1]).unwrap(), raw);
    assert!(show(&mut run).has("Undo · Recording 2 is back"));
    // The keys, with the list closed.
    tap(&mut run, Key::Escape, 0);
    assert!(!run.app.action_log.recordings.list.open);
    for _ in 0..2 {
        redo(&mut run);
        assert_eq!(numbers(&path), [4, 3, 1]);
        assert!(!holds(&path, &ids[1]) && show(&mut run).has("Recordings 3"));
        undo(&mut run);
        assert_eq!((numbers(&path), actions::read(&path, &ids[1]).unwrap()), (vec![4, 3, 2, 1], raw.clone()));
        assert!(show(&mut run).has("Recordings 4"));
    }
    assert_eq!(run.app.history.undo.len(), 0);
}

#[test]
fn agent_restores_deleted_row_and_records() {
    use crate::platform::control::Request;
    let root = TempDir::new("agent_restore");
    let (mut run, path, ids) = opened(&root, &[(3000, true)]);
    let raw = actions::read(&path, &ids[0]).unwrap();
    let send = |run: &mut Run, id: &str, mut request: Request| {
        request.id = Some(id.into());
        run.app.agent_request(id, request.kind(), &request, run.t, &run.ctx)
    };
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    steps(&mut run, 4);
    assert!(numbers(&path).is_empty());
    takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,external,1,,x,".into()]).unwrap();
    send(&mut run, "restore", Request { restore_recording: Some(1), ..Default::default() }).unwrap();
    assert!(wait(&mut run, "restore", settled));
    assert_eq!(actions::read(&path, &ids[0]).unwrap(), raw);
    assert!(takm::read_tail_text(&path).unwrap().contains(",external,"));
    assert!(matches!(send(&mut run, "again", Request { restore_recording: Some(1), ..Default::default() }),
        Err(message) if message.contains("삭제한 창")));
    send(&mut run, "start", Request { record: Some(true), ..Default::default() }).unwrap();
    assert!(wait(&mut run, "start", |a| a.action_log.elapsed().is_some()));
    send(&mut run, "stop", Request { record: Some(false), ..Default::default() }).unwrap();
    assert!(wait(&mut run, "stop", |a| !a.action_log.pending()));
    assert_eq!(numbers(&path), [2, 1]);
    run.app.toggle_action_log(&run.ctx);
    assert!(wait(&mut run, "manual", |a| a.action_log.elapsed().is_some()));
    assert!(send(&mut run, "human", Request { record: Some(false), ..Default::default() }).is_err());
    assert!(run.app.action_log.on());
    drop(run);
    assert!(actions::list(&path).unwrap()[0].complete);
    assert_eq!(numbers(&path), [3, 2, 1]);
}

#[test]
fn delete_the_last_one() {
    let root = TempDir::new("del_last");
    let (mut run, path, _) = opened(&root, &[(1000, true)]);
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    let d = show(&mut run);
    assert!(d.has("Recordings 0") && !d.has("Watch") && d.has("THIS FILE (0)") && d.has("Undo") && d.has("이 파일에는 녹화가 없어요."));
    let rect = list_rect(&run);
    assert_eq!(rect.height(), 14. + 22. + 24. + 50. + 9. + 22.);
    tidy(&d.list(&run), rect);
    assert!(numbers(&path).is_empty());
    // The next one gets a new number. The row stays where it was. It is not from this window, which
    // sees it at its look of each second.
    record(&path, 2000, true);
    assert!(wait(&mut run, "new", |a| a.active_recordings().is_some_and(|r| r.iter().map(|r| r.number).eq([2]))));
    assert_eq!(shown(&mut run), ["Recording 2", "Recording 1 deleted"]);
    let at = undo_button(&show(&mut run), &run);
    click_at(&mut run, at);
    assert!(wait(&mut run, "undo", settled));
    assert_eq!(numbers(&path), [2, 1]);
}

/// Ctrl+Z goes back through marker edits, Comments and deletions in the order they were done.
#[test]
fn delete_keeps_the_order_of_undo() {
    for (two, saves) in [(false, false), (false, true), (true, false), (true, true)] {
        let root = TempDir::new("del_order");
        let dir = root.join("w");
        takes(&dir);
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        for n in 1..4 { record(&path, n * 1000, true); }
        let mut run = begin(&dir, name);
        assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 3)));
        let c = run.ctx.clone();
        let mut undone = Vec::new();
        let state = |run: &Run| (numbers(&path), run.app.views[0].comments.list.len(), run.app.views[0].edit_document.as_ref().unwrap().lock().unwrap().revision(),
            run.app.history.kinds());
        for step in 0..6 {
            undone.push(state(&run));
            match step {
                0 => assign(&mut run, 0, 0, 1),
                3 => assign(&mut run, 0, 1, 0),
                1 | 4 => { delete(&mut run, 1 + step / 4); assert!(wait(&mut run, "delete", settled)); tap(&mut run, Key::Escape, 0); }
                _ => { assert!(wait(&mut run, "ids", |a| a.views[0].comments.id_pool.as_ref().is_some_and(|ids| !ids.is_empty()))); run.app.add_comment(&c, 0, vec!["M".into()], step as i64, step as i64); assert!(wait(&mut run, "comment", |a| a.views[0].comments.pending == 0)); }
            }
            assert_eq!(run.app.history.undo.len(), step + 1, "step {step}: {}", notes(&run.app));
            if saves && step != 0 && run.app.views[0].marker_dirty() { save(&mut run); }
        }
        assert_eq!(run.app.history.kinds().iter().map(|k| k.contains("Recording")).collect::<Vec<_>>(), [false, true, false, false, true, false]);
        assert_eq!(numbers(&path), [3]);
        let mut done = vec![state(&run)];
        for _round in 0..2 {
            for want in undone.iter().rev() {
                undo(&mut run);
                assert!(wait(&mut run, "comment", |a| a.views[0].comments.pending == 0));
                assert_eq!((state(&run).0, state(&run).1, state(&run).3), (want.0.clone(), want.1, want.3.clone()), "two {two} saves {saves} {}", notes(&run.app));
                assert_eq!(state(&run).2, want.2);
            }
            for _ in 0..6 { redo(&mut run); assert!(wait(&mut run, "comment", |a| a.views[0].comments.pending == 0)); }
            assert_eq!(state(&run), *done.last().unwrap());
            done.push(state(&run));
        }
        // Whatever was undone, the next edit and save find the file they know.
        undo(&mut run);
        undo(&mut run);
        assign(&mut run, 0, 0, 1);
        save(&mut run);
        assert_eq!(numbers(&path), [3, 2]);
        assert_eq!(takm::read_comments(&path).unwrap().comments().len(), 1);
        takm::verify_fixed(&path).unwrap();
    }
}

/// Unsaved marker edits stay unsaved, and the next edit and save go through.
#[test]
fn delete_leaves_marker_edits_to_the_person() {
    for two in [false, true] {
        let root = TempDir::new("del_dirty");
        let dir = root.join("w");
        takes(&dir);
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        for n in 1..3 { record(&path, n * 1000, true); }
        let label = |p: &Path| crate::model::action_replay::take_digest(&tak_core::tak::read_take(p).unwrap());
        let mut run = begin(&dir, name);
        assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
        // Rows that a marker save moved under the seal.
        assign(&mut run, 0, 0, 1);
        save(&mut run);
        assign(&mut run, 0, 1, 0);
        let on_disk = label(&path);
        assert!(run.app.views[0].marker_dirty());
        for step in 0..3 {
            if step == 1 { undo(&mut run); } else { delete(&mut run, 1); assert!(wait(&mut run, "delete", settled)); }
            assert!(run.app.views[0].marker_dirty(), "{}", notes(&run.app));
            assert_eq!(label(&path), on_disk, "a deletion writes no marker edit");
            assert_eq!(numbers(&path), if step == 1 { vec![2, 1] } else { vec![2] });
        }
        save(&mut run);
        assert_ne!(label(&path), on_disk);
        assign(&mut run, 0, 0, 1);
        save(&mut run);
        assert_eq!(numbers(&path), [2]);
        undo(&mut run); undo(&mut run); undo(&mut run);
        assert_eq!(numbers(&path), [2, 1], "Undo lasts over a save");
    }
}

#[test]
fn delete_while_recording_or_watching() {
    let root = TempDir::new("del_busy");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    assert!(start(&mut run));
    assert!(wait(&mut run, "part", |a| a.active_recordings().is_some_and(|r| r.len() == 3)));
    let own = actions::list(&path).unwrap()[0].id.clone();
    open_list(&mut run);
    assert!(wait(&mut run, "sign", |a| used(a, &a.active_recordings().unwrap()[0].id)));
    let d = show(&mut run);
    assert!(d.has("녹화 중") && d.has("Recordings 3") && !d.has("끝이 잘렸어요"));
    let at = close_at(&mut run, 3);
    click_at(&mut run, at);
    // A click hides the hover text until the pointer comes back.
    let late = |run: &mut Run, at: Pos2| {
        draw(run, SIZE, vec![Event::PointerMoved(pos2(at.x, 300.))], 0.1);
        hover(run, at)
    };
    assert!(late(&mut run, at).has("녹화를 멈추면 지울 수 있어요."));
    assert!(settled(&run.app) && run.app.history.undo.is_empty() && run.app.action_log.recordings.played.is_empty());
    // The others can go meanwhile. The recording goes on.
    delete(&mut run, 1);
    steps(&mut run, 4);
    assert!(wait(&mut run, "delete", settled));
    assert_eq!(numbers(&path), [3, 2]);
    let before = actions::list(&path).unwrap()[0].parts;
    assert!(wait(&mut run, "next part", |_| actions::list(&path).unwrap()[0].parts > before));
    undo(&mut run);
    redo(&mut run);
    assign(&mut run, 0, 0, 1);
    save(&mut run);
    assert!(run.app.action_log.on(), "{}", notes(&run.app));
    tap(&mut run, Key::Escape, 0);
    stop(&mut run);
    let list = actions::list(&path).unwrap();
    assert!(list[0].id == own && list[0].complete && list[0].number == 3);
    let raw = String::from_utf8(actions::read(&path, &own).unwrap()).unwrap();
    let seqs: Vec<u64> = raw.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]) && seqs[0] == 1);
    assert!(!raw.contains(&ids[0]), "the deleted recording leaves no trace in the running one");
    let kinds: Vec<_> = raw.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()).filter(|r| r["text"].as_str().is_some_and(|t| t.contains("elete") && t.contains("recording"))).collect();
    assert!(kinds.iter().any(|r| r["source"]["by"] == "mouse" && r.to_string().contains("\"recordings\":1")), "{kinds:?}");

    let sign = actions::playing(&path, &ids[1]).unwrap();
    open_list(&mut run);
    draw(&mut run, SIZE, vec![], 1.5);
    assert!(wait(&mut run, "watch sign", |a| used(a, &ids[1])));
    assert!(show(&mut run).has("보는 중"));
    let at = close_at(&mut run, 2);
    click_at(&mut run, at);
    assert!(late(&mut run, at).has("재생 창을 닫으면 지울 수 있어요."));
    assert_eq!(numbers(&path), [3, 2]);
    drop(sign);
    draw(&mut run, SIZE, vec![], 1.5);
    assert!(wait(&mut run, "free", |a| !used(a, &ids[1])));
    click_at(&mut run, at);
    assert!(wait(&mut run, "delete", settled));
    assert_eq!(numbers(&path), [3]);
}

/// Nothing changes on the screen or in the history. The bar says why.
#[test]
fn delete_refused() {
    let root = TempDir::new("del_refused");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    // A step that waits for Ctrl+Y must survive a refusal.
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    undo(&mut run);
    let old = std::fs::read(&path).unwrap();
    let second = path.with_file_name("second name.takm");
    let readonly = |on: bool| { let mut p = std::fs::metadata(&path).unwrap().permissions(); #[allow(clippy::permissions_set_readonly_false)] p.set_readonly(on); std::fs::set_permissions(&path, p).unwrap(); };
    let cases: [(&str, &dyn Fn(bool)); 3] = [
        ("⚠ 녹화를 지울 수 없어요. 읽기 전용 파일이에요.", &readonly),
        ("⚠ 녹화를 지울 수 없어요. 같은 파일이", &|on| if on { std::fs::hard_link(&path, &second).unwrap() } else { std::fs::remove_file(&second).unwrap() }),
        ("⚠ 녹화를 지울 수 없어요. 파일이 없어요.", &|on| if on { std::fs::rename(&path, &second).unwrap() } else { std::fs::rename(&second, &path).unwrap() }),
    ];
    for (why, set) in cases {
        open_list(&mut run);
        let at = close_at(&mut run, 2);
        set(true);
        click_at(&mut run, at);
        assert!(wait(&mut run, "refusal", settled));
        let note = run.app.takm_note.as_ref().map(|n| n.0.clone()).unwrap_or_default();
        set(false);
        assert!(note.starts_with(why), "{note}");
        assert!(show(&mut run).has(&note));
        assert!(wait(&mut run, "list", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
        assert_eq!(shown(&mut run), ["Recording 2", "Recording 1"]);
        assert!(std::fs::read(&path).unwrap() == old);
        assert_eq!((run.app.history.undo.len(), run.app.history.redo.len()), (0, 1));
    }
    redo(&mut run);
    assert_eq!(numbers(&path), [2]);
    // Undo can be refused too. It stays for another try.
    readonly(true);
    undo(&mut run);
    assert!(notes(&run.app).contains("⚠ 녹화를 되돌릴 수 없어요. 읽기 전용 파일이에요."), "{}", notes(&run.app));
    assert!(shown(&mut run).contains(&"Recording 1 deleted".into()));
    readonly(false);
    undo(&mut run);
    assert_eq!(numbers(&path), [2, 1]);
    assert_eq!(actions::list(&path).unwrap()[1].id, ids[0]);
}

/// × twice in a row, Undo before the file is written, and leaving meanwhile.
#[test]
fn delete_faster_than_the_file() {
    let root = TempDir::new("del_fast");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true), (3000, true)]);
    open_list(&mut run);
    let (two, one) = (close_at(&mut run, 2), close_at(&mut run, 1));
    let lock = takm::lock_path(&path).unwrap();
    click_at(&mut run, two);
    click_at(&mut run, one);
    assert!(run.app.recording_job());
    let c = run.ctx.clone();
    run.app.request_exit(&c);
    assert!(notes(&run.app).contains("녹화 목록을 저장 중이에요."), "{}", notes(&run.app));
    assert_eq!(shown(&mut run), ["Recording 3", "Recording 2 deleted", "Recording 1 deleted"]);
    tap(&mut run, Key::Z, CTRL);
    assert_eq!(shown(&mut run), ["Recording 3", "Recording 2 deleted", "Recording 1"]);
    // One at a time: the next key waits.
    tap(&mut run, Key::Z, CTRL);
    assert!(notes(&run.app).contains("녹화 목록을") || run.app.history.note.as_ref().is_some_and(|n| n.0.contains("녹화 목록을")));
    assert_eq!(numbers(&path), [3, 2, 1]);
    // A Comment made meanwhile, then a marker edit and a save.
    run.app.add_comment(&c, 0, vec!["M".into()], 3, 4);
    drop(lock);
    assert!(wait(&mut run, "all", |a| settled(a) && a.views[0].comments.pending == 0));
    assert_eq!(numbers(&path), [3, 1]);
    assign(&mut run, 0, 0, 1);
    save(&mut run);
    assert_eq!(takm::read_comments(&path).unwrap().comments().len(), 1);
    assert_eq!(numbers(&path), [3, 1]);
}

/// Another view, a hidden tab and a second window show the same file.
#[test]
fn delete_with_other_views_and_windows() {
    let root = TempDir::new("del_views");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    let dir = path.parent().unwrap().to_owned();
    let c = run.ctx.clone();
    run.app.open_side(&c, path.clone());
    run.settle(mods(0));
    run.app.new_layout_tab();
    run.app.open_side(&c, path.clone());
    run.settle(mods(0));
    steps(&mut run, 3);
    let mut other = begin(&dir, "a.takm");
    assert!(wait(&mut other, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    assign(&mut other, 0, 0, 1);
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    let slot = run.app.active;
    assign(&mut run, slot, 1, 0);
    assert!(run.app.views[slot].marker_dirty(), "{}", notes(&run.app));
    run.app.save_markers(&c, slot, false, false);
    assert!(wait(&mut run, "save", |a| !a.marker_saving(slot)));
    assert!(!run.app.views[slot].marker_dirty(), "{}", notes(&run.app));
    // The other window sees it, and its own copy from memory leaves it out as well.
    assert!(wait(&mut other, "list", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let copy = dir.join("copy.takm");
    let pick = copy.clone();
    let oc = other.ctx.clone();
    other.app.save_markers_to(&oc, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    assert!(wait(&mut other, "save as", |a| !a.marker_saving(0)));
    assert_eq!(numbers(&copy), [2], "{}", notes(&other.app));
    assert!(!holds(&copy, &ids[0]) && !holds(&path, &ids[0]));
    // Ctrl+Z in the first tab, whose view was hidden while it was deleted.
    let first = run.app.layout_tabs.tabs()[0].id;
    run.app.switch_layout_tab_internal(first);
    steps(&mut run, 3);
    while numbers(&path) == [2] && !run.app.history.undo.is_empty() { undo(&mut run); }
    assert_eq!(numbers(&path), [2, 1]);
    assert!(wait(&mut run, "list", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
}

/// Save As takes the step along. A closed file waits for it.
#[test]
fn delete_then_save_as_or_close() {
    let root = TempDir::new("del_as");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    let c = run.ctx.clone();
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    assign(&mut run, 0, 0, 1);
    let new = path.with_file_name("new.takm");
    let pick = new.clone();
    run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    assert!(wait(&mut run, "save as", |a| new.exists() && !a.marker_saving(0) && a.active_recordings().is_some()), "{}", notes(&run.app));
    assert_eq!(numbers(&new), [2]);
    run.app.action_log.recordings.list.open = false;
    open_list(&mut run);
    assert_eq!(shown(&mut run), ["Recording 2", "Recording 1 deleted"]);
    // The marker edit is the newer step.
    undo(&mut run);
    assert_eq!(numbers(&new), [2]);
    undo(&mut run);
    assert_eq!((numbers(&new), numbers(&path)), (vec![2, 1], vec![2]), "{}", notes(&run.app));
    assert_eq!(actions::list(&new).unwrap()[1].id, ids[0]);
    assign(&mut run, 0, 0, 1);
    save(&mut run);
    delete(&mut run, 2);
    assert!(wait(&mut run, "delete", settled));
    run.app.action_log.recordings.list.open = false;
    run.app.close_view(0);
    steps(&mut run, 3);
    tap(&mut run, Key::Z, CTRL);
    steps(&mut run, 3);
    assert_eq!(numbers(&new), [1], "nothing happens out of sight");
    run.app.open_side(&c, new.clone());
    run.settle(mods(0));
    steps(&mut run, 3);
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some()));
    open_list(&mut run);
    assert_eq!(shown(&mut run), ["Recording 2 deleted", "Recording 1"]);
    undo(&mut run);
    assert_eq!(numbers(&new), [2, 1]);
}

/// The view closes before the file is written. Opened again, it knows the new file.
#[test]
fn delete_then_close_at_once() {
    let root = TempDir::new("del_close");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    let c = run.ctx.clone();
    let lock = takm::lock_path(&path).unwrap();
    delete(&mut run, 1);
    run.app.close_view(0);
    assert!(run.app.recording_job());
    drop(lock);
    assert!(wait(&mut run, "delete", settled));
    assert_eq!(numbers(&path), [2]);
    run.app.open_side(&c, path.clone());
    run.settle(mods(0));
    steps(&mut run, 3);
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    assign(&mut run, 0, 0, 1);
    save(&mut run);
    undo(&mut run); undo(&mut run);
    assert_eq!(numbers(&path), [2, 1]);
}

/// An open TAK shows the recordings of the TAKM beside it.
#[test]
fn delete_beside_a_tak() {
    let root = TempDir::new("del_tak");
    let dir = root.join("w");
    std::fs::create_dir_all(&dir).unwrap();
    let tak = dir.join("walk.tak");
    std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    let path = takm::convert(&tak, None).unwrap().out;
    record(&path, 1000, true);
    let mut run = begin(&dir, "walk.tak");
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let before = std::fs::read(&tak).unwrap();
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    assert!(numbers(&path).is_empty(), "{}", notes(&run.app));
    undo(&mut run);
    assert_eq!(numbers(&path), [1]);
    assert!(std::fs::read(&tak).unwrap() == before);
}

/// The replay shows the row as it was. The recording holds no trace of what was deleted.
#[test]
fn delete_in_the_replay() {
    let root = TempDir::new("del_replay");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    assert!(start(&mut run));
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    for _ in 0..4 { draw(&mut run, SIZE, vec![], 1. / 60.); std::thread::sleep(Duration::from_millis(30)); }
    let ms = run.app.action_log.elapsed().unwrap().as_millis() as u64;
    std::thread::sleep(Duration::from_millis(60));
    let at = undo_button(&show(&mut run), &run);
    click_at(&mut run, at);
    assert!(wait(&mut run, "undo", settled));
    steps(&mut run, 3);
    finish(&mut run);
    let own = actions::list(&path).unwrap()[0].id.clone();
    let raw = String::from_utf8(actions::read(&path, &own).unwrap()).unwrap();
    assert!(!raw.contains(&ids[0]));
    let rows: Vec<Value> = raw.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let clicks = |kind: &str, text: &str| rows.iter().filter(|r| r["kind"] == kind && r["source"]["by"] == "mouse" && r["source"]["cause"].is_null() && r["text"].as_str().unwrap().contains(text)).count();
    assert_eq!((clicks("recordings", "Delete"), clicks("undo", "Undo")), (1, 1), "one row for one click");
    for text in ["Deleted a recording", "Recording left the file", "Recording is back in the file"] { assert!(raw.contains(text), "{text}"); }
    let mut player = Show::new(Recording::load_choice(&path, None, Some(&format!("id={own}"))).unwrap(), SIZE, 1.);
    let texts = super::last::texts(&player.to(ms));
    assert!(texts.iter().any(|t| t == "Recording 1 deleted") && texts.iter().any(|t| t == "Undo"), "{texts:?}");
    let end = player.p.film.duration;
    assert!(super::last::texts(&player.to(end)).iter().any(|t| t == "Recording 1"));
}

/// Random clicks, keys, edits, Comments and saves, compared with a plain list after every step.
#[test]
fn delete_random() {
    for seed in 0..6u64 {
        let root = TempDir::new("del_random");
        let dir = root.join("w");
        takes(&dir);
        let name = if seed % 2 == 1 { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        for n in 1..4 { record(&path, n * 1000, true); }
        let mut run = begin(&dir, name);
        assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 3)));
        let c = run.ctx.clone();
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let mut dice = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as usize % n };
        let mut there: Vec<usize> = vec![1, 2, 3];
        // Each step of the history: a deletion's number, or something else.
        let (mut back, mut forth): (Vec<Option<usize>>, Vec<Option<usize>>) = (vec![], vec![]);
        let mut label = 0;
        for step in 0..30 {
            let what = format!("seed {seed} step {step}");
            match dice(8) {
                0 | 1 if !there.is_empty() => {
                    let n = there.remove(dice(there.len()));
                    delete(&mut run, n);
                    // Sometimes the next thing comes before the file is written.
                    if dice(2) == 0 { assert!(wait(&mut run, "delete", settled)); }
                    tap(&mut run, Key::Escape, 0);
                    back.push(Some(n)); forth.clear();
                }
                2 | 3 if !back.is_empty() => {
                    tap(&mut run, Key::Z, CTRL);
                    assert!(wait(&mut run, "undo", settled));
                    let step = back.pop().unwrap();
                    if let Some(n) = step { there.push(n); }
                    forth.push(step);
                }
                4 if !forth.is_empty() => {
                    tap(&mut run, Key::Y, CTRL);
                    assert!(wait(&mut run, "redo", settled));
                    let step = forth.pop().unwrap();
                    if let Some(n) = step { there.retain(|t| *t != n); }
                    back.push(step);
                }
                5 => {
                    assert!(wait(&mut run, "ids", |a| a.views[0].comments.id_pool.as_ref().is_some_and(|ids| !ids.is_empty())));
                    run.app.add_comment(&c, 0, vec!["M".into()], step, step + 1);
                    back.push(None); forth.clear();
                }
                6 => {
                    assert!(wait(&mut run, "free", |a| settled(a) && a.views[0].comments.pending == 0));
                    label = 1 - label;
                    let edits = run.app.history.undo.len();
                    assign(&mut run, 0, label, 1 - label);
                    if run.app.history.undo.len() > edits { back.push(None); forth.clear(); }
                    assert!(!notes(&run.app).contains("바뀌었"), "{what} {}", notes(&run.app));
                }
                7 if there.len() + 1 < 9 => {
                    assert!(wait(&mut run, "free", |a| settled(a) && a.views[0].comments.pending == 0));
                    if run.app.views[0].marker_dirty() { save(&mut run); }
                }
                _ => continue,
            }
            assert!(wait(&mut run, "quiet", |a| a.views[0].comments.pending == 0));
            there.sort_unstable();
            let want: Vec<_> = there.iter().rev().copied().collect();
            if settled(&run.app) { assert_eq!(numbers(&path), want, "{what} {} {:?} played {:?}", notes(&run.app), run.app.history.note, run.app.action_log.recordings.played.len()); }
            caught_up(&mut run);
            assert_eq!(run.app.listed_recordings().unwrap().iter().map(|r| r.number).collect::<Vec<_>>(), want, "{what}");
            assert_eq!((run.app.history.undo.len(), run.app.history.redo.len()), (back.len(), forth.len()), "{what} {}", notes(&run.app));
        }
        assert!(wait(&mut run, "end", settled));
        assign(&mut run, 0, label, 1 - label);
        if run.app.views[0].marker_dirty() { save(&mut run); }
        takm::verify_fixed(&path).unwrap();
        assert_eq!(numbers(&path), there.iter().rev().copied().collect::<Vec<_>>());
        assert_eq!(takm::read_comments(&path).unwrap().comments().len(), run.app.views[0].comments.list.len());
    }
}

/// `-- delete_pictures {out}/delete_pictures` saves the states of the draft as PNG.
#[test]
fn delete_pictures() {
    let Some(out) = std::env::args().find(|s| s.ends_with("/delete_pictures")).map(PathBuf::from) else { return };
    std::fs::create_dir_all(&out).unwrap();
    const SCREEN: [f32; 2] = [1920., 1080.];
    let root = TempDir::new("delete_pictures");
    let dir = root.join("w");
    takes(&dir);
    for n in 1..8 {
        let log = root.join("logs").join(format!("2026010{n}-030405_walk_0{n}"));
        std::fs::create_dir_all(&log).unwrap();
        std::fs::write(log.join("actions.jsonl"), "{\"elapsed_ms\":9000}\n").unwrap();
    }
    let path = dir.join("sample_walk_30_002.takm");
    std::fs::copy(dir.join("a.takm"), &path).unwrap();
    let ids = [(185_000, true), (47_200, false), (84_000, true), (17_000, true)].map(|(ms, whole)| record(&path, ms, whole));
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    theme::apply(&ctx);
    let app = TakViewerApp::build(&ctx, None, vec![path.clone()], None, None);
    let mut run = Run { ctx, app, t: 10. };
    run.app.action_log.recordings.list.root = Some(root.join("logs"));
    let mut textures = soft_render::Textures::default();
    let mut frame = |run: &mut Run, events: Vec<Event>, name: Option<&str>| {
        let d = draw(run, SCREEN, events, 1. / 60.);
        textures.set(&d.output.textures_delta);
        if let Some(name) = name {
            let prims = run.ctx.tessellate(d.output.shapes.clone(), 1.);
            let px = SCREEN.map(|s| s as usize);
            let image = soft_render::paint(&prims, &mut textures, px, 1., Color32::BLACK);
            crate::pictures::shot::save_png(&out.join(name), px[0], px[1], &crate::pictures::pixels::rgba_bytes(&image)).unwrap();
        }
        d
    };
    let mut until = |run: &mut Run, done: &dyn Fn(&TakViewerApp) -> bool| {
        let from = Instant::now();
        while !done(&run.app) { assert!(from.elapsed().as_secs() < 30); frame(run, vec![], None); std::thread::sleep(Duration::from_millis(5)); }
        for _ in 0..5 { frame(run, vec![], None); }
    };
    until(&mut run, &|a| a.active_recordings().is_some_and(|r| r.len() == 4) && a.views[0].comments.target.is_some());
    run.app.action_log.recordings.open(&run.ctx.clone());
    until(&mut run, &|a| a.action_log.recordings.list.logs.is_some());
    let mut shot = |run: &mut Run, at: Pos2, click: bool, name: &str| {
        for n in 0..5 { frame(run, vec![Event::PointerMoved(at - egui::vec2(0., 4. - n as f32))], None); }
        if click {
            for pressed in [true, false] { frame(run, vec![press(at, pressed)], None); }
            let from = Instant::now();
            while run.app.recording_job() { assert!(from.elapsed().as_secs() < 30); frame(run, vec![], None); std::thread::sleep(Duration::from_millis(5)); }
        }
        for _ in 0..70 { frame(run, vec![], None); }
        frame(run, vec![], Some(name))
    };
    let far = pos2(1200., 500.);
    let d = shot(&mut run, far, false, "warm.png");
    let row = |d: &Drawn, n: usize| d.at(&format!("Recording {n}")).center();
    let x = list_rect(&run).right() - 18.;
    let at = pos2(row(&d, 2).x, row(&d, 2).y);
    shot(&mut run, at, false, "c1_1.png");
    let at = pos2(x, list_rect(&run).top() + 7. + 22. + 24. * 2. + 12.);
    shot(&mut run, at, false, "c1_2.png");
    let d = shot(&mut run, at, true, "c1_3.png");
    drop(d);
    let sign = actions::playing(&path, &ids[2]).unwrap();
    let mut live = actions::Recording::open(&path).unwrap();
    live.append(0, 8000, b"{}\n").unwrap();
    for _ in 0..90 { shot(&mut run, far, false, "warm.png"); if run.app.recordings_in_use().len() == 2 { break; } std::thread::sleep(Duration::from_millis(20)); }
    let at = pos2(x, list_rect(&run).top() + 7. + 22. + 24. * 2. + 12.);
    shot(&mut run, at, false, "c1_6.png");
    drop((sign, live));
    // Refused. The rows of the draft: 5 (cut), 4, 3, 2 deleted, 1.
    let at = pos2(x, list_rect(&run).top() + 7. + 22. + 24. * 4. + 12.);
    let set = |on: bool| { let mut p = std::fs::metadata(&path).unwrap().permissions(); #[allow(clippy::permissions_set_readonly_false)] p.set_readonly(on); std::fs::set_permissions(&path, p).unwrap(); };
    set(true);
    shot(&mut run, at, true, "c0_1.png");
    set(false);
    let one = dir.join("sample_walk_30_003.takm");
    std::fs::copy(dir.join("a.takm"), &one).unwrap();
    record(&one, 17_000, true);
    let c = run.ctx.clone();
    run.app.action_log.recordings.list.open = false;
    run.app.open_in(&c, 0, one);
    let from = Instant::now();
    while !run.app.active_recordings().is_some_and(|r| r.len() == 1) { assert!(from.elapsed().as_secs() < 30); shot(&mut run, far, false, "warm.png"); }
    run.app.action_log.recordings.open(&c);
    shot(&mut run, far, false, "warm.png");
    let at = pos2(x, list_rect(&run).top() + 7. + 22. + 12.);
    shot(&mut run, at, true, "c1_5.png");
}

/// × or Undo while a Save As still writes. It waits, then changes the file that the window shows.
/// The old file, which nobody sees any more, keeps what it had.
#[test]
fn delete_during_save_as() {
    for (two_views, undo_first, own_name) in [(false, false, false), (true, false, false), (false, true, false), (false, false, true)] {
        let root = TempDir::new("del_during_as");
        let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
        let what = format!("two views {two_views} undo first {undo_first} own name {own_name}");
        let c = run.ctx.clone();
        if two_views { run.app.open_side(&c, path.clone()); run.settle(mods(0)); steps(&mut run, 3); }
        if undo_first { delete(&mut run, 1); assert!(wait(&mut run, "delete", settled)); }
        assign(&mut run, 0, 0, 1);
        assert!(run.app.views[0].marker_dirty(), "{what} {}", notes(&run.app));
        open_list(&mut run);
        let at = if undo_first { undo_button(&show(&mut run), &run) } else { close_at(&mut run, 1) };
        let old = numbers(&path);
        let new = if own_name { path.clone() } else { path.with_file_name("new.takm") };
        let lock = takm::lock_path(&path).unwrap();
        if own_name { run.app.save_markers(&c, 0, false, false); }
        else { let pick = new.clone(); run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false); }
        assert!(run.app.marker_saving(0));
        click_at(&mut run, at);
        assert!(run.app.recording_job(), "{what}");
        // Undo of what still waits belongs to the same file.
        if !undo_first && two_views {
            draw(&mut run, SIZE, vec![], 1.);
            let at = undo_button(&show(&mut run), &run);
            click_at(&mut run, at);
        }
        drop(lock);
        assert!(wait(&mut run, "both", |a| !a.marker_saving(0) && settled(a)));
        steps(&mut run, 3);
        assert_eq!(run.app.views[0].path().unwrap().file_name(), new.file_name(), "{what}");
        let back = undo_first || two_views;
        assert_eq!(numbers(&new), if back { vec![2, 1] } else { vec![2] }, "{what} {}", notes(&run.app));
        if !own_name { assert_eq!(numbers(&path), old, "{what}: the old file"); }
        assert!(wait(&mut run, "list", |a| a.active_recordings().is_some_and(|r| r.len() == if back { 2 } else { 1 })));
        assert_eq!(shown(&mut run), ["Recording 2", if back { "Recording 1" } else { "Recording 1 deleted" }], "{what}");
        tap(&mut run, Key::Escape, 0);
        if !back {
            assert!(!holds(&new, &ids[0]));
            undo(&mut run);
            assert_eq!(numbers(&new), [2, 1], "{what} {}", notes(&run.app));
            redo(&mut run);
            assert_eq!(numbers(&new), [2], "{what} {}", notes(&run.app));
        }
        if !own_name { assert_eq!(numbers(&path), old, "{what}: the old file"); }
        // The window knows its file.
        assign(&mut run, 0, 1, 0);
        save(&mut run);
    }
}

/// × in the same moment as Ctrl+S, before the save has said which file it writes. Both are done.
#[test]
fn delete_right_after_save_was_pressed() {
    for save_as in [false, true] {
        let root = TempDir::new("del_same_moment");
        let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
        let c = run.ctx.clone();
        assign(&mut run, 0, 0, 1);
        let new = if save_as { path.with_file_name("new.takm") } else { path.clone() };
        if save_as { let pick = new.clone(); run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false); }
        else { run.app.save_markers(&c, 0, false, false); }
        // No frame in between.
        run.app.delete_recording(&c, &ids[0], ActionSource::program());
        assert!(run.app.marker_saving(0) && run.app.recording_job());
        assert!(wait(&mut run, "both", |a| !a.marker_saving(0) && settled(a)));
        assert!(!run.app.views[0].marker_dirty() && run.app.notice.is_none(), "save as {save_as}: {}", notes(&run.app));
        assert_eq!(numbers(&new), [2], "save as {save_as}: {}", notes(&run.app));
        if save_as { assert_eq!(numbers(&path), [2, 1]); }
        undo(&mut run);
        assert_eq!(numbers(&new), [2, 1], "save as {save_as}: {}", notes(&run.app));
    }
}

/// A failed Save As leaves the window on the old file. The deletion follows the window.
#[test]
fn delete_during_a_failed_save_as() {
    let root = TempDir::new("del_failed_as");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    let c = run.ctx.clone();
    assign(&mut run, 0, 0, 1);
    open_list(&mut run);
    let at = close_at(&mut run, 1);
    let new = path.parent().unwrap().join("no folder").join("new.takm");
    let lock = takm::lock_path(&path).unwrap();
    let pick = new.clone();
    run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    click_at(&mut run, at);
    drop(lock);
    assert!(wait(&mut run, "both", |a| !a.marker_saving(0) && settled(a)));
    assert!(!new.exists() && run.app.views[0].path() == Some(path.as_path()), "{}", notes(&run.app));
    assert_eq!(numbers(&path), [2]);
    run.app.notice = None;
    undo(&mut run);
    assert_eq!(numbers(&path), [2, 1]);
}

/// The TAK and the TAKM made from it list the same recordings. A step is known in both, and stays with
/// that TAKM when the TAK is saved under a new name.
#[test]
fn delete_in_a_tak_then_convert_or_save_as() {
    let root = TempDir::new("del_convert");
    for save_as in [false, true] {
        let dir = root.join(format!("{save_as}"));
        std::fs::create_dir_all(&dir).unwrap();
        let tak = dir.join("walk.tak");
        std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
        let path = takm::convert(&tak, None).unwrap().out;
        record(&path, 1000, true);
        record(&path, 2000, true);
        let mut run = begin(&dir, "walk.tak");
        let c = run.ctx.clone();
        assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
        delete(&mut run, 1);
        assert!(wait(&mut run, "delete", settled));
        assert_eq!(numbers(&path), [2], "{}", notes(&run.app));
        run.app.action_log.recordings.list.open = false;
        if save_as {
            assign(&mut run, 0, 0, 1);
            let new = dir.join("other.takm");
            let pick = new.clone();
            run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
            assert!(wait(&mut run, "save as", |a| new.exists() && !a.marker_saving(0) && a.active_recordings().is_some()), "{}", notes(&run.app));
            open_list(&mut run);
            assert!(!shown(&mut run).iter().any(|t| t.contains("deleted")), "never in this file: {:?}", shown(&mut run));
            run.app.action_log.recordings.list.open = false;
            for _ in 0..3 { undo(&mut run); }
            assert_eq!(numbers(&path), [2], "nothing happens out of sight");
        }
        run.app.open_side(&c, path.clone());
        run.settle(mods(0));
        steps(&mut run, 3);
        assert!(wait(&mut run, "read", |a| a.view().path() == Some(path.as_path()) && a.active_recordings().is_some_and(|r| r.len() == 1)), "{}", notes(&run.app));
        open_list(&mut run);
        assert_eq!(shown(&mut run), ["Recording 2", "Recording 1 deleted"]);
        let at = undo_button(&show(&mut run), &run);
        click_at(&mut run, at);
        assert!(wait(&mut run, "undo", settled));
        assert_eq!(numbers(&path), [2, 1], "{}", notes(&run.app));
    }
}

/// Never two blue rows, wherever the pointer is, moves to or leaves from.
#[test]
fn delete_list_has_one_blue_row() {
    let root = TempDir::new("del_blue");
    let (mut run, _, _) = opened(&root, &[(1000, true), (2000, true), (3000, true)]);
    delete(&mut run, 2);
    assert!(wait(&mut run, "delete", settled));
    let blue = |d: &Drawn, run: &Run| -> Vec<f32> {
        let rect = list_rect(run);
        let mut rows: Vec<f32> = d.fills.iter().filter(|f| f.1 == crate::ui::explorer::ACTIVE_SEL_BG && rect.contains_rect(f.0)).map(|f| f.0.center().y).collect();
        rows.dedup();
        rows
    };
    show(&mut run);
    let rect = list_rect(&run);
    let line = |n: usize| rect.top() + 7. + 22. + 24. * n as f32 + 12.;
    for x in [rect.left() + 60., rect.right() - 18.] {
        for n in [0, 2, 1, 2, 0, 2] {
            for event in [Event::PointerMoved(pos2(x, line(n))), Event::PointerGone] {
                let gone = matches!(event, Event::PointerGone);
                for events in [vec![event], vec![], vec![]] {
                    let d = draw(&mut run, SIZE, events, 1. / 60.);
                    let rows = blue(&d, &run);
                    assert!(rows.len() <= 1, "row {n} gone {gone}: {rows:?}");
                }
                let d = draw(&mut run, SIZE, vec![], 1. / 60.);
                // Row 1 is the deleted one, which never turns blue.
                let want = if gone { vec![line(0)] } else if n == 1 { vec![] } else { vec![line(n)] };
                assert_eq!(blue(&d, &run), want, "row {n} gone {gone}");
            }
            // As the window check sent it: a move and a leave in one frame.
            let d = draw(&mut run, SIZE, vec![Event::PointerMoved(pos2(x, line(n))), Event::PointerGone], 1. / 60.);
            assert!(blue(&d, &run).len() <= 1);
        }
    }
}

/// The recorded window could write Comments. The replay does not say it cannot.
#[test]
fn delete_replay_shows_the_comments_as_they_were() {
    let root = TempDir::new("del_comments");
    let (mut run, path, _) = opened(&root, &[]);
    let c = run.ctx.clone();
    assert!(wait(&mut run, "ids", |a| a.views[0].comments.id_pool.as_ref().is_some_and(|ids| !ids.is_empty())));
    run.app.add_comment(&c, 0, vec!["M".into()], 2, 3);
    assert!(wait(&mut run, "comment", |a| a.views[0].comments.pending == 0));
    assert!(start(&mut run));
    let lines = |t: &[String]| t.iter().filter(|t| t.contains("Double-click # to jump")).cloned().collect::<Vec<_>>();
    let live: Vec<String> = show(&mut run).texts.into_iter().map(|t| t.0).collect();
    assert_eq!(lines(&live).len(), 1, "COMMENTS is open: {live:?}");
    steps(&mut run, 3);
    let ms = run.app.action_log.elapsed().unwrap().as_millis() as u64;
    std::thread::sleep(Duration::from_millis(60));
    finish(&mut run);
    let before = std::fs::read(&path).unwrap();
    let mut player = Show::new(Recording::load(&path, None).unwrap(), SIZE, 1.);
    let texts = super::last::texts(&player.to(ms));
    assert!(!texts.iter().any(|t| t.contains("고칠 수 없어요") || t.contains("명령 실행")), "{texts:?}");
    assert_eq!(lines(&texts), lines(&live));
    drop(player);
    assert!(std::fs::read(&path).unwrap() == before, "and still writes nothing");
}

/// Twice on × or on `Undo` counts once, fast or at the end of the time, also when the file is written
/// in between.
#[test]
fn delete_double_click_counts_once() {
    let root = TempDir::new("del_double");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true), (3000, true)]);
    open_list(&mut run);
    let at = close_at(&mut run, 2);
    for (gap, clicks) in [(0.02, 2), (0.3, 2), (0.05, 3), (0.4, 2)] {
        for want in [vec![3, 1], vec![3, 2, 1]] {
            draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 1.);
            for _ in 0..clicks {
                draw(&mut run, SIZE, vec![press(at, true)], 0.04);
                draw(&mut run, SIZE, vec![press(at, false)], 0.04);
                for _ in 0..6 { draw(&mut run, SIZE, vec![], gap / 6.); std::thread::sleep(Duration::from_millis(10)); }
            }
            assert!(wait(&mut run, "written", settled));
            assert_eq!(numbers(&path), want, "gap {gap}");
        }
    }
    // Two rows one after the other are two deletions.
    let (three, one) = (close_at(&mut run, 3), close_at(&mut run, 1));
    draw(&mut run, SIZE, vec![], 1.);
    for at in [three, one] { for down in [true, false] { draw(&mut run, SIZE, vec![Event::PointerMoved(at), press(at, down)], 0.02); } }
    assert!(wait(&mut run, "written", settled));
    assert_eq!(numbers(&path), [2]);
}

/// The button went down on ×. `Undo` is there when it comes up, and does not take that click.
#[test]
fn delete_undo_takes_no_click_from_before() {
    let root = TempDir::new("del_before");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    open_list(&mut run);
    let at = close_at(&mut run, 1);
    let c = run.ctx.clone();
    draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 1.);
    draw(&mut run, SIZE, vec![press(at, true)], 0.02);
    let id = run.app.active_recordings().unwrap()[1].id.clone();
    run.app.delete_recording(&c, &id, ActionSource::program());
    for _ in 0..40 { draw(&mut run, SIZE, vec![], 0.02); }
    assert!(wait(&mut run, "written", settled));
    draw(&mut run, SIZE, vec![press(at, false)], 0.02);
    for _ in 0..5 { draw(&mut run, SIZE, vec![], 0.02); }
    assert!(wait(&mut run, "written", settled));
    assert_eq!(numbers(&path), [2]);
}

/// A new recording pushes the rows of a long list down. × under a resting pointer is another one now.
#[test]
fn delete_waits_after_rows_moved() {
    let root = TempDir::new("del_moved");
    let (mut run, path, _) = opened(&root, &[(1000, true); 50]);
    open_list(&mut run);
    let at = close_at(&mut run, 40);
    draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 1.);
    record(&path, 1000, true);
    let begun = Instant::now();
    while run.app.active_recordings().unwrap().len() == 50 { assert!(begun.elapsed().as_secs() < 20); draw(&mut run, SIZE, vec![], 0.); std::thread::sleep(Duration::from_millis(5)); }
    for (gap, want) in [(0.1, 51), (1., 50)] {
        draw(&mut run, SIZE, vec![], gap);
        draw(&mut run, SIZE, vec![press(at, true)], 0.02);
        draw(&mut run, SIZE, vec![press(at, false)], 0.02);
        assert!(wait(&mut run, "written", settled));
        assert_eq!(numbers(&path).len(), want, "{gap} s after the move");
    }
}

/// The row that stood under the pointer when the button went down, or nothing. Never the one that is
/// there when it comes up.
#[test]
fn delete_when_rows_move_under_the_button() {
    for before_press in [true, false] {
        let root = TempDir::new("del_under");
        let (mut run, path, _) = opened(&root, &[(1000, true); 50]);
        open_list(&mut run);
        let at = close_at(&mut run, 40);
        draw(&mut run, SIZE, vec![Event::PointerMoved(at)], 1.);
        draw(&mut run, SIZE, vec![], 1.);
        if !before_press { draw(&mut run, SIZE, vec![press(at, true)], 0.02); }
        record(&path, 1000, true);
        // The frame that brings the row also brings the press.
        let c = run.ctx.clone();
        let begun = Instant::now();
        while run.app.active_recordings().unwrap().len() == 50 { assert!(begun.elapsed().as_secs() < 20); run.app.poll_recordings(&c); std::thread::sleep(Duration::from_millis(5)); }
        if before_press { draw(&mut run, SIZE, vec![press(at, true)], 0.02); }
        draw(&mut run, SIZE, vec![press(at, false)], 0.02);
        assert!(wait(&mut run, "written", settled));
        let left = actions::list(&path).unwrap();
        assert_eq!(left.len(), 51, "nothing goes right after a move, before {before_press}");
        // Held long enough: the row of the press goes.
        if !before_press { continue; }
        draw(&mut run, SIZE, vec![], 1.);
        draw(&mut run, SIZE, vec![press(at, true)], 0.02);
        draw(&mut run, SIZE, vec![press(at, false)], 0.02);
        assert!(wait(&mut run, "written", settled));
        assert!(actions::list(&path).unwrap().iter().any(|r| r.number == 40), "40 stands one lower now");
        assert!(!numbers(&path).contains(&41), "41 is under the pointer since a second");
    }
}

/// A refused Undo says why once. The next key press goes on to the step before it, the row keeps its
/// `Undo`. The same for Redo. When nothing else is left the keys try it again.
#[test]
fn delete_refused_undo_lets_older_steps_go() {
    let root = TempDir::new("del_pass");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    let readonly = |on: bool| { let mut p = std::fs::metadata(&path).unwrap().permissions(); #[allow(clippy::permissions_set_readonly_false)] p.set_readonly(on); std::fs::set_permissions(&path, p).unwrap(); };
    const NO_UNDO: &str = "⚠ 녹화를 되돌릴 수 없어요. 읽기 전용 파일이에요.";
    const NO_DELETE: &str = "⚠ 녹화를 지울 수 없어요. 읽기 전용 파일이에요.";
    let note = |run: &Run| run.app.takm_note.as_ref().map(|n| n.0.clone()).unwrap_or_default();
    assign(&mut run, 0, 0, 1);
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    readonly(true);
    undo(&mut run);
    assert_eq!(note(&run), NO_UNDO);
    assert!(run.app.views[0].marker_dirty());
    undo(&mut run);
    assert!(!run.app.views[0].marker_dirty(), "the marker edit goes back");
    assert_eq!(run.app.history.kinds(), ["Recording"]);
    open_list(&mut run);
    assert_eq!(shown(&mut run), ["Recording 2", "Recording 1 deleted"]);
    tap(&mut run, Key::Escape, 0);
    // Only this one is left: every press tries it and says why.
    for _ in 0..2 { run.app.takm_note = None; undo(&mut run); assert_eq!(note(&run), NO_UNDO); undo(&mut run); }
    readonly(false);
    undo(&mut run);
    if numbers(&path) == [2] { undo(&mut run); }
    assert_eq!(numbers(&path), [2, 1]);
    // Redo: first the recording, then the marker edit.
    assert_eq!(run.app.history.redo.len(), 2);
    readonly(true);
    redo(&mut run);
    assert_eq!(note(&run), NO_DELETE);
    assert_eq!(numbers(&path), [2, 1]);
    redo(&mut run);
    assert!(run.app.views[0].marker_dirty(), "the marker edit comes again: {}", notes(&run.app));
    readonly(false);
    redo(&mut run);
    if numbers(&path) == [2, 1] { redo(&mut run); }
    assert_eq!(numbers(&path), [2]);
    assert!(run.app.history.redo.is_empty());
}

/// A large take. A save, a part of the running recording and × want the file at the same time.
#[test]
fn delete_in_a_large_take_while_all_want_the_file() {
    for too_long in [true, false] {
        let root = TempDir::new("del_large");
        let dir = root.join("w");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("large.takm");
        std::fs::write(&path, tak_core::sample_tak::long_takm(40_000)).unwrap();
        println!("{} bytes", std::fs::metadata(&path).unwrap().len());
        let ids = [1000, 2000].map(|ms| record(&path, ms, true));
        let mut run = begin(&dir, "large.takm");
        assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)), "{:?} {:?} {}", run.app.error, run.app.active_rows().map(|r| r.map(<[_]>::len)), notes(&run.app));
        assert!(start(&mut run));
        assert!(wait(&mut run, "first part", |a| a.active_recordings().is_some_and(|r| r.len() == 3)));
        let own = actions::list(&path).unwrap()[0].id.clone();
        assign(&mut run, 0, 0, 1);
        assert!(run.app.views[0].marker_dirty(), "{}", notes(&run.app));
        open_list(&mut run);
        let at = close_at(&mut run, 1);
        let before = std::fs::read(&path).unwrap();
        let c = run.ctx.clone();
        let asked = Instant::now();
        let lock = takm::lock_path(&path).unwrap();
        let old = std::fs::read(&path).unwrap();
        println!("LOCK after {} ms, {} new bytes in between", asked.elapsed().as_millis(), old.len() - before.len());
        run.app.save_markers(&c, 0, false, false);
        click_at(&mut run, at);
        assert!(run.app.marker_saving(0) && run.app.recording_job());
        // The recorder has its next part ready by then. The clock of the app stands still from here on,
        // so its 20 s only run out where this test says so.
        let begun = Instant::now();
        while begun.elapsed().as_secs_f32() < 5.5 { draw(&mut run, SIZE, vec![], 0.); std::thread::sleep(Duration::from_millis(10)); }
        if too_long {
            draw(&mut run, SIZE, vec![], 21.);
            assert!(wait_still(&mut run, "refusal", settled), "{}", notes(&run.app));
            assert!(notes(&run.app).contains("⚠ 녹화를 지울 수 없어요.") && notes(&run.app).contains("진행 중인 작업이 끝난 뒤 다시 해 주세요."), "{}", notes(&run.app));
            assert_eq!(shown(&mut run).iter().filter(|t| t.contains("deleted")).count(), 0);
            assert_eq!(run.app.history.kinds(), ["MarkerEdit"]);
        }
        let now = std::fs::read(&path).unwrap();
        let at = now.iter().zip(&old).position(|(a, b)| a != b).unwrap_or(old.len().min(now.len()));
        assert!(now == old, "nobody writes without the lock: {} bytes, now {}, from {at}: {:?}", old.len(), now.len(), String::from_utf8_lossy(&now[at..now.len().min(at + 200)]));
        drop(lock);
        assert!(wait_still(&mut run, "all", |a| !a.marker_saving(0) && settled(a)));
        assert!(!run.app.views[0].marker_dirty(), "{}", notes(&run.app));
        assert_eq!(numbers(&path), if too_long { vec![3, 2, 1] } else { vec![3, 2] }, "{}", notes(&run.app));
        assert_eq!(holds(&path, &ids[0]), too_long);
        if too_long {
            let at = close_at(&mut run, 1);
            click_at(&mut run, at);
            assert!(wait(&mut run, "delete", settled));
            assert_eq!(numbers(&path), [3, 2]);
        }
        tap(&mut run, Key::Escape, 0);
        steps(&mut run, 3);
        assert!(run.app.action_log.on(), "{}", notes(&run.app));
        stop(&mut run);
        let raw = String::from_utf8(actions::read(&path, &own).unwrap()).unwrap();
        let seqs: Vec<u64> = raw.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["seq"].as_u64().unwrap()).collect();
        // A long event is cut into lines with one number.
        assert!(seqs[0] == 1 && seqs.windows(2).all(|w| w[0] <= w[1]) && actions::list(&path).unwrap()[0].complete);
        undo(&mut run);
        assert_eq!(numbers(&path), [3, 2, 1]);
        assign(&mut run, 0, 1, 0);
        save(&mut run);
        takm::verify_fixed(&path).unwrap();
    }
}

fn names(path: &Path) -> Vec<(usize, String)> { actions::list(path).unwrap().into_iter().map(|r| (r.number, r.id)).collect() }

/// Every labeled sample with its label, and all samples without one. How loose pieces are cut is no content.
fn labels(run: &Run, slot: usize) -> Vec<String> {
    let doc = run.app.views[slot].edit_document.as_ref().unwrap().lock().unwrap();
    let mut out: Vec<_> = doc.snapshot().tracks().flat_map(|t| { let l = t.label.map(|l| l.slot); t.samples.iter().map(move |s| format!("{l:?} {} {:?}", s.frame(), s.xyz().map(f32::to_bits))).collect::<Vec<_>>() }).collect();
    out.sort();
    out
}

/// Two copies of one take side by side. Every Ctrl+Z gives the state before the step, in both files.
#[test]
fn delete_in_two_files_random() {
    let done: Vec<usize> = tak_core::test_support::lanes(6, |lane| {
        let mut total = 0;
        for seed in (0..12u64).filter(|s| s % 6 == lane as u64) {
            let root = TempDir::new("del_two");
            let dir = root.join("w");
            takes(&dir);
            layout2(&dir);
            let paths = [dir.join("a.takm"), dir.join("two.takm")];
            let mut ids: Vec<(usize, usize, String)> = vec![];
            for (k, p) in paths.iter().enumerate() { for n in 1..5 { let id = record(p, n * 1000, true); ids.push((k, n as usize, id)); } }
            let mut run = begin(&dir, "a.takm");
            let c = run.ctx.clone();
            run.app.open_side(&c, paths[1].clone());
            run.settle(mods(0));
            steps(&mut run, 5);
            run.app.quiet();
            let slots: [usize; 2] = [0, run.app.views.iter().position(|v| v.path() == Some(paths[1].as_path())).unwrap()];
            for k in 0..2 { run.app.activate(slots[k]); assert!(wait(&mut run, "rows", |a| a.active_recordings().is_some_and(|r| r.len() == 4))); }
            assert!(wait(&mut run, "ids", |a| slots.iter().all(|&s| a.views[s].comments.id_pool.as_ref().is_some_and(|i| !i.is_empty()))));
            let mut x = (seed + 5).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut dice = |n: usize| { x ^= x << 13; x ^= x >> 7; x ^= x << 17; (x >> 20) as usize % n };
            type State = [(Vec<(usize, String)>, Vec<String>, Vec<String>); 2];
            let state = |run: &Run| -> State { std::array::from_fn(|k| (names(&paths[k]),
                run.app.views[slots[k]].comments.list.list().iter().map(|c| format!("{} {:?} {}-{}", c.id, c.markers, c.start, c.end)).collect(), labels(run, slots[k]))) };
            // The markers are only read in with the first edit.
            let alike = |a: &State, b: &State| (0..2).all(|k| a[k].0 == b[k].0 && a[k].1 == b[k].1 && (a[k].2.is_empty() || b[k].2.is_empty() || a[k].2 == b[k].2));
            let calm = |run: &mut Run| {
                assert!(wait(run, "calm", |a| settled(a) && a.views.iter().all(|v| v.comments.pending == 0 && v.edit_refresh.is_none()) && (0..MAX_VIEWS).all(|s| !a.marker_job_running(s) && !a.marker_saving(s))));
                steps(run, 2);
            };
            let base = run.app.history.undo.len();
            let (mut back, mut forth): (Vec<State>, Vec<State>) = (vec![], vec![]);
            let mut log = vec![];
            for step in 0..70 {
                let k = dice(2);
                let slot = slots[k];
                let op = dice(13);
                let now = state(&run);
                match op {
                    0..=2 => {
                        run.app.activate(slot);
                        steps(&mut run, 2);
                        if now[k].0.is_empty() { continue; }
                        let id = now[k].0[dice(now[k].0.len())].1.clone();
                        if !wait(&mut run, "listed", |a| a.active_recordings().is_some_and(|r| r.iter().any(|r| r.id == id))) { panic!("seed {seed} step {step} {log:?}"); }
                        run.app.delete_recording(&c, &id, ActionSource::program());
                        calm(&mut run);
                    }
                    3 => { let n = step as i64; run.app.add_comment(&c, slot, vec!["M".into()], n, n + 1); calm(&mut run); }
                    4 | 5 => { let (a, b) = [(0, 1), (1, 0), (0, 2)][dice(3)]; assign(&mut run, slot, a, b); calm(&mut run); }
                    6 | 7 => { if run.app.views[slot].marker_dirty() { run.app.save_markers(&c, slot, false, false); calm(&mut run); assert!(!run.app.views[slot].marker_dirty(), "seed {seed} step {step} {log:?} {}", notes(&run.app)); } }
                    8..=10 => {
                        if back.is_empty() { continue; }
                        tap(&mut run, Key::Z, CTRL); calm(&mut run);
                        log.push((step, k, op));
                        let want = back.pop().unwrap();
                        let got = state(&run);
                        assert!(alike(&got, &want), "seed {seed} step {step} undo {log:?} {}", notes(&run.app));
                        forth.push(now);
                        continue;
                    }
                    _ => {
                        if forth.is_empty() { continue; }
                        tap(&mut run, Key::Y, CTRL); calm(&mut run);
                        log.push((step, k, op));
                        let want = forth.pop().unwrap();
                        assert!(alike(&state(&run), &want), "seed {seed} step {step} redo {log:?} {}", notes(&run.app));
                        back.push(now);
                        continue;
                    }
                }
                log.push((step, k, op));
                let grown = run.app.history.undo.len() - base;
                if grown > back.len() { assert_eq!(grown, back.len() + 1, "seed {seed} step {step} {log:?}"); back.push(now); forth.clear(); }
                else { assert!(alike(&state(&run), &now), "seed {seed} step {step}: changed without a step {log:?}"); }
                total += 1;
                for (k, p) in paths.iter().enumerate() {
                    let there = names(p);
                    for (_, n, id) in ids.iter().filter(|i| i.0 == k) { assert_eq!(there.contains(&(*n, id.clone())), holds(p, id), "seed {seed} step {step}: bytes of {n}"); }
                    takm::verify_fixed(p).unwrap();
                }
            }
        }
        total
    });
    assert!(done.iter().sum::<usize>() > 300);
}

/// A conversion or a rename that runs goes first, and none starts while × waits. Neither takes a
/// recording from another file. Undo of a conversion keeps the deletion with its TAKM.
#[test]
fn delete_around_a_conversion_and_a_rename() {
    use crate::storage::file_ops::Op;
    let root = TempDir::new("del_other_work");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    let dir = path.parent().unwrap().to_owned();
    let c = run.ctx.clone();
    let other = dir.join("walk.tak");
    std::fs::write(&other, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    let away = dir.join("away.takm");
    std::fs::copy(&path, &away).unwrap();
    let copy = std::fs::read(&away).unwrap();

    // They run already: × waits for them.
    run.app.save_takm(&c, other.clone());
    assert!(run.app.takm_job.is_some(), "{}", notes(&run.app));
    run.app.delete_recording(&c, &ids[0], ActionSource::program());
    assert!(run.app.recording_job());
    assert!(wait(&mut run, "both", |a| a.takm_job.is_none() && settled(a)));
    assert!(dir.join("walk.takm").exists(), "{}", notes(&run.app));
    assert_eq!(numbers(&path), [2], "{}", notes(&run.app));
    undo(&mut run);
    assert_eq!(numbers(&path), [2, 1], "{}", notes(&run.app));
    let moved = dir.join("moved.takm");
    assert!(run.app.file_op(&c, Op::Rename { from: away.clone(), name: "moved".into() }), "{}", notes(&run.app));
    run.app.delete_recording(&c, &ids[0], ActionSource::program());
    assert!(run.app.recording_job());
    assert!(wait(&mut run, "both", |a| !a.file_working() && settled(a)));
    assert_eq!(numbers(&path), [2], "{}", notes(&run.app));
    assert!(!away.exists() && std::fs::read(&moved).unwrap() == copy, "the copy holds the same recordings and keeps them");
    // The rename ended last, so it goes back first.
    undo(&mut run);
    assert!(wait(&mut run, "name", |a| !a.file_working()));
    assert!(away.exists() && !moved.exists() && numbers(&path) == [2], "{}", notes(&run.app));
    undo(&mut run);
    assert_eq!(numbers(&path), [2, 1], "{}", notes(&run.app));

    // × runs: they are refused.
    let lock = takm::lock_path(&path).unwrap();
    run.app.delete_recording(&c, &ids[0], ActionSource::program());
    assert!(run.app.recording_job());
    assert!(!run.app.file_op(&c, Op::Rename { from: away.clone(), name: "moved".into() }));
    std::fs::remove_file(dir.join("walk.takm")).unwrap();
    run.app.save_takm(&c, other.clone());
    assert!(run.app.takm_job.is_none());
    drop(lock);
    assert!(wait(&mut run, "delete", settled));
    assert_eq!(numbers(&path), [2]);

    // A deletion in the converted file, back over the conversion and forth again.
    let mut run = begin(&dir, "walk.tak");
    let c = run.ctx.clone();
    let out = dir.join("walk.takm");
    assert!(wait(&mut run, "open", |a| a.view().data.is_some()));
    run.app.save_takm(&c, other.clone());
    assert!(wait(&mut run, "convert", |a| a.takm_job.is_none() && a.view().path() == Some(out.as_path())), "{}", notes(&run.app));
    steps(&mut run, 3);
    let id = record(&out, 1000, true);
    record(&out, 2000, true);
    assert!(wait(&mut run, "listed", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    assert_eq!(numbers(&out), [2], "{}", notes(&run.app));
    undo(&mut run);
    assert_eq!(numbers(&out), [2, 1], "{}", notes(&run.app));
    undo(&mut run);
    assert_eq!(run.app.view().path(), Some(other.as_path()), "{}", notes(&run.app));
    assert_eq!(numbers(&out), [2, 1]);
    redo(&mut run);
    assert_eq!(run.app.view().path(), Some(out.as_path()), "{}", notes(&run.app));
    redo(&mut run);
    assert_eq!(numbers(&out), [2], "{}", notes(&run.app));
    assert!(!holds(&out, &id));
}
