use super::*;
use crate::sample_tak::{sample_full_body_tak, standing_marker};

/// Pelvis markers of a person who faces `heading(frame)`, degrees from file +Z towards +X.
fn pelvis(frames: usize, heading: impl Fn(usize) -> f32) -> [Vec<[f64; 3]>; 2] {
    ["LASI", "RASI"].map(|name| {
        (0..frames)
            .map(|f| standing_marker(name, heading(f)).map(f64::from))
            .collect()
    })
}

fn rule([lasi, rasi]: &[Vec<[f64; 3]>; 2]) -> Option<Horizontal> {
    front_back(lasi, rasi)
}

#[test]
fn the_pelvis_names_the_front_back_axis_in_both_orientations() {
    for (heading, axis) in [
        (0.0, Horizontal::Z),
        (180.0, Horizontal::Z),
        (90.0, Horizontal::X),
        (-90.0, Horizontal::X),
        (15.0, Horizontal::Z),
        (105.0, Horizontal::X),
    ] {
        assert_eq!(rule(&pelvis(200, |_| heading)), Some(axis), "{heading}");
    }
}

#[test]
fn a_take_that_turns_back_halfway_keeps_its_axis() {
    for (start, axis) in [(0.0, Horizontal::Z), (90.0, Horizontal::X)] {
        let there_and_back = pelvis(400, |f| start + if f < 200 { 4.0 } else { 176.0 });
        assert_eq!(rule(&there_and_back), Some(axis));
        // With the turn itself, a tenth of the frames.
        let turning = pelvis(400, |f| start + (f as f32 - 180.0).clamp(0.0, 40.0) * 4.5);
        assert_eq!(rule(&turning), Some(axis));
    }
}

#[test]
fn a_diagonal_or_wandering_take_names_nothing() {
    for heading in [45.0, 135.0, 25.0, -65.0] {
        assert_eq!(rule(&pelvis(200, |_| heading)), None, "{heading}");
    }
    // The average line is on Z, but only 55 percent of the frames are near it.
    let sideways = |share: usize| pelvis(400, move |f| if f % 100 < share { 90.0 } else { 0.0 });
    assert_eq!(rule(&sideways(45)), None);
    assert_eq!(rule(&sideways(35)), Some(Horizontal::Z));
    assert_eq!(rule(&pelvis(360, |f| f as f32)), None, "all directions");
}

#[test]
fn frames_without_both_pelvis_markers_do_not_count() {
    let mut seen = pelvis(300, |f| if f < 60 { 0.0 } else { 45.0 });
    assert_eq!(rule(&seen), None);
    seen[0][60..].fill([f64::NAN; 3]);
    assert_eq!(rule(&seen), Some(Horizontal::Z));
    seen[1][40..].fill([f64::NAN; 3]);
    assert_eq!(rule(&seen), None, "40 frames are too few");
    seen[0].fill([f64::NAN; 3]);
    assert_eq!(rule(&seen), None);
    assert_eq!(front_back(&[], &[]), None);
    // One marker right above the other has no side.
    let above = [vec![[0.0, 1.0, 0.0]; 100], vec![[0.0, 1.2, 0.0]; 100]];
    assert_eq!(rule(&above), None);
}

#[test]
fn named_lanes_have_the_signs_of_the_lab_c3d_files() {
    let xyz = [1.0, 2.0, 3.0];
    let shown = |axis| com_lanes(axis).map(|lane| (lane.name, lane.value(xyz), lane.about));
    assert_eq!(
        shown(Some(Horizontal::X)),
        [
            ("AP", 1.0, "AP · C3D X"),
            ("ML", -3.0, "ML · C3D Y (−file Z)"),
            ("UD", 2.0, "UD · C3D Z (file Y)"),
        ]
    );
    assert_eq!(
        shown(Some(Horizontal::Z)),
        [
            ("AP", -3.0, "AP · C3D Y (−file Z)"),
            ("ML", 1.0, "ML · C3D X"),
            ("UD", 2.0, "UD · C3D Z (file Y)"),
        ]
    );
    assert_eq!(
        shown(None),
        [("X", 1.0, ""), ("Y", 2.0, ""), ("Z", 3.0, "")],
        "the file's own axes and signs"
    );
}

