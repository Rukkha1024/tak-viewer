//! Deleting recordings while other files are worked on, copied or lost.
use super::*;
use tak_core::edit::save::remove_recordings;

fn readonly(path: &Path, on: bool) {
    let mut p = std::fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    p.set_readonly(on);
    std::fs::set_permissions(path, p).unwrap();
}

fn all_done(a: &TakViewerApp) -> bool {
    settled(a) && a.progress_job.is_none() && a.progress_batch.is_none() && a.takm_job.is_none() && a.takm_batch.is_none() && !a.file_working()
}

/// × while Progress is saved, for the open file or for several, and while several files are converted.
/// All of it is done, in both orders of the clicks as far as the second one is taken.
#[test]
fn delete_during_work_on_several_files() {
    use crate::storage::take_progress::{read_pick, State, Target};
    let progress = |path: &Path| tak_core::tak::read_take(path).unwrap().meta("Progress").map(str::to_owned);
    let root = TempDir::new("del_several");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true), (3000, true), (4000, true)]);
    let c = run.ctx.clone();
    for (n, row) in [false, true].into_iter().enumerate() {
        let state = State(Some(3 + n as i64));
        let mut pick = read_pick(path.clone(), state).unwrap();
        if !row { pick.target = Target::Local(path.clone()); pick.stamp = None; }
        run.app.pick_progress(&c, pick);
        assert!(run.app.progress_job.is_some());
        run.app.delete_recording(&c, &ids[n], ActionSource::program());
        assert!(wait(&mut run, "both", all_done));
        assert_eq!(progress(&path), Some((3 + n).to_string()), "row {row} {}", notes(&run.app));
        assert_eq!(numbers(&path).len(), 3 - n, "row {row} {}", notes(&run.app));
        steps(&mut run, 3);
    }
    let copies: Vec<_> = (0..5).map(|n| { let p = path.with_file_name(format!("n{n}.takm")); std::fs::copy(&path, &p).unwrap(); p }).collect();
    run.app.set_progress_many(&c, copies.iter().map(|p| read_pick(p.clone(), State(Some(2))).unwrap()).collect());
    run.app.delete_recording(&c, &ids[2], ActionSource::program());
    assert!(wait(&mut run, "both", all_done));
    for p in &copies { assert_eq!(progress(p).as_deref(), Some("2"), "{}", notes(&run.app)); assert_eq!(numbers(p), [4, 3]); }
    assert_eq!(numbers(&path), [4]);
    // The other way round it says so and changes nothing.
    let lock = takm::lock_path(&path).unwrap();
    run.app.delete_recording(&c, &ids[3], ActionSource::program());
    run.app.set_progress_many(&c, copies.iter().map(|p| read_pick(p.clone(), State(Some(1))).unwrap()).collect());
    assert!(run.app.progress_batch.is_none() && notes(&run.app).contains("진행 중인 작업이 끝난 뒤"), "{}", notes(&run.app));
    drop(lock);
    assert!(wait(&mut run, "delete", all_done));
    assert!(copies.iter().all(|p| progress(p).as_deref() == Some("2")) && numbers(&path).is_empty());
    undo(&mut run);
    assert_eq!(numbers(&path), [4]);
    steps(&mut run, 3);

    let taks: Vec<_> = (0..5).map(|n| { let p = path.with_file_name(format!("t{n}.tak")); std::fs::write(&p, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap(); p }).collect();
    run.app.save_takm_many(&c, taks.clone());
    run.app.delete_recording(&c, &ids[3], ActionSource::program());
    assert!(run.app.takm_batch.is_some() && run.app.recording_job());
    assert!(wait(&mut run, "both", all_done), "{}", notes(&run.app));
    assert!(taks.iter().all(|p| p.with_extension("takm").exists()) && numbers(&path).is_empty(), "{:?} {}", taks.iter().map(|p| p.with_extension("takm").exists()).collect::<Vec<_>>(), notes(&run.app));
}

