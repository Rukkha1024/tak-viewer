use super::*;
use tak_core::sample_tak::{sample_full_body_static, sample_full_body_tak, sample_full_body_tak_with_inner, standing_marker};
use tak_core::test_support::TempDir;

struct Lab {
    dir: TempDir,
    statics: Statics,
    revisions: usize,
}

impl Lab {
    fn new(name: &str) -> Self {
        Self { dir: TempDir::new(name), statics: Statics::default(), revisions: 0 }
    }

    fn write(&self, name: &str, bytes: Vec<u8>) -> PathBuf {
        let path = self.dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    /// The walk after an edit that hides one marker.
    fn walk(&mut self, name: &str, hidden: &str) -> ViewData {
        self.edited(name, sample_full_body_tak(60, |marker, _| (marker != hidden).then(|| standing_marker(marker, 0.0))))
    }

    fn edited(&mut self, name: &str, bytes: Vec<u8>) -> ViewData {
        let path = self.write(name, bytes);
        let mut data = ViewData::build(tak_core::tak::read_take(&path).unwrap());
        self.revisions += 1;
        data.edit_revision = Some(tak_core::edit::EditDocument::unloaded(format!("edit {}", self.revisions).into()).revision());
        data
    }

    fn ask(&mut self, data: &ViewData, picked: Option<&Path>, earlier: Option<&Arc<Output>>) -> Answer {
        let picked = picked.map(|path| Arc::new(path.to_path_buf()));
        let request = Request {
            bars: false, file: 8, path: data.take.path.clone(), revision: data.edit_revision, selected: None,
            lookup: StaticLookup::new(picked, false), statics: 0,
        };
        calculate(data, &request, earlier.cloned(), &mut self.statics, &|| false).expect("not cancelled")
    }
}

fn values(output: &Output, side: usize, joint: usize) -> &Curves {
    output.joints[side][joint].as_ref().unwrap_or_else(|reason| panic!("{side} {joint}: {reason:?}"))
}

#[test]
fn auto_scale_tracks_the_take_and_marker_revision_without_retracking_on_selection() {
    let mut lab = Lab::new("angle_steps");
    let mut worker = Worker::default();
    let ctx = egui::Context::default();
    lab.write("000001_tsta_static.tak", sample_full_body_static());
    let quiet = Arc::new(lab.walk("000001_tsta_walk.tak", ""));
    let turn = || sample_full_body_tak(60, |name, i| {
        Some(standing_marker(name, if name.ends_with("HD") { 9. * i as f32 } else { 0. }))
    });
    let edit = Arc::new(lab.edited("000001_tsta_walk.tak", turn()));
    let other = Arc::new(lab.edited("000001_tsta_other.tak", turn()));
    let missing = Arc::new(lab.walk("000002_tsta_walk.tak", ""));
    let settle = |worker: &mut Worker, data: &Arc<ViewData>, auto: bool, previous, expected| {
        let input = || Input { bars: true, file: 1, data, selected: None, remote: false };
        assert_eq!(worker.auto_step(0, &input()), previous);
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        loop {
            worker.update(&ctx, std::array::from_fn(|slot| (slot == 0).then(input)), auto);
            if worker.ready(0, &input()) { break; }
            assert_eq!(worker.auto_step(0, &input()), previous);
            watchdog.pause(|| "angle step".into());
        }
        assert_eq!(worker.auto_step(0, &input()), expected);
        worker.speeds(0, &input(), 10).unwrap().ok().map(|frame| frame.0)
    };
    let initial = settle(&mut worker, &quiet, false, None, None);
    assert!(initial.is_some() && worker.scales.idle());
    assert_eq!(settle(&mut worker, &quiet, true, None, Some(100)), initial);
    settle(&mut worker, &edit, true, Some(100), Some(1600));
    assert_eq!(settle(&mut worker, &quiet, true, Some(1600), Some(100)), initial);
    settle(&mut worker, &other, true, None, Some(1600));
    assert_eq!(settle(&mut worker, &missing, true, None, None), None);
}

#[test]
fn an_edit_repeats_the_angles_and_not_the_static() {
    let mut lab = Lab::new("angle_edit");
    let still = lab.write("000001_tsta_static.tak", sample_full_body_static());
    let whole = lab.walk("000001_tsta_walk.tak", "");
    let first = lab.ask(&whole, None, None).unwrap();
    for (side, joint) in (0..2).flat_map(|side| (0..3).map(move |joint| (side, joint))) {
        let curves = values(&first, side, joint);
        assert_eq!((curves.lanes.each_ref().map(|lane| lane.letter), curves.unit), (["X", "Y", "Z"], "°"));
        assert!(curves.lanes.iter().all(|lane| lane.runs.len() == 1 && lane.runs[0].len() == 60), "{side} {joint}");
    }
    assert_eq!(lab.statics.reads, 1);

    let toeless = lab.walk("000001_tsta_walk.tak", "LTOE");
    let second = lab.ask(&toeless, None, Some(&first)).unwrap();
    assert_eq!(second.joints[0][2].as_ref().err(), Some(&Reason::Angles(Unavailable::NeverComplete)), "the edit counts");
    for joint in 0..3 {
        assert!(Arc::ptr_eq(first.joints[1][joint].as_ref().unwrap(), second.joints[1][joint].as_ref().unwrap()),
            "the other leg keeps its pictures: {joint}");
    }
    // The foot has a share in the side axis of its leg. Without it the pelvis carries the axis alone.
    for joint in [0, 1] {
        assert!(values(&second, 0, joint).lanes.iter().all(|lane| lane.runs.len() == 1 && lane.runs[0].len() == 60), "{joint}");
    }
    assert_eq!(lab.statics.reads, 1, "the calibration stays in memory");

    // A static that changed on disk is read again.
    let longer = sample_full_body_static().into_iter().chain([0; 4096]).collect();
    assert_eq!(lab.write("000001_tsta_static.tak", longer), still);
    lab.ask(&toeless, None, Some(&second)).unwrap();
    assert_eq!(lab.statics.reads, 2);
}

/// The list colors a joint button from an answer that is there. It never asks for one.
#[test]
fn missing_markers_come_from_the_answer_and_not_from_one_before_an_edit() {
    let mut lab = Lab::new("angle_missing");
    lab.write("000001_tsta_static.tak", sample_full_body_static());
    let gap = |from: u32| sample_full_body_tak(60, move |marker, frame| (marker != "LHEE" || !(from..20).contains(&frame)).then(|| standing_marker(marker, 0.0)));
    let walk = Arc::new(lab.edited("000001_tsta_walk.tak", gap(10)));
    let edited = Arc::new(lab.edited("000001_tsta_walk.tak", gap(15)));
    let alone = Arc::new(lab.walk("000002_tsta_walk.tak", "LHEE"));
    let ctx = egui::Context::default();
    let mut worker = Worker::default();
    fn input(file: usize, data: &Arc<ViewData>) -> Input<'_> {
        Input { bars: false, file, data, selected: None, remote: false }
    }
    let frame = |worker: &mut Worker, mut shown: Option<Input<'_>>| {
        worker.update(&ctx, std::array::from_fn(|slot| shown.take_if(|_| slot == 0)), false);
    };
    let settle = |worker: &mut Worker, file: usize, data: &Arc<ViewData>| {
        let watchdog = crate::platform::work_queue::TestWatchdog::new();
        loop {
            frame(worker, Some(input(file, data)));
            if worker.ready(0, &input(file, data)) { break; }
            watchdog.pause(|| "angles".into());
        }
    };
    let ankle = |worker: &Worker, file: usize, data: &Arc<ViewData>, frame: i64| {
        worker.missing(0, &input(file, data)).map(|missing| {
            assert!(missing.iter().flatten().enumerate().all(|(at, joint)| at == 2 || joint.stretches.is_empty()));
            missing[0][2].at(frame).join(" ")
        })
    };
    assert_eq!(ankle(&worker, 1, &walk, 12), None);
    assert!(worker.idle(), "asking for the names starts nothing");
    settle(&mut worker, 1, &walk);
    assert_eq!([9, 10, 19, 20].map(|at| ankle(&worker, 1, &walk, at).unwrap()), ["", "LHEE", "LHEE", ""]);
    assert_eq!(ankle(&worker, 2, &walk, 12), None, "another file");
    // The cell closed: the answer stays true until an edit.
    frame(&mut worker, None);
    assert_eq!(ankle(&worker, 1, &walk, 12).as_deref(), Some("LHEE"));
    assert_eq!(ankle(&worker, 1, &edited, 12), None, "nothing renews it");
    // A cell on screen: the earlier answer stays until the new one is there, so nothing flickers.
    frame(&mut worker, Some(input(1, &edited)));
    assert!(ankle(&worker, 1, &edited, 12).is_some());
    settle(&mut worker, 1, &edited);
    assert_eq!([12, 15].map(|at| ankle(&worker, 1, &edited, at).unwrap()), ["", "LHEE"]);
    // The same view shows another file for a while. The answer to the first one still counts.
    settle(&mut worker, 2, &walk);
    frame(&mut worker, None);
    assert_eq!(ankle(&worker, 1, &edited, 15).as_deref(), Some("LHEE"));
    // Another static: the earlier names go at once.
    settle(&mut worker, 1, &edited);
    worker.choose_static(&edited.take.path, lab.dir.join("gone_static.tak"));
    frame(&mut worker, Some(input(1, &edited)));
    assert_eq!(ankle(&worker, 1, &edited, 15), None);
    // No static of that day: no names, whatever is missing.
    settle(&mut worker, 3, &alone);
    assert_eq!(ankle(&worker, 3, &alone, 12), None);
}

