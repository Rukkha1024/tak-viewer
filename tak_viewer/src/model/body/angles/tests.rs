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
    assert_eq!(refused(lab.ask(&walk, Some(&other_day), None)), Some(Reason::Angles(Unavailable::StaticMismatch)));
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