/// New work after a refusal: the reason is said again before the keys go past the deletion. Of two
/// refused ones each gets its turn.
#[test]
fn delete_refusal_that_is_over() {
    let root = TempDir::new("del_over");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    assign(&mut run, 0, 0, 1);
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    readonly(&path, true);
    undo(&mut run);
    assert_eq!(numbers(&path), [2]);
    readonly(&path, false);
    assign(&mut run, 0, 1, 0);
    assert_eq!(run.app.history.kinds(), ["MarkerEdit", "Recording", "MarkerEdit"]);
    undo(&mut run);
    undo(&mut run);
    assert_eq!(numbers(&path), [2, 1], "{}", notes(&run.app));
    assert_eq!(run.app.history.kinds(), ["MarkerEdit"]);

    let root = TempDir::new("del_over_two");
    let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
    let c = run.ctx.clone();
    let two = path.with_file_name("copy.takm");
    std::fs::copy(&path, &two).unwrap();
    delete(&mut run, 1);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    run.app.open_side(&c, two.clone());
    run.settle(mods(0));
    steps(&mut run, 3);
    assert!(wait(&mut run, "rows", |a| a.view().path() == Some(two.as_path()) && a.active_recordings().is_some_and(|r| r.len() == 2)));
    run.app.quiet();
    delete(&mut run, 2);
    assert!(wait(&mut run, "delete", settled));
    tap(&mut run, Key::Escape, 0);
    for p in [&path, &two] { readonly(p, true); }
    for _ in 0..2 { undo(&mut run); }
    // The lower one is free, the upper one stays refused.
    readonly(&path, false);
    for _ in 0..3 { undo(&mut run); }
    assert_eq!((numbers(&path), numbers(&two)), (vec![2, 1], vec![1]), "{}", notes(&run.app));
    readonly(&two, false);
    for _ in 0..2 { undo(&mut run); }
    assert_eq!(numbers(&two), [2, 1], "{}", notes(&run.app));
}