/// Inner markers are extra ones of the user. The official set gives the angles without them.
#[test]
fn a_label_edit_of_an_inner_marker_keeps_every_picture() {
    let mut lab = Lab::new("angle_inner_edit");
    lab.write("000001_tsta_static.tak", sample_full_body_tak(20, |marker, _| Some(standing_marker(marker, 0.0))));
    let take = |gone: &'static str| sample_full_body_tak_with_inner(60, move |marker, _| (marker != gone).then(|| standing_marker(marker, 0.0)));
    let whole = lab.edited("000001_tsta_walk.tak", take(""));
    let first = lab.ask(&whole, None, None).unwrap();
    for gone in ["LKNE inner", "RANK inner", "LTHI"] {
        let edited = lab.edited("000001_tsta_walk.tak", take(gone));
        let second = lab.ask(&edited, None, Some(&first)).unwrap();
        for (side, joint) in (0..2).flat_map(|side| (0..3).map(move |joint| (side, joint))) {
            assert!(Arc::ptr_eq(first.joints[side][joint].as_ref().unwrap(), second.joints[side][joint].as_ref().unwrap()), "{gone}: {side} {joint}");
        }
    }
    assert_eq!(lab.statics.reads, 1, "the calibration stays in memory");
}

#[test]
fn the_static_of_the_folder_is_searched_until_there_is_one_and_a_pick_comes_first() {
    let mut lab = Lab::new("angle_search");
    let elsewhere = TempDir::new("angle_search_elsewhere");
    let walk = lab.walk("000001_tsta_walk.tak", "");
    let refused = |answer: Answer| answer.err();
    assert_eq!(refused(lab.ask(&walk, None, None)), Some(Reason::NoStatic));
    lab.write("000002_tsta_static.tak", sample_full_body_static());
    assert_eq!(refused(lab.ask(&walk, None, None)), Some(Reason::NoStatic), "another day");
    let other_day = lab.dir.join("000002_tsta_static.tak");
    assert!(lab.ask(&walk, Some(&other_day), None).is_ok(), "another day");
    let other_person = lab.write("000001_tstb_static.tak", sample_full_body_static());
    assert!(lab.ask(&walk, Some(&other_person), None).is_ok(), "another person");
    let picked = elsewhere.join("000001_tsta_static.tak");
    assert_eq!(refused(lab.ask(&walk, Some(&picked), None)), Some(Reason::StaticUnreadable), "a file that is gone");
    std::fs::write(&picked, b"no take").unwrap();
    assert_eq!(refused(lab.ask(&walk, Some(&picked), None)), Some(Reason::StaticUnreadable));
    std::fs::write(&picked, sample_full_body_static()).unwrap();
    assert!(lab.ask(&walk, Some(&picked), None).is_ok());
    lab.write("000001_tsta_static.tak", sample_full_body_static());
    assert!(lab.ask(&walk, None, None).is_ok(), "found once it is there");

    let unnamed = lab.walk("walk.tak", "");
    assert_eq!(refused(lab.ask(&unnamed, None, None)), Some(Reason::UnnamedTake));
    // Without a Skeleton no static helps.
    let mut bare = lab.walk("000003_tsta_walk.tak", "");
    bare.take.assets.clear();
    assert_eq!(refused(lab.ask(&bare, None, None)), Some(Reason::Angles(Unavailable::NoSkeleton)));
}

