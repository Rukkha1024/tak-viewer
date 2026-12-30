use super::{export, parse};
use crate::sample_tak::{sample_full_body_tak, standing_marker};
use crate::tak::{read_take, uid_hex, Take};
use crate::test_support::{args, TempDir};
use serde_json::Value;

fn person() -> Take {
    let dir = TempDir::new("numbers_com");
    let path = dir.join("standing.tak");
    let bytes = sample_full_body_tak(140, |name, frame| {
        if frame == 90 || (frame == 40 && name == "LASI") { return None; }
        Some(standing_marker(name, 0.0))
    });
    std::fs::write(&path, bytes).unwrap();
    read_take(&path).unwrap()
}

fn row(take: &Take, frame: &str, extra: &[&str]) -> Value {
    let mut input = args(&["test.takm", "--display-com", "--frames", frame]);
    input.extend(args(extra));
    let (_, opts) = parse(&input).unwrap();
    let mut out = Vec::new();
    export(take, &opts, None, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

#[test]
fn missing_pelvis_is_only_a_turn_on_graph() {
    let take = person();
    let gap = row(&take, "40", &[]);
    assert_eq!(gap["facing"], Value::Null);
    assert_eq!(gap["graph_facing"], "Turning");
    let recorded = row(&take, "35", &[]);
    assert!(recorded["facing"].is_string());
    assert_eq!(recorded["facing"], recorded["graph_facing"]);
}

#[test]
fn centre_distinguishes_recorded_marker_fill_and_centre_fill() {
    let take = person();
    for (frame, expected) in [("35", "recorded"), ("40", "markers_filled"), ("90", "centre_filled")] {
        let sample = row(&take, frame, &[]);
        assert!(sample["display_com_8_xyz_mm"].is_array());
        assert_eq!(sample["display_com_8_source"], expected);
    }
}

#[test]
fn several_skeletons_explain_null_and_accept_name_or_uid() {
    let mut take = person();
    let mut other = take.assets[0].clone();
    other.uid = [44; 16];
    other.name = "Other".into();
    take.assets.push(other);
    let missing = row(&take, "35", &[]);
    assert_eq!(missing["display_com_8_unavailable"], "multiple_skeletons");
    let asset = &take.assets[0];
    for key in [asset.name.clone(), uid_hex(&asset.uid)] {
        let selected = row(&take, "35", &["--skeleton", &key]);
        assert_eq!(selected["display_com_8_source"], "recorded");
        assert_eq!(selected["display_com_8_unavailable"], Value::Null);
    }
}