/// A second window saw a recording go, then the file is lost. Its Save As from memory leaves the
/// recording out. One that came back before is there.
#[test]
fn delete_then_the_file_is_lost() {
    for back in [false, true] {
        let root = TempDir::new("del_lost");
        let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
        let mut other = begin(path.parent().unwrap(), "a.takm");
        assert!(wait(&mut other, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
        assign(&mut other, 0, 0, 1);
        delete(&mut run, 1);
        assert!(wait(&mut run, "delete", settled));
        assert!(wait(&mut other, "list", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
        if back {
            tap(&mut run, Key::Escape, 0);
            undo(&mut run);
            assert!(wait(&mut other, "list", |a| a.active_recordings().is_some_and(|r| r.len() == 2)));
        }
        assert!(wait(&mut other, "note", |_| actions::notices(&path).1.contains(&ids[0]) != back));
        std::fs::remove_file(&path).unwrap();
        let copy = path.with_file_name("copy.takm");
        let pick = copy.clone();
        let c = other.ctx.clone();
        other.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
        assert!(wait(&mut other, "save as", |a| !a.marker_saving(0)));
        assert_eq!(numbers(&copy), if back { vec![2, 1] } else { vec![2] }, "{}", notes(&other.app));
        assert_eq!(holds(&copy, &ids[0]), back);
        assert!(!other.app.views[0].marker_dirty());
    }
}

/// Two copies of one take have the same recordings. What leaves one file says nothing about the other,
/// in one window or two, and in whatever order they are looked at.
#[test]
fn delete_in_a_copy_only() {
    let cases: Vec<_> = ["copy", "first", "first, then the copy is looked at"].into_iter().flat_map(|case| [(case, false), (case, true)]).collect();
    tak_core::test_support::lanes(cases.len(), |n| {
        let (case, folder) = cases[n];
        let what = format!("{case}, other folder {folder}");
        let root = TempDir::new("del_copies");
        let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
        let c = run.ctx.clone();
        let two = if folder { root.join("other").join("a.takm") } else { path.with_file_name("copy.takm") };
        std::fs::create_dir_all(two.parent().unwrap()).unwrap();
        std::fs::copy(&path, &two).unwrap();
        // A file with the same bytes and time counts as the lost one under a new name.
        std::fs::File::options().write(true).open(&two).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap();
        assign(&mut run, 0, 0, 1);
        let look = |run: &mut Run, slot: usize, n: usize| {
            let file = run.app.views[slot].path().unwrap().to_owned();
            let before = actions::notices(&file).0;
            let other = run.app.active != slot;
            run.app.activate(slot);
            assert!(wait(run, "rows", |a| a.active_recordings().is_some_and(|r| r.len() == n)), "{what}");
            // Another view reads its file again. What it sees is noted right after the list.
            assert!(wait(run, "note", |_| { let (reads, gone) = actions::notices(&file); (!other || reads > before) && gone.contains(&ids[0]) == (n == 1) }), "{what}");
        };
        run.app.open_side(&c, two.clone());
        run.settle(mods(0));
        steps(&mut run, 3);
        let side = run.app.views.iter().position(|v| v.path() == Some(two.as_path())).unwrap();
        look(&mut run, side, 2);
        look(&mut run, 0, 2);
        // Another window deletes it.
        remove_recordings(if case == "copy" { &two } else { &path }, &ids[..1], None, false).unwrap();
        look(&mut run, 0, if case == "copy" { 2 } else { 1 });
        look(&mut run, side, if case == "copy" { 1 } else { 2 });
        if case == "first" { look(&mut run, 0, 1); }
        std::fs::remove_file(&path).unwrap();
        run.app.activate(0);
        steps(&mut run, 3);
        let out = root.join("saved.takm");
        let pick = out.clone();
        run.app.save_markers_to(&c, 0, Some(move |_: &TakViewerApp, _: usize| Some(pick)), false);
        assert!(wait(&mut run, "save as", |a| !a.marker_saving(0)));
        assert_eq!(numbers(&out), if case == "copy" { vec![2, 1] } else { vec![2] }, "{what} {}", notes(&run.app));
    });
}

/// Between two files of a conversion the deletion ends, and in that moment Progress is picked, for one
/// file or for several. The rest of the files is still made.
#[test]
fn delete_and_progress_between_two_conversions() {
    use crate::storage::take_progress::{read_pick, State};
    for many in [false, true] {
        let root = TempDir::new("del_between");
        let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true), (3000, true), (4000, true)]);
        let c = run.ctx.clone();
        let copies: Vec<_> = (0..if many { 4 } else { 1 }).map(|n| { let p = path.with_file_name(format!("n{n}.takm")); std::fs::copy(&path, &p).unwrap(); p }).collect();
        let taks: Vec<_> = (0..8).map(|n| { let p = path.with_file_name(format!("t{n}.tak")); std::fs::write(&p, tak_core::sample_tak::sample_tak_for_label_walk()).unwrap(); p }).collect();
        run.app.save_takm_many(&c, taks.clone());
        let (mut gone, mut picked, mut waited) = (0, 0, false);
        let begun = Instant::now();
        while run.app.takm_batch.is_some() {
            assert!(begun.elapsed().as_secs() < 60);
            if waited && !run.app.recording_job() && run.app.takm_job.is_none() {
                let picks: Vec<_> = copies.iter().map(|p| read_pick(p.clone(), State(Some(1 + gone as i64))).unwrap()).collect();
                if many { run.app.set_progress_many(&c, picks); } else { run.app.pick_progress(&c, picks.into_iter().next().unwrap()); }
                picked += usize::from(run.app.progress_job.is_some());
                waited = false;
            } else if gone < 4 && !waited && run.app.progress_job.is_none() && run.app.progress_batch.is_none() {
                run.app.delete_recording(&c, &ids[gone], ActionSource::program());
                gone += 1;
                waited = true;
            }
            steps(&mut run, 1);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(wait(&mut run, "end", all_done));
        let made: Vec<_> = taks.iter().map(|p| p.with_extension("takm").exists()).collect();
        println!("many {many}: deleted {gone}, picked {picked}");
        assert!(picked > 0, "that moment was met");
        assert!(made.iter().all(|m| *m), "many {many}, picked {picked}: {made:?} {}", notes(&run.app));
        for p in &copies { assert_ne!(tak_core::tak::read_take(p).unwrap().meta("Progress"), None); }
    }
}

/// A read that began before Undo ends after it, and the next one fails. The row is there in every frame.
#[test]
fn delete_undo_and_a_read_from_before() {
    use crate::app::history::watch::catalog::plan::{self, Step};
    for fails in [1, 3] {
        let root = TempDir::new("del_late_read");
        let (mut run, path, _) = opened(&root, &[(1000, true), (2000, true)]);
        assert!(wait(&mut run, "comments", |a| a.views[0].comments.target.is_some()));
        let (go, held) = std::sync::mpsc::channel();
        plan::set(&path, std::iter::once(Step::Hold(held)).chain((0..fails).map(|_| Step::Fail)));
        let c = run.ctx.clone();
        let listed = |a: &TakViewerApp| a.listed_recordings().unwrap().iter().map(|r| r.number).collect::<Vec<_>>();
        run.app.delete_recording(&c, &actions::list(&path).unwrap()[1].id, ActionSource::program());
        // This read sees the file without the row.
        assert!(wait(&mut run, "old read", |a| settled(a) && plan::log(&path).contains(&"read 1".into())));
        tap(&mut run, Key::Z, CTRL);
        assert!(wait(&mut run, "undo", settled));
        assert_eq!((numbers(&path), listed(&run.app)), (vec![2, 1], vec![2, 1]));
        go.send(()).unwrap();
        let begun = Instant::now();
        let mut after = 0;
        while after < 20 {
            assert!(begun.elapsed().as_secs() < 60, "{:?}", plan::log(&path));
            let log = plan::log(&path);
            after += usize::from(log.contains(&"read 2".into()) && log.last().unwrap() == "wait 1000");
            run.frame(vec![], mods(0), 1. / 60.);
            assert_eq!(listed(&run.app), [2, 1], "{:?}", plan::log(&path));
            std::thread::sleep(Duration::from_millis(2));
        }
        let log = plan::log(&path);
        let from = log.iter().position(|l| l == "failed").unwrap();
        let soon: Vec<_> = [50, 100, 200][..fails].iter().flat_map(|ms| ["failed".to_owned(), format!("wait {ms}")]).chain(["read 2".into(), "wait 1000".into()]).collect();
        assert_eq!(log[from..][..soon.len()], soon);
    }
}

/// A file that stays unreadable is said to be so, and is asked each second again.
#[test]
fn delete_then_the_file_stays_unreadable() {
    use crate::app::history::watch::catalog::plan::{self, Step};
    let root = TempDir::new("del_unreadable");
    let (mut run, path, ids) = opened(&root, &[(1000, true), (2000, true)]);
    // One more than needed: the look of each second can come just before the one that is asked for.
    plan::set(&path, (0..6).map(|_| Step::Fail));
    let c = run.ctx.clone();
    run.app.delete_recording(&c, &ids[0], ActionSource::program());
    assert!(wait(&mut run, "told", |a| a.active_rows().is_some_and(|r| r.is_err())));
    assert!(wait(&mut run, "read", |a| a.active_recordings().is_some_and(|r| r.len() == 1)));
    let waits: Vec<_> = plan::log(&path).into_iter().filter(|l| l.starts_with("wait")).skip_while(|l| l != "wait 50").collect();
    assert_eq!(waits[..5], ["wait 50", "wait 100", "wait 200", "wait 1000", "wait 1000"]);
}