#[test]
fn a_pick_serves_the_takes_of_one_person_and_day_in_a_folder() {
    let mut worker = Worker::default();
    let walk = "/a/000004_tstb_walk_1.takm";
    worker.choose_static(Path::new(walk), "/s/000004_tstb_static.takm".into());
    let asked = |worker: &Worker, path: &str| {
        let mut data = crate::model::views::sample_data("test.takm", &["A"]);
        data.take.path = path.into();
        worker.request(&Input { bars: false, file: 1, data: &Arc::new(data), selected: None, remote: false })
    };
    assert!(worker.picked_static(Path::new("/a/000004_Tstb_walk_2.takm")).is_some());
    for other in ["/a/000005_tstb_walk_1.takm", "/a/000004_tstc_walk_1.takm", "/b/000004_tstb_walk_1.takm"] {
        assert!(worker.picked_static(Path::new(other)).is_none(), "{other}");
    }
    // A saved static asks for new angles, any other file does not.
    let before = asked(&worker, walk);
    worker.saved(Path::new(walk));
    assert!(asked(&worker, walk) == before);
    worker.saved(Path::new("/a/000004_tstb_Static_2.takm"));
    assert!(asked(&worker, walk) != before);
}

#[test]
fn angle_cells_and_anatomy_share_discovery_even_across_panes() {
    let worker = Worker::default();
    let data = Arc::new(crate::model::views::sample_data("recording.takm", &["A"]));
    let angle_lookup = |file| {
        worker.request(&Input { bars: false, file, data: &data, selected: None, remote: false }).lookup
    };
    assert!(angle_lookup(1) == angle_lookup(2));
    assert!(angle_lookup(2) == worker.static_lookup(&data.take, false));
}