#[test]
fn facing_the_other_way_changes_no_name_and_no_sign() {
    for start in [0.0, 90.0] {
        let lanes = |heading| com_lanes(rule(&pelvis(200, |_| heading)));
        assert_eq!(lanes(start), lanes(start + 180.0));
        assert_ne!(lanes(start), com_lanes(None));
    }
}

/// Runs of equal facing: what and how many frames.
fn runs(pelvis: &[Vec<[f64; 3]>; 2], axis: Horizontal) -> Vec<(Facing, usize)> {
    facing(&pelvis[0], &pelvis[1], axis).chunk_by(|a, b| a == b).map(|run| (run[0], run.len())).collect()
}

#[test]
fn a_walk_there_and_back_is_two_passes_and_a_turn() {
    use Facing::*;
    // A turn of 180 degrees in 60 frames: 45 degrees are reached after 15.
    let walk = |start: f32| pelvis(400, move |f| start + (f as f32 - 169.5).clamp(0.0, 60.0) * 3.0);
    // Facing file +Z is facing C3D -Y.
    assert_eq!(runs(&walk(0.0), Horizontal::Z), [(Back, 185), (Turning, 30), (Along, 185)]);
    assert_eq!(runs(&walk(180.0), Horizontal::Z), [(Along, 185), (Turning, 30), (Back, 185)]);
    assert_eq!(runs(&walk(90.0), Horizontal::X), [(Along, 185), (Turning, 30), (Back, 185)]);
    assert_eq!(runs(&walk(-90.0), Horizontal::X), [(Back, 185), (Turning, 30), (Along, 185)]);
    // One way, however the pelvis sways.
    assert_eq!(runs(&pelvis(300, |f| 90.0 + 30.0 * (f as f32 / 15.0).sin()), Horizontal::X), [(Along, 300)]);
}

#[test]
fn a_stretch_under_30_frames_belongs_to_the_turn() {
    use Facing::*;
    let glance = |frames: usize| pelvis(300, move |f| if f < 100 { 90.0 } else if (120..120 + frames).contains(&f) { -90.0 } else { 0.0 });
    assert_eq!(runs(&glance(29), Horizontal::X), [(Along, 100), (Turning, 200)]);
    assert_eq!(runs(&glance(30), Horizontal::X), [(Along, 100), (Turning, 20), (Back, 30), (Turning, 150)]);
}

#[test]
fn a_hidden_pelvis_faces_nowhere() {
    use Facing::*;
    let mut walk = pelvis(200, |_| 90.0);
    walk[1][80..120].fill([f64::NAN; 3]);
    assert_eq!(runs(&walk, Horizontal::X), [(Along, 80), (Turning, 40), (Along, 80)]);
    walk[0].fill([f64::NAN; 3]);
    assert_eq!(runs(&walk, Horizontal::X), [(Turning, 200)]);
    let above = [vec![[0.0, 1.0, 0.0]; 100], vec![[0.0, 1.2, 0.0]; 100]];
    assert_eq!(runs(&above, Horizontal::X), [(Turning, 100)]);
}

/// From the bytes of a take: roles come from the Skeleton slots, never from track names.
#[test]
fn the_display_series_carries_the_axis_of_its_take() {
    use crate::biomech::display_com::display_series;
    for (heading, seen, axis) in [
        (90.0, true, Some(Horizontal::X)),
        (180.0, true, Some(Horizontal::Z)),
        (45.0, true, None),
        (0.0, false, None),
    ] {
        let dir = crate::test_support::TempDir::new("front_back_take");
        let path = dir.join("person.tak");
        let bytes = sample_full_body_tak(120, |name, _| {
            (seen || name != "RASI").then(|| standing_marker(name, heading))
        });
        std::fs::write(&path, bytes).unwrap();
        let mut take = crate::tak::read_take(&path).unwrap();
        for track in &mut take.trajectories {
            track.name = "renamed".into();
        }
        let series = display_series(&take, None, 1.0, &|| false).unwrap().unwrap();
        assert_eq!(series.front_back, axis, "{heading} {seen}");
        assert_eq!(series.facing.len(), if axis.is_some() { 120 } else { 0 });
        assert!(series.facing.iter().all(|&f| f == Facing::Along), "+X and file -Z are the C3D directions");
    }
}
