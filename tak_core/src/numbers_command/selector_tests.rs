use super::{export, parse};
use crate::tak::{uid_hex, MarkerKind, Take, Trajectory};
use crate::test_support::args;

fn fixture() -> Take {
    let trajectories = ["A", "B", "A,B", " A", "D", "D"].into_iter().enumerate()
        .map(|(i, name)| Trajectory {
            uid: [i as u8 + 1; 16], name: name.into(), parent_uid: None,
            slot_raw: None, slot: None, kind: MarkerKind::Template, asset_uid: None,
            frames: vec![0].into(), xyz: vec![[i as f32, 1.0, 2.0]].into(),
            raw16_sha256: String::new(), lenient_membership: false,
        }).collect();
    Take {
        path: "selectors.takm".into(), file_size: 0, metadata: vec![], frame_rate: 100.0,
        start_frame: 0, end_frame: 0, trajectories, assets: vec![], label_groups: vec![], label_groups_unread: false,
        plates: vec![], analog: vec![], device_sampling: vec![], device_names: vec![], warnings: vec![],
    }
}

fn row(flags: &[&str]) -> serde_json::Value {
    let mut input = vec!["selectors.takm"];
    input.extend_from_slice(flags);
    let input = args(&input);
    let (_, options) = parse(&input).unwrap();
    let mut out = Vec::new();
    export(&fixture(), &options, None, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

#[test]
fn literal_marker_before_csv_or_trim() {
    for literal in ["A,B", " A"] {
        let result = row(&["--markers", literal]);
        assert_eq!(result["markers"].as_array().unwrap().len(), 1);
        assert_eq!(result["markers"][0]["name"], literal);
    }
    let list = row(&["--markers", "B,D"]);
    assert_eq!(list["markers"].as_array().unwrap().len(), 3);
}

#[test]
fn uid_selects_one_duplicate_and_orders_measurements() {
    let uid = format!("uid:{}", uid_hex(&[6; 16]));
    let result = row(&["--markers", &uid, "--distance", &format!("{uid},A"),
                       "--angle", &format!("A,B,{uid}")]);
    assert_eq!(result["markers"].as_array().unwrap().len(), 1);
    assert_eq!(result["markers"][0]["uid_hex"], uid_hex(&[6; 16]));
    assert_eq!(result["distance_mm"], 5000.0);
    assert_eq!(result["angle_deg"], 180.0);
    for bad in ["D,A", "uid:bad,A", "uid:00000000000000000000000000000000,A"] {
        let input = args(&["selectors.takm", "--distance", bad]);
        if let Ok((_, options)) = parse(&input) {
            assert!(export(&fixture(), &options, None, std::io::sink()).is_err());
        }
    }
}