#[test]
fn a_static_can_be_given_to_a_screenshot_or_bench_only() {
    let parse = |args: &[&str]| {
        let mut args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        static_argument(&mut args).map(|path| (path, args))
    };
    let left = |args: &[&str]| args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
    assert_eq!(parse(&["--bench", "--static", "s.takm", "a.takm"]), Ok((Some("s.takm".into()), left(&["--bench", "a.takm"]))));
    assert!(parse(&["--bench-paging", "600", "a.takm", "--static", "s.tak"]).is_ok_and(|(path, left)| path.is_some() && left.len() == 3));
    assert_eq!(parse(&["--bench", "a.takm"]), Ok((None, left(&["--bench", "a.takm"]))));
    for wrong in [&["--static", "s.takm"][..], &["--bench", "--static"], &["--bench", "--static", "--com"],
        &["--bench", "--static", "s.takm", "--static", "t.tak"]] {
        assert!(parse(wrong).is_err(), "{wrong:?}");
    }
}

#[test]
fn every_reason_is_one_short_korean_line_and_offers_a_static_only_when_one_can_help() {
    use Unavailable::*;
    let pick = [
        Reason::NoStatic, Reason::UnnamedTake, Reason::RemoteTake, Reason::StaticUnreadable, Reason::Angles(StaticSkeleton),
        Reason::Angles(StaticMismatch), Reason::Angles(StaticMarkers),
    ];
    let other = [
        Reason::Stopped, Reason::Angles(NoSkeleton), Reason::Angles(MultipleSkeletons), Reason::Angles(NeverComplete), Reason::Angles(Markers),
    ];
    assert_eq!(Reason::NoStatic.text(), "같은 날 static 파일이 없어 각도를 계산할 수 없어요.");
    for reason in &pick { assert!(matches!(reason.source(), Source::NoStatic(text) if text.contains("static")), "{reason:?}"); }
    for reason in &other { assert!(matches!(reason.source(), Source::Missing(_)), "{reason:?}"); }
    for reason in pick.into_iter().chain(other) {
        assert!(!reason.text().contains('\n') && reason.text().chars().count() < 45, "{reason:?}");
    }
}

