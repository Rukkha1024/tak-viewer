//! Final store review, viewer side. What a person meets.
use super::*;
use tak_core::takm::{self, actions};

/// Draws until it is so. The clock of the app goes as fast as the real one: its time limits must not
/// run out before a worker on a slow machine had that time.
pub(super) fn wait(run: &mut Run, what: &str, done: impl Fn(&TakViewerApp) -> bool) -> bool { wait_with(run, what, 1., done) }

/// The clock of the app stands still, however long the workers take.
pub(super) fn wait_still(run: &mut Run, what: &str, done: impl Fn(&TakViewerApp) -> bool) -> bool { wait_with(run, what, 0., done) }

fn wait_with(run: &mut Run, what: &str, speed: f64, done: impl Fn(&TakViewerApp) -> bool) -> bool {
    let start = Instant::now();
    let mut last = start;
    while !done(&run.app) {
        if start.elapsed().as_secs() > 60 { println!("gave up: {what}"); return false; }
        let now = Instant::now();
        run.frame(vec![], mods(0), (now - last).as_secs_f64() * speed);
        last = now;
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}
#[test]
#[ignore = "threaded repeat of the store suite"]
fn fs_shuffled() {
    tak_core::test_support::shuffled_threads(&mut [
        ("marker", fs_marker_edit_after_a_cut), ("save", fs_save_during_recording_then_go_on),
        ("quit", fs_quit_while_the_file_is_busy), ("gone", fs_recorder_after_the_file_is_gone),
        ("save as", fs_save_as_during_recording), ("original", fs_start_on_an_original),
        ("private", fs_private_fields), ("growth", fs_growth), ("full", fs_recorder_on_a_full_file),
        ("progress", fs_progress_after_a_cut), ("windows", fs_two_replay_windows),
        ("failure", fs_replay_window_cannot_save), ("limit", fs_recording_limit), ("space", fs_space_for_final_stop),
    ]);
}

#[test]
fn active_recordings_without_opening_watch() {
    let root = TempDir::new("recording_catalog");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("a.takm");
    for ext in ["tak", "c3d", "takm"] {
        assert_eq!(recording_file(path.with_extension(ext)).as_ref(), Some(&path));
    }
    let mut run = begin(&dir, "a.takm");
    assert!(wait(&mut run, "empty", |a| a.active_recordings() == Some(&[])));
    let mut other = actions::Recording::open(&path).unwrap();
    other.append(0, 321, b"{}\n").unwrap();
    assert!(wait(&mut run, "other window", |a| a.active_recordings().is_some_and(|rows|
        rows.len() == 1 && !rows[0].complete)));
    let state = run.app.live_view(&Default::default(), 0., &run.ctx).unwrap();
    let actual = &state["recordings"];
    println!("recordings={actual}");
    assert_eq!(*actual, serde_json::json!({"count":1, "items":[{
        "number":1,"id":other.id(),"start_ms":u64::from_str_radix(&other.id()[..16],16).unwrap(),
        "elapsed_ms":321,"complete":false
    }]}));
    other.finish(1, 640, b"{}\n").unwrap();
    assert!(wait(&mut run, "finished", |a| a.active_recordings().is_some_and(|rows|
        rows[0].complete && rows[0].elapsed_ms == 640)));
    assert!(start(&mut run));
    stop(&mut run);
    assert!(wait(&mut run, "local stop", |a| a.active_recordings().is_some_and(|rows|
        rows.len() == 2 && rows[0].complete && rows[0].number == 2 && rows[1].number == 1)));
    assert!(!run.app.action_log.recordings.list.open);
    run.app.new_layout_tab();
    assert!(run.app.active_recordings().is_none());
}

#[test]
fn active_recordings_many() {
    let root = TempDir::new("recording_many");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("b.takm");
    for i in 0..100 {
        actions::Recording::open(&path).unwrap().finish(0, i, b"{}\n").unwrap();
    }
    let now = Instant::now();
    let list = catalog::read(&path).unwrap();
    let elapsed = now.elapsed();
    assert_eq!(list.len(), 100);
    assert_eq!((list[0].number, list[99].number), (100, 1));
    println!("100 recordings, {} bytes, read {elapsed:?}", path.metadata().unwrap().len());
}

fn check_watch(run: &mut Run, path: &Path) {
    let newest = actions::list(path).unwrap().remove(0).id;
    assert!(wait(run, "newest", |a| a.newest_recording().is_some_and(|n| n.id.as_ref() == Some(&newest))));
    super::bar_tests::click_text(run, "Watch");
    let (saved, id) = run.app.action_log.recordings.played.pop().unwrap();
    assert!(std::fs::canonicalize(&saved).unwrap() == std::fs::canonicalize(path).unwrap());
    let id = id.unwrap();
    assert_eq!(id, newest);
    Recording::load_choice(&saved, None, Some(&format!("id={id}"))).unwrap();
}

pub(super) fn notes(app: &TakViewerApp) -> String {
    format!("note={:?} takm={:?} notice={:?} trouble={:?}", app.action_log.note.as_ref().map(|n| &n.0), app.takm_note.as_ref().map(|n| &n.0), app.notice, app.action_log.trouble())
}
pub(super) fn start(run: &mut Run) -> bool {
    let c = run.ctx.clone();
    run.app.toggle_action_log(&c);
    wait(run, "start", |a| a.action_log.converting.is_none() && (a.action_log.elapsed().is_some() || !a.action_log.on()));
    run.app.action_log.on()
}
pub(super) fn stop(run: &mut Run) {
    let c = run.ctx.clone();
    run.app.toggle_action_log(&c);
    wait(run, "stop", |a| a.action_log.finishing_paths().next().is_none());
}
pub(super) fn layout2(dir: &Path) -> PathBuf {
    let out = dir.join("two.takm");
    takm::write_v2_from_v1(&mut std::fs::File::create(&out).unwrap(), &std::fs::read(dir.join("a.takm")).unwrap()).unwrap();
    out
}

/// Record, stop, cut it in the replay window, go back to the viewer and fix a marker.
#[test]
fn fs_marker_edit_after_a_cut() {
    let mut bad = Vec::new();
    for case in ["nothing", "cut", "cut layout 2", "second window records"] {
        let root = TempDir::new("fs_cut"); let dir = root.join("w"); takes(&dir);
        let name = if case == "cut layout 2" { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        let mut run = begin(&dir, name);
        if case == "second window records" {
            let mut r = actions::Recording::open(&path).unwrap();
            r.finish(0, 5, b"{}\n").unwrap();
        } else {
            assert!(start(&mut run));
            stop(&mut run);
            if case != "nothing" {
                let id = actions::list(&path).unwrap()[0].id.clone();
                actions::write_edits(&path, &id, 1, b"40 seconds").unwrap();
            }
        }
        assign(&mut run, 0, 0, 1);
        let dirty = run.app.views[0].marker_dirty();
        println!("{case}: marker edit worked {dirty} · {}", notes(&run.app));
        if !dirty { bad.push(case); }
    }
    assert!(bad.is_empty(), "marker edit refused after: {bad:?}");
}

#[test]
fn fs_recording_limit() {
    for two in [false,true] {
        let root = TempDir::new("fs_limit"); let dir = root.join("w"); takes(&dir);
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        let mut run = begin(&dir,name);
        for large in [false,true] {
            assert!(start(&mut run));
            run.app.action_log.test_limit(128 << 10);
            steps(&mut run,4);
            for _ in 0..if large {1} else {600} {
                run.app.action_log.emit(ActionSource::program(), "marker_edit", "Changed markers",
                    json!({"markers":["M".repeat(if large {600_000} else {1024})]}));
            }
            assert!(wait(&mut run, "limit", |a| !a.action_log.on()));
            assert!(notes(&run.app).contains("녹화가 길어져"), "{}", notes(&run.app));
            let info = actions::list(&path).unwrap().remove(0);
            assert!(info.complete);
            let raw = actions::read(&path,&info.id).unwrap();
            assert!(raw.len() <= 128 << 10 && !String::from_utf8_lossy(&raw).contains("marker_part"));
            assert!(!Recording::load(&path,None).unwrap().timeline.cut);
            check_watch(&mut run,&path);
        }
        assert!(start(&mut run));
        stop(&mut run);
        assert_eq!(actions::list(&path).unwrap().len(),3);
    }
}

#[test]
fn fs_save_during_recording_then_go_on() {
    for two in [false, true] {
        let root = TempDir::new("fs_save"); let dir = root.join("w"); takes(&dir);
        // A resolved path differs from the opened one, as always on Windows.
        #[cfg(unix)] let dir = { std::os::unix::fs::symlink(&dir, root.join("link")).unwrap(); root.join("link") };
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        let mut run = begin(&dir, name);
        let c = run.ctx.clone();
        assert!(start(&mut run));
        assign(&mut run, 0, 0, 1);
        assert!(run.app.views[0].marker_dirty());
        run.app.save_markers(&c, 0, false, false);
        assert!(wait(&mut run, "save", |a| !a.marker_saving(0)));
        assert!(!run.app.views[0].marker_dirty(), "{}", notes(&run.app));
        std::thread::sleep(Duration::from_millis(5500));
        steps(&mut run, 3);
        undo(&mut run, false);
        assert!(run.app.views[0].marker_dirty(), "{}", notes(&run.app));
        run.app.save_markers(&c, 0, false, false);
        assert!(wait(&mut run, "save", |a| !a.marker_saving(0)));
        assert!(!run.app.views[0].marker_dirty(), "{}", notes(&run.app));
        assert!(run.app.action_log.on(), "the save ended the recording, {}", notes(&run.app));
        stop(&mut run);
        println!("two {two}: {} {:?}", notes(&run.app), actions::list(&path).unwrap());
        let info = actions::list(&path).unwrap().remove(0);
        assert!(info.complete);
        check_watch(&mut run, &path);
        let raw = String::from_utf8(actions::read(&path, &info.id).unwrap()).unwrap();
        assert!(raw.contains("this file") && !raw.contains(name), "rows after the save name another file");
        assert!(Recording::load(&path, None).unwrap().warning.is_empty());
    }
}

/// The app closes while the file is locked, for example by a long save of another window.
#[test]
fn fs_quit_while_the_file_is_busy() {
    let root = TempDir::new("fs_quit"); let dir = root.join("w"); takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    assert!(start(&mut run));
    std::thread::sleep(Duration::from_millis(5300));
    steps(&mut run, 3);
    std::thread::sleep(Duration::from_millis(300));
    let lock = takm::lock_path(&path).unwrap();
    std::thread::sleep(Duration::from_millis(3000));
    steps(&mut run, 3);
    let t = Instant::now();
    let result = run.app.finish_action_log();
    println!("quit took {:?}: {result:?}", t.elapsed());
    let seen = actions::list(&path).unwrap();
    println!("in the file at that moment: {seen:?}");
    assert!(result.is_err() && !seen[0].complete);
    assert!(t.elapsed() >= Duration::from_secs(9));
    println!("watching it says: {}", Recording::load(&path, None).unwrap().warning);
    drop(lock);
}

/// The file goes away during a recording. Can the person record anything after that?
#[test]
fn fs_recorder_after_the_file_is_gone() {
    let root = TempDir::new("fs_gone"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    assert!(start(&mut run));
    std::fs::rename(dir.join("a.takm"), dir.join("moved.takm")).unwrap();
    let c = run.ctx.clone();
    run.app.toggle_action_log(&c);
    std::thread::sleep(Duration::from_millis(1500));
    steps(&mut run, 3);
    println!("after stop: {}", notes(&run.app));
    assert!(!notes(&run.app).contains("os error"));
    run.app.open_side(&c, dir.join("b.takm"));
    run.settle(mods(0));
    run.app.activate(1);
    assert!(wait(&mut run, "stop after move", |a| a.action_log.finishing_paths().next().is_none()));
    steps(&mut run, 3);
    let again = start(&mut run);
    println!("record b.takm: {again} · {}", notes(&run.app));
    assert!(again, "no recording is possible until the viewer is closed");
}

#[test]
fn fs_save_as_during_recording() {
    let root = TempDir::new("fs_as"); let dir = root.join("w"); takes(&dir);
    let mut run = begin(&dir, "a.takm");
    assert!(start(&mut run));
    std::thread::sleep(Duration::from_millis(5300));
    steps(&mut run, 3);
    std::thread::sleep(Duration::from_millis(300));
    assign(&mut run, 0, 0, 1);
    let out = dir.join("new.takm");
    let c = run.ctx.clone();
    let pick = out.clone();
    run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
    assert!(wait(&mut run, "save as", |a| !a.marker_saving(0)));
    steps(&mut run, 20);
    wait(&mut run, "stop", |a| a.action_log.finishing_paths().next().is_none());
    println!("path {:?} recording {} · {}", run.app.views[0].path(), run.app.action_log.on(), notes(&run.app));
    println!("old {:?}\nnew {:?}", actions::list(&dir.join("a.takm")).unwrap(), actions::list(&out).unwrap());
    assert!(!run.app.action_log.on());
    assert!(notes(&run.app).contains("녹화는 a.takm에 있어요."), "{}", notes(&run.app));
    assert!(actions::list(&dir.join("a.takm")).unwrap()[0].complete);
    check_watch(&mut run, &dir.join("a.takm"));
}

pub(super) fn plain(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join("walk.tak");
    std::fs::write(&p, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap();
    p
}

/// What happens to the original, and what the person reads.
#[test]
fn fs_start_on_an_original() {
    let root = TempDir::new("fs_tak");
    let raw = tak_core::sample_tak::sample_tak_for_label_walk();
    for case in ["fresh", "unsaved edit", "other sibling", "same sibling", "closed while converting", "read only", "second name", "undo", "undo then redo"] {
        let dir = root.join(case.replace(' ', "_"));
        let tak = plain(&dir);
        let out = dir.join("walk.takm");
        let when = std::fs::metadata(&tak).unwrap().modified().unwrap();
        let mut sibling = None;
        if case == "other sibling" {
            takm::write(&mut std::fs::File::create(&out).unwrap(), &tak_core::sample_tak::sample_tak_for_legs(), "walk.tak", "").unwrap();
            sibling = Some(std::fs::read(&out).unwrap());
        }
        if case == "same sibling" {
            takm::convert(&tak, None).unwrap();
            takm::append_events(&out, &[]).unwrap();
            sibling = Some(std::fs::read(&out).unwrap());
        }
        let mut run = begin(&dir, "walk.tak");
        let c = run.ctx.clone();
        if case == "unsaved edit" { assign(&mut run, 0, 0, 1); assert!(run.app.views[0].marker_dirty()); }
        let original_permissions = std::fs::metadata(&tak).unwrap().permissions();
        if case == "read only" {
            let mut permissions = original_permissions.clone();
            permissions.set_readonly(true);
            std::fs::set_permissions(&tak, permissions).unwrap();
        }
        if case == "second name" { std::fs::hard_link(&tak, dir.join("alias.tak")).unwrap(); }
        if case == "closed while converting" {
            run.app.toggle_action_log(&c);
            run.app.close_view(0);
            wait(&mut run, "convert", |a| a.action_log.converting.is_none());
        } else { start(&mut run); }
        steps(&mut run, 3);
        println!("{case}: recording {} view {:?} · {}", run.app.action_log.on(), run.app.views[0].path().and_then(|p| p.file_name().map(|n| n.to_owned())), notes(&run.app));
        if case == "read only" { std::fs::set_permissions(&tak, original_permissions).unwrap(); }
        if matches!(case, "read only" | "second name") { assert!(run.app.action_log.on(), "{}", notes(&run.app)); }
        if case == "other sibling" { assert!(notes(&run.app).contains("다른 폴더")); }
        if case.starts_with("undo") {
            assert!(run.app.action_log.on());
            std::thread::sleep(Duration::from_millis(100));
            undo(&mut run, false);
            wait(&mut run, "stop", |a| a.action_log.finishing_paths().next().is_none());
            println!("  after undo: recording {} view {:?} · {}", run.app.action_log.on(), run.app.views[0].path().map(|p| p.extension().map(|e| e.to_owned())), notes(&run.app));
            assert!(out.exists() && actions::list(&out).unwrap()[0].complete);
            if case.ends_with("redo") {
                undo(&mut run, true);
                assert!(takm::is_takm_path(run.app.views[0].path().unwrap()));
                assign(&mut run, 0, 0, 1);
                println!("  edit after redo: {} · {}", run.app.views[0].marker_dirty(), notes(&run.app));
            }
        } else if run.app.action_log.on() { stop(&mut run); }
        if let Some(old) = sibling { let now = std::fs::read(&out).unwrap(); assert!(case == "same sibling" || now == old, "sibling changed"); }
        assert!(std::fs::read(&tak).unwrap() == raw, "{case}: original bytes");
        assert_eq!(std::fs::metadata(&tak).unwrap().modified().unwrap(), when, "{case}: original time");
        if case == "unsaved edit" { assert!(run.app.views[0].marker_dirty(), "edits kept"); }
        println!("  files {:?}", std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
    }
}

/// A random session with secrets in every place a person can type, then every string that lands in the file.
#[test]
fn fs_private_fields() {
    use std::collections::{BTreeMap, BTreeSet};
    let root = TempDir::new("SECRETDIR"); let dir = root.join("SECRETUSER"); takes(&dir);
    std::fs::rename(dir.join("b.takm"), dir.join("OTHERPATIENT.takm")).unwrap();
    let mut rows = Vec::new();
    for seed in 1..=6u64 {
        let copy = dir.join(format!("own{seed}.takm"));
        std::fs::copy(dir.join("a.takm"), &copy).unwrap();
        let mut run = begin(&dir, copy.file_name().unwrap().to_str().unwrap());
        let c = run.ctx.clone();
        run.app.open_side(&c, dir.join("OTHERPATIENT.takm"));
        run.settle(mods(0));
        run.app.activate(0);
        assert!(start(&mut run));
        let key = { let m = &run.app.views[0].data.as_ref().unwrap().markers[1]; tak_core::edit::LabelKey { parent: m.parent.unwrap(), slot: m.slot.unwrap() } };
        assign(&mut run, 0, 0, 1);
        assert!(run.app.views[0].marker_dirty());
        run.app.change_definition(&c, 0, key, tak_core::edit::DefinitionEdit::Rename("TYPEDNAME".into()));
        steps(&mut run, 10);
        run.app.activate(1);
        assign(&mut run, 1, 0, 1);
        run.app.activate(0);
        run.app.log_ssh_failure("SECRETHOST", "connect", "SECRETDIAG /home/user/SECRETUSER");
        run.app.notice = Some("SECRETDIR message".into());
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        for _ in 0..60 {
            for (events, m) in crate::app::tests::action_random::any(&mut rng) { run.frame(events, m, 1. / 60.); }
            steps(&mut run, 1);
            if run.app.dirty_prompt.is_some() { run.app.dirty_prompt = None; }
        }
        if run.app.action_log.on() { stop(&mut run); }
        for info in actions::list(&copy).unwrap() {
            let raw = actions::read(&copy, &info.id).unwrap();
            let mut join = crate::model::action_replay::markers::Join::default();
            rows.extend(raw.split(|b| *b == b'\n').filter(|l| !l.is_empty()).filter_map(|l| join.push(serde_json::from_slice(l).unwrap())));
        }
    }
    let mut strings = BTreeMap::<String, BTreeSet<String>>::new();
    fn walk(v: &Value, at: &str, out: &mut BTreeMap<String, BTreeSet<String>>) {
        match v {
            Value::Object(m) => for (k, v) in m { let k = if k.parse::<u64>().is_ok() { "N" } else { k }; walk(v, &format!("{at}.{k}"), out); },
            Value::Array(a) => for v in a { walk(v, at, out); },
            Value::String(s) => { let set = out.entry(at.into()).or_default(); if set.len() < 60 { set.insert(s.chars().take(70).collect()); } }
            Value::Null => {}
            _ => { out.entry(at.into()).or_default(); }
        }
    }
    for r in &rows { walk(r, r["kind"].as_str().unwrap(), &mut strings); }
    println!("ROWS {}", rows.len());
    for (k, v) in &strings { println!("FIELD {k} {}", v.iter().take(12).cloned().collect::<Vec<_>>().join(" | ")); }
    let all = rows.iter().map(|r| r.to_string()).collect::<Vec<_>>().join("\n");
    for s in ["SECRETDIR", "SECRETUSER", "SECRETHOST", "SECRETDIAG", "OTHERPATIENT"] { assert!(!all.contains(s), "{s} left the computer: {}", all.lines().find(|l| l.contains(s)).unwrap()); }
    println!("other file name {} typed name {}", all.contains("OTHERPATIENT"), all.contains("TYPEDNAME"));
}

/// Stored bytes for a minute of steady work, and the size of one saved cut.
#[test]
fn fs_growth() {
    let root = TempDir::new("fs_growth"); let dir = root.join("w"); takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    let before = std::fs::metadata(&path).unwrap().len();
    assert!(start(&mut run));
    let t = Instant::now();
    let mut n = 0u32;
    while t.elapsed().as_secs() < 30 {
        n += 1;
        let a = n as f32 * 0.05;
        let at = Pos2::new(700. + 300. * a.sin(), 400. + 200. * (a * 1.3).cos());
        run.app.view_mut().cam.orbit(0.7, 0.3);
        run.frame(vec![egui::Event::PointerMoved(at)], mods(0), 1. / 60.);
        if n % 90 == 0 {
            let click = ActionSource::user(crate::model::action_source::By::Mouse, None).widget(Rect::from_min_size(at, Vec2::splat(30.)));
            run.app.action_log.emit(click, "menu", "Save", json!({}));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    stop(&mut run);
    let grew = std::fs::metadata(&path).unwrap().len() - before;
    println!("{n} frames, {} stored bytes per minute, full after {:.1} hours", grew * 2, (60 << 20) as f64 / (grew * 2) as f64 / 60.);
    let mut p = Player::new(&c, Recording::load(&path, None).unwrap());
    println!("{} actions", p.studio.actions().len());
    let size = std::fs::metadata(&path).unwrap().len();
    for k in 0..20 { assert!(p.studio.cut(500. + k as f64 * 700.)); p.dirty = Some(0.); p.save(); }
    p.finish();
    println!("one saved cut {} bytes, raw {}", (std::fs::metadata(&path).unwrap().len() - size) / 20, p.studio.encode().unwrap().len());
}

/// A full file: the recording ends with a plain reason and the next one is not blocked.
#[test]
fn fs_space_for_final_stop() {
    for two in [false,true] {
        let root = TempDir::new("fs_final_stop"); let dir = root.join("w"); takes(&dir);
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        let mut run = begin(&dir,name);
        assert!(start(&mut run));
        assert!(wait(&mut run, "first part", |_| !actions::list(&path).unwrap_or_default().is_empty()));
        let fixed = takm::fixed_len(&path).unwrap();
        let len = path.metadata().unwrap().len();
        let room = (60 << 20) + fixed - len - 4608;
        let mut lines = vec!["x".repeat(100*1024-2); (room / (100*1024)) as usize];
        lines.push("x".repeat((room % (100*1024)) as usize - 2));
        takm::append_lines(&path,&lines).unwrap();
        run.app.action_log.emit(ActionSource::program(), "marker_edit", "Changed markers",
            json!({"markers":["M".repeat(600_000)]}));
        assert!(wait(&mut run,"journal limit",|a|!a.action_log.on()));
        assert!(notes(&run.app).contains("녹화 공간이 꽉 차서"), "{}",notes(&run.app));
        assert!(actions::list(&path).unwrap()[0].complete);
        assert!(!Recording::load(&path,None).unwrap().timeline.cut);
    }
}

#[test]
fn fs_recorder_on_a_full_file() {
    let root = TempDir::new("fs_fullfile"); let dir = root.join("w"); takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    assert!(start(&mut run));
    std::thread::sleep(Duration::from_millis(5300));
    steps(&mut run, 3);
    std::thread::sleep(Duration::from_millis(300));
    let filler: Vec<String> = (0..620).map(|n| format!("@AR1,action,{:048x},{n},{n},part,zstd,5,{:064x},{},,", 5, 7, "A".repeat(100 << 10))).collect();
    takm::append_lines(&path, &filler).unwrap();
    run.app.toggle_action_log(&c);
    std::thread::sleep(Duration::from_secs(3));
    steps(&mut run, 3);
    println!("stopped: {}", notes(&run.app));
    let t = Instant::now();
    while run.app.action_log.finishing_paths().next().is_some() && t.elapsed().as_secs() < 10 { steps(&mut run, 1); }
    assert!(run.app.action_log.finishing_paths().next().is_none(), "still waiting for room");
    assert!(notes(&run.app).contains("녹화 공간이 꽉 차서"), "{}",notes(&run.app));
}

/// Progress from the open view and from an Explorer badge that was read before the recording.
#[test]
fn fs_progress_after_a_cut() {
    let mut bad = Vec::new();
    for case in ["view, nothing", "view, cut", "badge, recording", "badge, cut"] {
        let root = TempDir::new("fs_progress"); let dir = root.join("w"); takes(&dir);
        let path = dir.join("a.takm");
        let mut run = begin(&dir, "a.takm");
        let c = run.ctx.clone();
        use crate::storage::take_progress::{read_pick, State, Target};
        let mut pick = read_pick(path.clone(), State(Some(4))).unwrap();
        assert!(start(&mut run));
        stop(&mut run);
        if case.ends_with("cut") {
            let id = actions::list(&path).unwrap()[0].id.clone();
            actions::write_edits(&path, &id, 1, b"40 seconds").unwrap();
        }
        if case.starts_with("view") { pick.target = Target::Local(path.clone()); pick.stamp = None; }
        run.app.pick_progress(&c, pick);
        steps(&mut run, 1);
        wait(&mut run, "progress", |a| !a.progress_writing(&path));
        steps(&mut run, 3);
        let now = tak_core::tak::read_take(&path).unwrap().meta("Progress").map(str::to_owned);
        println!("{case}: progress in the file {now:?} · {}", notes(&run.app));
        if now.as_deref() != Some("4") { bad.push(case); }
    }
    assert!(bad.is_empty(), "Progress refused: {bad:?}");
}

pub(super) fn replay_sample(root: &Path, archive: bool) -> PathBuf {
    use std::fs;
    let mut raw = Vec::new();
    takm::write(&mut raw, &tak_core::sample_tak::sample_tak(), "demo.tak", "test").unwrap();
    let path = root.join(if archive { "two.takm" } else { "one.takm" });
    if archive {
        takm::write_v2_from_v1(&mut fs::File::create(&path).unwrap(), &raw).unwrap();
    } else { fs::write(&path, &raw).unwrap(); }
    path
}

fn unfinished_sample(path: &Path) -> actions::Recording {
    let mut rec = actions::Recording::open(path).unwrap();
    rec.append(0, 3000, br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"state","seq":2,"elapsed_ms":3000,"details":{}}
"#).unwrap();
    rec
}

#[test]
fn recording_snapshot_player_long() {
    let root = TempDir::new("player_long");
    let mut lines = String::from("{\"kind\":\"start\",\"seq\":1,\"elapsed_ms\":0,\"details\":{\"format\":2,\"state\":{}}}\n");
    for i in 2..=10001 {
        lines += &format!("{{\"kind\":\"step\",\"seq\":{i},\"elapsed_ms\":{},\"details\":{{}}}}\n", i*360);
    }
    for archive in [false, true] {
        let path = replay_sample(&root, archive);
        let mut rec = actions::Recording::open(&path).unwrap();
        rec.append(0, 3600360, lines.as_bytes()).unwrap();
        rec.finish(1, 5400000, b"{\"kind\":\"stop\",\"seq\":10002,\"elapsed_ms\":5400000,\"details\":{}}\n").unwrap();
        let mut times = Vec::new();
        for n in 1..=7 {
            let mut p = Player::new(&egui::Context::default(), Recording::load(&path, None).unwrap());
            assert!(p.studio.trim(0, n as f64 * 1000., 5400000.));
            p.dirty = Some(0.);
            let start = Instant::now();
            p.finish();
            times.push(start.elapsed());
            assert!(p.storage.is_empty(), "{}", p.storage);
        }
        times.sort();
        println!("90 min player archive={archive} median {:?}, all {times:?}", times[3]);
        assert_eq!(Recording::load(&path, None).unwrap().studio.output_len(), 5393000.);
    }
}

fn refusal_picture(ctx: &egui::Context, textures: &mut soft_render::Textures, player: &mut Player, name: &str) {
    let Some(out) = std::env::args_os().map(PathBuf::from).find(|p| p.ends_with(name)) else { return; };
    player.playing = false;
    player.at = 1500.;
    let start = Instant::now();
    for _ in 0..2 { render(ctx, textures, start, true, |c| player.present(c, None)); }
    let image = render(ctx, textures, start, true, |c| player.present(c, None));
    save(&out, &image);
}

#[test]
fn recording_snapshot_player() {
    use std::fs;
    let root = TempDir::new("player_growth");
    for archive in [false, true] {
        let path = replay_sample(&root, archive);
        let mut rec = unfinished_sample(&path);
        let ctx = egui::Context::default();
        let open = || Player::new(&ctx, Recording::load(&path, None).unwrap());
        let mut player = open();
        assert!(player.studio.trim(0, 1500., 3000.));
        player.dirty = Some(0.);
        let edit = player.studio.encode().unwrap();
        let unchanged = fs::read(&path).unwrap();
        let mut textures = soft_render::Textures::default();
        player.save();
        let start = Instant::now();
        while player.storage == "Saving edits…" {
            assert!(start.elapsed() < Duration::from_secs(60));
            player.writer.as_mut().unwrap().poll(&ctx, &mut player.storage);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(player.storage.contains("녹화 중이라"), "{}", player.storage);
        if archive { refusal_picture(&ctx, &mut textures, &mut player, "running.png"); }
        assert!(player.storage.contains("녹화가 끝난 뒤 녹화를 다시 열고 다시 편집해 주세요"));
        assert!(player.hold_failed_close(), "archive={archive} accepted live edit");
        assert!(player.storage.contains("녹화 중이라"), "{}", player.storage);
        assert!(player.writable);
        assert_eq!(player.studio.encode().unwrap(), edit);
        assert!(fs::read(&path).unwrap() == unchanged);
        rec.append(1, 6000, b"{\"kind\":\"state\",\"seq\":3,\"elapsed_ms\":6000,\"details\":{}}\n").unwrap();
        let before = fs::read(&path).unwrap();
        player.save();
        assert!(player.hold_failed_close(), "archive={archive} accepted stale edit");
        assert!(player.storage.contains("녹화가 끝난 뒤 녹화를 다시 열고 다시 편집해 주세요"), "{}", player.storage);
        assert_eq!(player.studio.encode().unwrap(), edit);
        assert!(fs::read(&path).unwrap() == before);
        if archive { refusal_picture(&ctx, &mut textures, &mut player, "growth.png"); }
        drop(player);
        rec.finish(2, 7000, b"{\"kind\":\"stop\",\"seq\":4,\"elapsed_ms\":7000,\"details\":{}}\n").unwrap();
        let mut live = open();
        assert_eq!(live.studio.output_len(), 7000.);
        assert!(live.storage.is_empty(), "{}", live.storage);
        takm::append_lines(&path, &["2026-01-01T00:00:00+00:00,add,5,M,1,2,,hello,1,,x,".into()]).unwrap();
        tak_core::edit::save::save_progress(&path, None, Some(4), None, None).unwrap();
        for end in [4000., 3000.] {
            assert!(live.studio.trim(0, 1500., end));
            live.dirty = Some(0.);
            live.save();
        }
        live.finish();
        assert!(live.storage.is_empty(), "{}", live.storage);
        assert_eq!(open().studio.output_len(), 1500.);
    }
}

#[test]
fn recording_snapshot_close_key() {
    let root = TempDir::new("close_key");
    takes(&root);
    let path = root.join("a.takm");
    let _rec = unfinished_sample(&path);
    let ctx = egui::Context::default();
    let mut player = Player::new(&ctx, Recording::load(&path, None).unwrap());
    assert!(player.studio.trim(0, 1500., 3000.));
    player.dirty = Some(0.);
    for first in [true, false] {
        let mut input = egui::RawInput::default();
        input.modifiers.ctrl = true;
        for _ in 0..if first { 2 } else { 1 } {
            input.events.push(egui::Event::Key { key:egui::Key::W, physical_key:None,
                pressed:true, repeat:false, modifiers:input.modifiers });
        }
        let out = ctx.run(input, |c| { player.present(c, None); player.close_input(c); });
        let cmds = &out.viewport_output[&egui::ViewportId::ROOT].commands;
        assert_eq!(cmds.iter().filter(|c| matches!(c,egui::ViewportCommand::CancelClose)).count(), usize::from(first));
        assert!(!cmds.iter().any(|c| matches!(c,egui::ViewportCommand::Close)));
    }
}

#[test]
fn recording_snapshot_claims() {
    use tak_core::test_support::{ChildGuard, child_test, coordination_root};
    use std::fs;
    const KEY: &str = "TAK_CLAIM_TEST";
    if std::env::var_os(KEY).is_none() {
        let root = TempDir::new("claims");
        let mut child = child_test(module_path!(), "recording_snapshot_claims");
        child.args(std::env::args_os().filter(|p| Path::new(p).extension().is_some_and(|e| e == "png")));
        ChildGuard(child.env(KEY, "1").env("TAK_TEST_COORDINATION_ROOT", &*root).spawn().unwrap()).assert_one_passed();
        return;
    }
    let root = coordination_root();
    let folder = root.join("tak_viewer_recordings_v1");
    fs::write(&folder, b"blocked").unwrap();
    let ctx = egui::Context::default();
    let mut textures = soft_render::Textures::default();
    let mut players = Vec::new();
    for archive in [false, true] {
        let path = replay_sample(&root, archive);
        drop(unfinished_sample(&path));
        let before = fs::read(&path).unwrap();
        let mut player = Player::new(&ctx, Recording::load(&path, None).unwrap());
        assert!(player.studio.trim(0, 1500., 3000.));
        player.dirty = Some(0.);
        let run = |token: Option<&str>| batch::execute(&path, Some("1"), Default::default(),
            Some(br#"[{"cut":1500},{"remove":0}]"#), token.is_none(), token);
        let preview = run(None).unwrap();
        for (reason, name) in [(actions::RECORDING_UNKNOWN, "folder.png"), (actions::RECORDING_RECENT, "recent.png")] {
            if reason == actions::RECORDING_RECENT {
                fs::remove_file(&folder).unwrap();
                fs::create_dir(&folder).unwrap();
            }
            assert!(run(preview["token"].as_str()).unwrap_err().starts_with(reason));
            assert!(player.hold_failed_close());
            assert!(player.storage.starts_with(reason), "{}", player.storage);
            if archive { refusal_picture(&ctx, &mut textures, &mut player, name); }
            assert!(fs::read(&path).unwrap() == before);
        }
        fs::remove_dir(&folder).unwrap();
        fs::write(&folder, b"blocked").unwrap();
        players.push((path, player));
    }
    fs::remove_file(&folder).unwrap();
    fs::create_dir(&folder).unwrap();
    std::thread::sleep(Duration::from_secs(34));
    for (path, mut player) in players {
        assert!(!player.hold_failed_close());
        assert!(player.storage.is_empty(), "{}", player.storage);
        assert_eq!(Recording::load(&path, None).unwrap().studio.output_len(), 1500.);
    }
}

#[test]
fn recording_snapshot_running() {
    use tak_core::test_support::{ChildGuard, child_test};
    use std::fs;
    const KEY: &str = "TAK_RUNNING_REPLAY_TEST";
    if let Some(path) = std::env::var_os(KEY) {
        let path = Path::new(&path);
        let mut player = Player::new(&egui::Context::default(), Recording::load(path, None).unwrap());
        assert!(player._in_use.is_some());
        let run = |token: Option<&str>| batch::execute(path, Some("1"), Default::default(),
            Some(br#"[{"cut":1500},{"remove":0}]"#), token.is_none(), token);
        let preview = run(None).unwrap();
        let reason = run(Some(preview["token"].as_str().unwrap())).unwrap_err();
        assert!(reason.contains("녹화 중이라"), "{reason}");
        assert!(player.studio.trim(0, 1500., 3000.));
        player.dirty = Some(0.);
        assert!(player.hold_failed_close());
        assert!(player.storage.contains("녹화 중이라"), "{}", player.storage);
        assert!(player.storage.contains("다시 닫으면 저장하지 못한 편집이 사라져요."));
        assert!(!player.hold_failed_close());
        return;
    }
    let root = TempDir::new("running_replay");
    for archive in [false, true] {
        let path = replay_sample(&root, archive);
        let mut rec = actions::Recording::open(&path).unwrap();
        // Synthetic clock outside the 30 s grace period. Only the recorder's claim can block.
        rec.append(0, 3600000, br#"{"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{}}}
{"kind":"state","seq":2,"elapsed_ms":3600000,"details":{}}
"#).unwrap();
        let before = fs::read(&path).unwrap();
        ChildGuard(child_test(module_path!(), "recording_snapshot_running").env(KEY, &path).spawn().unwrap()).assert_one_passed();
        let mut player = Player::new(&egui::Context::default(), Recording::load(&path, None).unwrap());
        assert!(player.studio.trim(0, 1500., 3000.));
        player.dirty = Some(0.);
        assert!(player.hold_failed_close());
        assert!(fs::read(&path).unwrap() == before);
        drop(rec); // Crash without a final part. Retry in the same player, still holding its claim.
        assert!(!player.hold_failed_close());
        assert!(player.storage.is_empty(), "{}", player.storage);
        assert_eq!(Recording::load(&path, None).unwrap().studio.output_len(), 1500.);
    }
}

/// Watch pressed twice: two replay windows on one recording, a change in each.
#[test]
fn fs_two_replay_windows() {
    let root = TempDir::new("fs_twice"); let dir = root.join("w"); takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    assert!(start(&mut run));
    std::thread::sleep(Duration::from_millis(1200));
    steps(&mut run, 3);
    stop(&mut run);
    let open = || Player::new(&c, Recording::load(&path, None).unwrap());
    let (mut a, mut b) = (open(), open());
    let full = a.studio.length();
    assert!(a.studio.trim(0, 0., 500.));
    a.dirty = Some(0.);
    a.finish();
    assert_eq!(open().studio.output_len(), 500.);
    assert!(b.studio.cut(800.));
    b.dirty = Some(0.);
    let bytes = std::fs::read(&path).unwrap();
    assert!(b.hold_failed_close());
    assert!(!b.hold_failed_close());
    assert_eq!(bytes, std::fs::read(&path).unwrap());
    let now = open().studio.output_len();
    println!("full {full}, first window 500, now {now}, second window says {:?}", b.storage);
    assert_eq!(now, 500.);
    assert_eq!(b.storage, actions::OTHER_WINDOW);
}

/// The file goes away before the replay window closes. Is the reason kept anywhere?
#[test]
fn fs_replay_window_cannot_save() {
    let root = TempDir::new("fs_norep"); let dir = root.join("w"); takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    let c = run.ctx.clone();
    assert!(start(&mut run));
    std::thread::sleep(Duration::from_millis(1200));
    steps(&mut run, 3);
    stop(&mut run);
    for case in ["gone", "read only", "locked", "full"] {
        let mut players = [false,true].map(|key| (key, Player::new(&c, Recording::load(&path, None).unwrap())));
        let permissions = path.metadata().unwrap().permissions();
        let _lock = (case == "locked").then(|| takm::lock_path(&path).unwrap());
        if case == "gone" { std::fs::rename(&path, dir.join("moved.takm")).unwrap(); }
        if case == "read only" {
            let mut p = permissions.clone(); p.set_readonly(true); std::fs::set_permissions(&path,p).unwrap();
        }
        if case == "full" {
            let lines = vec!["x".repeat(100 << 10); 620];
            takm::append_lines(&path, &lines).unwrap();
        }
        for (keyboard, a) in &mut players {
            assert!(a.studio.trim(0, 0., 500.));
            a.dirty = Some(0.);
            for first in [true,false] {
                let mut input = egui::RawInput::default();
                if *keyboard {
                    input.modifiers.ctrl = true;
                    input.events.push(egui::Event::Key { key:egui::Key::W, physical_key:None,
                        pressed:true, repeat:false, modifiers:input.modifiers });
                } else { input.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close); }
                let out = egui::Context::default().run(input, |ctx| { a.present(ctx, None); a.close_input(ctx); });
                let cmds = &out.viewport_output[&egui::ViewportId::ROOT].commands;
                assert_eq!(cmds.iter().any(|c|matches!(c,egui::ViewportCommand::CancelClose)), first, "{case}");
                if *keyboard && !first { assert!(cmds.iter().any(|c|matches!(c,egui::ViewportCommand::Close))); }
                assert!(a.storage.contains("편집 저장 실패"), "{case}: {}", a.storage);
            }
        }
        if case == "gone" { std::fs::rename(dir.join("moved.takm"), &path).unwrap(); }
        if case == "read only" { std::fs::set_permissions(&path, permissions).unwrap(); }
    }
}

/// Another program removes a recording while windows use the file.
#[test]
fn fs_remove_under_an_open_window() {
    use tak_core::edit::save::{remove_recordings, Refused};
    for (two, sealed) in [(false, false), (true, false), (true, true)] {
        let root = TempDir::new("fs_remove"); let dir = root.join("w"); takes(&dir);
        let name = if two { layout2(&dir); "two.takm" } else { "a.takm" };
        let path = dir.join(name);
        let mut run = begin(&dir, name);
        let c = run.ctx.clone();
        assert!(start(&mut run));
        assert!(wait(&mut run, "first part", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
        let ids = [actions::list(&path).unwrap()[0].id.clone()];
        assert_eq!(remove_recordings(&path, &ids, None, false).unwrap_err(), Refused::BeingMade(1));
        steps(&mut run, 3);
        stop(&mut run);
        let mut save = |run: &mut Run| {
            run.app.save_markers(&c, 0, false, false);
            assert!(wait(run, "save", |a| !a.marker_saving(0)));
        };
        assign(&mut run, 0, 0, 1);
        if sealed {
            save(&mut run);
            assert!(!run.app.views[0].marker_dirty());
            assign(&mut run, 0, 1, 0);
        }
        assert!(run.app.views[0].marker_dirty(), "{}", notes(&run.app));

        let mut player = Player::new(&egui::Context::default(), Recording::load(&path, None).unwrap());
        assert_eq!(remove_recordings(&path, &ids, None, false).unwrap_err(), Refused::BeingPlayed(1));
        player.finish();
        drop(player);
        remove_recordings(&path, &ids, None, false).unwrap();
        assert!(wait(&mut run, "list", |a| a.active_recordings() == Some(&[])));
        save(&mut run);
        let dirty = run.app.views[0].marker_dirty();
        println!("two {two} sealed {sealed}: edits still open {dirty} · {}", notes(&run.app));
        // Only a removal under the seal is a conflict. The edits then stay in the window.
        assert_eq!(dirty, sealed);
        assert!(actions::list(&path).unwrap().is_empty());
        assert!(!std::fs::read(&path).unwrap().windows(48).any(|w| w == ids[0].as_bytes()));
    }
}