#[test]
fn remembered_picks_are_used_and_cleared_back_to_the_folder_search() {
    let mut lab = Lab::new("angle_remembered");
    let auto = lab.write("000001_tsta_static.tak", sample_full_body_static());
    let picked = lab.write("000001_tsta_pick.tak", sample_full_body_static());
    let data = Arc::new(lab.walk("000001_tsta_walk.tak", ""));
    let key = person_key(&data.take.path);
    let mut worker = Worker::default();
    worker.set_static_picks([(key.clone(), picked.to_string_lossy().into_owned())]);
    assert_eq!(worker.picked_static(&data.take.path).as_deref(), Some(&picked));
    let input = Input { bars: false, file: 1, data: &data, selected: None, remote: false };
    let request = worker.request(&input);
    assert_eq!(request.lookup.resolve(&data.take).unwrap(), picked);
    assert!(calculate(&data, &request, None, &mut lab.statics, &|| false).unwrap().is_ok());
    worker.clear_static(&data.take.path);
    assert!(worker.picked_static(&data.take.path).is_none());
    assert!(!worker.picked.contains_key(&key));
    let request = worker.request(&Input { bars: false, file: 1, data: &data, selected: None, remote: false });
    assert_eq!(request.lookup.resolve(&data.take).unwrap(), auto.canonicalize().unwrap());
}

#[test]
fn typed_static_beats_a_remembered_pick_and_a_window_pick_beats_both() {
    let mut worker = Worker::default();
    let walk = Path::new("/a/000004_tstb_walk_1.takm");
    let remembered = PathBuf::from("/s/remembered.takm");
    let typed = PathBuf::from("/s/typed.takm");
    let window = PathBuf::from("/s/window.takm");
    worker.set_static_picks([(person_key(walk), remembered.to_string_lossy().into_owned())]);
    assert_eq!(worker.picked_static(walk).as_deref(), Some(&remembered));
    assert!(worker.picked_static(Path::new("/a/000005_tstb_walk_1.takm")).is_none());
    let typed_arc = Some(Arc::new(typed.clone()));
    assert_eq!(worker.chosen_static(walk, typed_arc.clone()).as_deref(), Some(&typed));
    worker.choose_static(walk, window.clone());
    assert_eq!(worker.chosen_static(walk, typed_arc.clone()).as_deref(), Some(&window));
    assert_eq!(worker.picked_static(walk).as_deref(), Some(&window));
    worker.clear_static(walk);
    assert_eq!(worker.chosen_static(walk, typed_arc).as_deref(), Some(&typed));
    assert_eq!(worker.chosen_static(walk, None), None);
}

#[test]
fn a_missing_remembered_static_keeps_the_reason_and_the_entry() {
    let mut lab = Lab::new("angle_remembered_gone");
    lab.write("000001_tsta_static.tak", sample_full_body_static());
    let data = Arc::new(lab.walk("000001_tsta_walk.tak", ""));
    let gone = lab.dir.join("gone_static.tak");
    let mut worker = Worker::default();
    worker.set_static_picks([(person_key(&data.take.path), gone.to_string_lossy().into_owned())]);
    let input = Input { bars: false, file: 1, data: &data, selected: None, remote: false };
    let request = worker.request(&input);
    let answer = calculate(&data, &request, None, &mut lab.statics, &|| false).unwrap();
    assert_eq!(answer.err(), Some(Reason::StaticUnreadable));
    assert_eq!(worker.picked_static(&data.take.path).as_deref(), Some(&gone));
}
