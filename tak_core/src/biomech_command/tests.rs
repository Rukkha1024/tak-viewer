use super::*;
use crate::biomech::cop::{
    command_test_take, command_test_take_two_plates, command_test_take_with_missing_block,
};
use crate::biomech::model::tests::{
    command_skeleton_pick, command_take as model_take, command_take_with_angle_gaps, SECOND_ASSET,
};
use crate::biomech::roles::MARKER_ROLES;
use crate::test_support::TempDir;
use serde_json::{json, Value};
use std::fs;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn in_folder(folder: &Path, words: &[&str], out: &mut Vec<u8>) -> Result<(), CommandError> {
    execute(&args(words), |name| folder.join(name), out)
}

#[test]
fn frames_take_first_colon_last_in_that_order_only() {
    for (text, first, last) in [
        ("-5:-1", -5, -1),
        ("7:7", 7, 7),
        ("+1:2", 1, 2),
        ("0:9223372036854775807", 0, i64::MAX),
    ] {
        let words = args(&["walk.tak", "--frames", text]);
        assert_eq!(parse(&words).unwrap().frames, Some(FrameRange { first, last }), "{text}");
    }
    for text in [":", "1:", ":1", "2:1", "-1:-5", " 1:2", "1 :2", "1:2 ", "1.0:2", "1-2", "0:9223372036854775808"] {
        let CommandError::Argument(reason) = parse(&args(&["walk.tak", "--frames", text])).unwrap_err() else {
            panic!("{text:?}")
        };
        assert_eq!(reason, "--frames 뒤에 시작:끝 순서로 프레임 번호를 써 주세요.", "{text:?}");
    }
}

#[test]
fn refuses_unknown_duplicate_and_empty_marker_designations_with_role_inventory() {
    for flags in [
        &["--marker", "MISS=some point"][..],
        &["--marker", "LKNE=one,LKNE=two"][..],
        &["--marker", "LKNE=one", "--marker", "LKNE=two"][..],
        &["--marker", "LKNE="][..],
        &["--marker", "LKNE= "][..],
    ] {
        let mut argv = args(&["walk.tak"]);
        argv.extend(args(flags));
        let CommandError::Argument(reason) = parse(&argv).unwrap_err() else {
            panic!()
        };
        let (_, valid) = reason.split_once("Valid role IDs: ").unwrap();
        assert_eq!(
            valid
                .strip_suffix('.')
                .unwrap()
                .split(", ")
                .collect::<Vec<_>>(),
            MARKER_ROLES.iter().map(|role| role.id).collect::<Vec<_>>()
        );
    }
}

#[test]
fn angles_require_static_even_with_marker_designations() {
    let scratch = TempDir::new("biomech_angles_require_static");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), model_take(false)).unwrap();
    let report = json_report(
        &scratch,
        &[
            walking,
            "--vars",
            "angles",
            "--marker",
            "LKNE_MED=left knee point,RKNE_MED=right knee point",
        ],
    );
    assert_eq!(report["schema"], "biomech/1");
    assert_eq!(report["inputs"]["static_trial"]["source"], "missing");
    let variables = report["variables"].as_array().unwrap();
    assert_eq!(variables.len(), 6);
    for variable in variables {
        assert_eq!(variable["available"], false);
        assert_eq!(variable["requires"]["static_trial"], true);
        assert_eq!(variable["requires"]["model"], true);
    }
}

#[test]
fn parses_all_flags_and_stdout_defaults() {
    let argv = args(&[
        "path with spaces.takm",
        "--skeleton",
        "Walking Skeleton",
        "--static",
        "still.TAK",
        "--knee-width-l",
        "90",
        "--knee-width-r",
        "91.2",
        "--ankle-width-l",
        "72",
        "--ankle-width-r",
        "73",
        "--mass",
        "65",
        "--height",
        "1.72",
        "--frames",
        "101:102",
        "--vars",
        "plate.grf, plate.cop.lab",
        "--rate",
        "analog",
        "--json",
        "my result.json",
    ]);
    let command = parse(&argv).unwrap();
    assert_eq!(command.file, "path with spaces.takm");
    assert_eq!(command.inputs.skeleton.as_deref(), Some("Walking Skeleton"));
    assert_eq!(command.static_file, Some("still.TAK"));
    assert_eq!(command.inputs.knee_width_mm, [Some(90.0), Some(91.2)]);
    assert_eq!(command.inputs.ankle_width_mm, [Some(72.0), Some(73.0)]);
    assert_eq!(command.inputs.body_mass_kg, Some(65.0));
    assert_eq!(command.inputs.height_m, Some(1.72));
    assert_eq!(
        command.frames,
        Some(FrameRange {
            first: 101,
            last: 102
        })
    );
    assert!(matches!(command.rate, Rate::Analog));
    assert_eq!(command.output, Some("my result.json"));
    let ids = |query| {
        select_variables(VARIABLES, query, false)
            .unwrap()
            .into_iter()
            .map(|spec| spec.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(command.vars), ["plate.cop.lab", "plate.grf"]);
    assert_eq!(ids(Some("cop")), ids(Some("center_of_pressure")));
    assert_eq!(ids(Some("plate.grf,plate.grf")), ["plate.grf"]);
    assert_eq!(ids(Some("joint_center")), ["model.joint.center"]);
    assert_eq!(ids(Some("segment_pose")), ["model.segment.pose"]);
    assert!(ids(None).contains(&"model.joint.center"));
    assert!(ids(None).contains(&"model.segment.pose"));
    assert!(!ids(None).contains(&"model.joint.medial"));
    assert_eq!(
        ids(Some("free_moment")),
        ["plate.free_moment", "combined.free_moment"]
    );
    for words in [&["in.tak"][..], &["in.tak", "--json"][..]] {
        let argv = args(words);
        let command = parse(&argv).unwrap();
        assert!(matches!(command.rate, Rate::Point));
        assert!(command.output.is_none());
        assert!(command.frames.is_none());
        assert!(command.vars.is_none());
    }
}

#[test]
fn rejects_bad_arguments_before_emitting_json() {
    let scratch = TempDir::new("biomech_bad_args");
    for words in [
        &[][..],
        &["--json"][..],
        &["x.txt"][..],
        &["x.tak", "y.tak"][..],
        &["x.tak", "--unknown"][..],
        &["x.tak", "--mass", "0"][..],
        &["x.tak", "--height", "NaN"][..],
        &["x.tak", "--height", "inf"][..],
        &["x.tak", "--knee-width-l", "-5"][..],
        &["x.tak", "--ankle-width-r", "--json"][..],
        &["x.tak", "--frames", "102:101"][..],
        &["x.tak", "--frames", "1:2:3"][..],
        &["x.tak", "--rate", "video"][..],
        &["x.tak", "--rate", "point", "--rate", "analog"][..],
        &["x.tak", "--json", "--json"][..],
        &["x.tak", "--json", ""][..],
        &["x.tak", "--static", "a.json"][..],
        &["x.tak", "--skeleton"][..],
        &["x.tak", "--skeleton", ""][..],
        &["x.tak", "--skeleton", "a", "--skeleton", "b"][..],
        &["x.tak", "--vars", "plate.grf,"][..],
        &["x.tak", "--vars", "cop,grf"][..],
    ] {
        let mut out = Vec::new();
        assert!(
            matches!(
                in_folder(&scratch, words, &mut out),
                Err(CommandError::Argument(_))
            ),
            "{words:?}"
        );
        assert!(out.is_empty(), "{words:?}");
    }
}

#[test]
fn refuses_take_extensions_and_repo_input_before_opening_source() {
    let scratch = TempDir::new("biomech_output_guard");
    for folder in ["apps", "input"] {
        fs::create_dir(scratch.join(folder)).unwrap();
    }
    for file in ["AGENTS.md", "apps/AGENTS.md"] {
        fs::write(scratch.join(file), "").unwrap();
    }
    let take = scratch.join("Original.TaK");
    fs::write(&take, b"original").unwrap();
    for output in [
        "Original.TaK",
        "existing.tAkM",
        "input/out.json",
        "apps/../input/out.json",
    ] {
        assert!(
            matches!(
                in_folder(&scratch, &["absent.tak", "--json", output], &mut Vec::new()),
                Err(CommandError::Argument(_))
            ),
            "{output}"
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&take, scratch.join("alias.json")).unwrap();
        std::os::unix::fs::symlink(scratch.join("input"), scratch.join("alias_dir")).unwrap();
        for output in ["alias.json", "alias_dir/out.json"] {
            assert!(matches!(
                check_output(&scratch.join(output)),
                Err(CommandError::Argument(_))
            ));
        }
    }
    #[cfg(windows)]
    for output in ["Original.TaK.", "Original.TaK ", "Original.TaK:data"] {
        assert!(output_is_take(Path::new(output)));
    }
    assert_eq!(fs::read(take).unwrap(), b"original");
    assert_eq!(fs::read_dir(scratch.join("input")).unwrap().count(), 0);
}

#[test]
fn reads_exact_plate_samples_and_preserves_missing_rows() {
    let scratch = TempDir::new("biomech_json");
    let tak_bytes = command_test_take(100);
    let original = scratch.join("recording.tak");
    fs::write(&original, &tak_bytes).unwrap();
    fs::write(scratch.join("calibration.tak"), &tak_bytes).unwrap();
    let mut legacy = Vec::new();
    takm::write(&mut legacy, &tak_bytes, "recording.tak", "2026-11-27").unwrap();
    let mut archived = Vec::new();
    takm::write_v2_from_v1(&mut archived, &legacy).unwrap();
    fs::write(scratch.join("legacy.takm"), &legacy).unwrap();
    fs::write(scratch.join("archive.takm"), &archived).unwrap();
    for (file, bytes) in [
        ("recording.tak", &tak_bytes),
        ("legacy.takm", &legacy),
        ("archive.takm", &archived),
    ] {
        let mut out = Vec::new();
        in_folder(
            &scratch,
            &[
                file,
                "--static",
                "calibration.tak",
                "--mass",
                "70",
                "--vars",
                "plate.cop.lab,combined.cop.lab",
                "--frames",
                "102:102",
                "--rate",
                "analog",
            ],
            &mut out,
        )
        .unwrap();
        let report: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(report["producer"]["name"], "tak_viewer");
        assert_eq!(report["schema"], "biomech/1");
        assert_eq!(
            report["source"]["file"],
            scratch.join(file).to_str().unwrap()
        );
        assert_eq!(report["source"]["frames"], json!({"first":101,"last":102}));
        assert_eq!(report["frames"], json!({"first":102,"last":102}));
        assert_eq!(report["marker_rate_hz"], 100.0);
        assert_eq!(report["rate"], "analog");
        assert_eq!(
            report["inputs"]["mass_kg"],
            json!({"value":70.0,"source":"typed","reason":null})
        );
        assert_eq!(report["inputs"]["static_trial"]["source"], "typed");
        assert_eq!(
            report["inputs"]["static_candidates"],
            json!([scratch.join("calibration.tak")])
        );
        assert_eq!(report["inputs"]["height_m"]["source"], "missing");
        let variables = report["variables"].as_array().unwrap();
        assert_eq!(variables.len(), 2);
        assert_eq!(variables[0]["id"], "plate.cop.lab");
        assert_eq!(variables[0]["requires"]["forceplate"], true);
        assert_eq!(variables[0]["available"], true, "{file} {report}");
        assert_eq!(variables[1]["available"], false);
        assert!(variables[1]["missing_reason"].is_string());
        let plate = &report["series"][0];
        assert_eq!(plate["owner"], "plate");
        assert_eq!(plate["plate_order"], 1);
        assert_eq!(plate["reference"]["rate_hz"], 1000.0);
        assert_eq!(plate["reference"]["samples_per_point_frame"], 10);
        let points = plate["reference"]["samples"].as_array().unwrap();
        assert_eq!(points.len(), 10);
        assert_eq!(points[0], json!({"frame":102,"subsample":0,"values":null}));
        assert_eq!(
            points[9],
            json!({"frame":102,"subsample":9,"values":[0.1,0.0,0.0]})
        );
        assert_eq!(report["series"][1]["owner"], "combined_plates");
        assert!(report["series"][1]["reference"].is_null());
        assert!(report["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| { warning["variable_id"] == "combined.cop.lab" }));
        assert_eq!(&fs::read(scratch.join(file)).unwrap(), bytes);
    }
}

#[test]
fn chosen_plates_give_the_output_of_a_take_with_only_those() {
    let scratch = TempDir::new("biomech_combine");
    fs::write(scratch.join("two.tak"), command_test_take_two_plates()).unwrap();
    let json = |words: &[&str]| {
        let mut out = Vec::new();
        in_folder(&scratch, &[&["two.tak", "--vars", "combined.cop.lab,combined.grf"], words].concat(), &mut out).map(|()| out)
    };
    let plain = json(&[]).unwrap();
    assert_eq!(json(&["--combine", "2,1"]).unwrap(), plain, "both plates of the take: the same bytes");
    assert!(serde_json::from_slice::<Value>(&plain).unwrap()["series"][0]["reference"].is_object());
    let Err(CommandError::Failure(why)) = json(&["--combine", "1,3"]) else { panic!("no plate 3") };
    assert!(why.contains("Detected #1 ") && why.contains(", #2 "), "{why}");
    for bad in ["1", "1,1", "0,1", "a,b", "1,,2"] {
        assert!(matches!(json(&["--combine", bad]), Err(CommandError::Argument(_))), "{bad}");
    }
}

#[test]
fn exports_sparse_plate_rows_and_one_structured_warning() {
    let scratch = TempDir::new("biomech_missing_plate_blocks");
    fs::write(
        scratch.join("fixture.tak"),
        command_test_take_with_missing_block(100, true),
    )
    .unwrap();
    let mut out = Vec::new();
    in_folder(
        &scratch,
        &[
            "fixture.tak",
            "--vars",
            "plate.cop.lab,plate.grf,plate.free_moment",
            "--rate",
            "analog",
        ],
        &mut out,
    )
    .unwrap();
    let report: Value = serde_json::from_slice(&out).unwrap();
    let warnings: Vec<_> = report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|warning| warning["code"] == "forceplate_missing_blocks")
        .collect();
    let [warning] = warnings.as_slice() else {
        panic!("expected one forceplate gap warning, got {warnings:?}");
    };
    assert_eq!(warning["plate_order"], 1);
    assert_eq!(warning["plate_name"], "AMTI 10820M");
    assert_eq!(warning["missing_frame_count"], 1);
    assert_eq!(warning["first_missing_frames"], json!([101]));
    assert!(warning["variable_id"].is_null());
    assert!(warning["message"].as_str().unwrap().contains("[101]"));
    let variables = report["variables"].as_array().unwrap();
    assert_eq!(variables.len(), 3);
    assert!(variables
        .iter()
        .all(|variable| variable["available"] == true));
    for row in report["series"].as_array().unwrap() {
        assert!(row["missing_reason"].is_null());
        for axes in ["reference", "tak"] {
            let samples = row[axes]["samples"].as_array().unwrap();
            assert_eq!(samples.len(), 20);
            for (subsample, sample) in samples[..10].iter().enumerate() {
                assert_eq!(
                    *sample,
                    json!({"frame":101,"subsample":subsample,"values":null})
                );
            }
            assert!(samples[11]["values"].is_array());
        }
    }
}

#[test]
fn exports_atomically_and_leaves_previous_output_on_failure() {
    let scratch = TempDir::new("biomech_export");
    fs::write(scratch.join("take.tak"), command_test_take(100)).unwrap();
    fs::write(scratch.join("wrong_rate.tak"), command_test_take(120)).unwrap();
    fs::write(scratch.join("out.json"), "previous").unwrap();
    let mut out = Vec::new();
    for (path, range) in [("absent.tak", "101:102"), ("wrong_rate.tak", "101:102")] {
        assert!(matches!(
            in_folder(
                &scratch,
                &[path, "--frames", range, "--json", "out.json"],
                &mut out
            ),
            Err(CommandError::Failure(_))
        ));
        assert_eq!(
            fs::read_to_string(scratch.join("out.json")).unwrap(),
            "previous"
        );
    }
    assert!(matches!(
        in_folder(
            &scratch,
            &["take.tak", "--frames", "100:101", "--json", "out.json"],
            &mut out
        ),
        Err(CommandError::Argument(_))
    ));
    assert_eq!(
        fs::read_to_string(scratch.join("out.json")).unwrap(),
        "previous"
    );
    assert!(matches!(
        in_folder(
            &scratch,
            &["take.tak", "--json", "absent_dir/out.json"],
            &mut out
        ),
        Err(CommandError::Failure(_))
    ));
    fs::create_dir(scratch.join("a_directory.json")).unwrap();
    assert!(matches!(
        in_folder(
            &scratch,
            &["take.tak", "--json", "a_directory.json"],
            &mut out
        ),
        Err(CommandError::Failure(_))
    ));
    in_folder(
        &scratch,
        &["take.tak", "--vars", "plate.cop.lab", "--json", "out.json"],
        &mut out,
    )
    .unwrap();
    assert!(out.is_empty());
    let report: Value =
        serde_json::from_slice(&fs::read(scratch.join("out.json")).unwrap()).unwrap();
    assert_eq!(report["rate"], "point");
    let samples = &report["series"][0]["reference"]["samples"];
    assert_eq!(
        samples[0],
        json!({"frame":101,"subsample":0,"values":[0.1,0.0,0.0]})
    );
    assert_eq!(samples[1], json!({"frame":102,"subsample":0,"values":null}));
    assert!(fs::read_dir(&scratch).unwrap().all(|entry| !entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .ends_with(".part")));
}

#[test]
fn a_new_registry_entry_appears_without_changing_the_command() {
    let scratch = TempDir::new("biomech_registry");
    let file = scratch.join("markers.tak");
    fs::write(&file, crate::sample_tak::sample_tak()).unwrap();
    let mut registry = VARIABLES.to_vec();
    registry.push(VariableSpec {
        id: "check.new_variable",
        group: VariableGroup::CenterOfMass,
        label: "New test variable",
        unit: "m",
        components: &["X"],
        requires: Requirements {
            static_trial: true,
            ..Requirements::default()
        },
        compute: VARIABLES[0].compute,
    });
    let selected = select_variables(&registry, Some("check.new_variable"), false).unwrap();
    let calculation = backend::calculate(&file, BiomechInputs::default(), None, &selected, None).unwrap();
    let report = serde_json::to_value(report(&file, &calculation, &selected, Rate::Point)).unwrap();
    let reason = report["inputs"]["static_trial"]["reason"].as_str().unwrap();
    assert!(reason.contains("Cannot read subject and day"));
    assert_eq!(
        report["variables"],
        json!([{
            "id":"check.new_variable","group":"center_of_mass","label":"New test variable","unit":"m",
            "components":["X"],"requires":{"static_trial":true,"forceplate":false,"model":false,"body_mass":false},
            "available":false,"missing_reason":reason
        }])
    );
    assert_eq!(report["series"], json!([]));
    assert!(report["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|warning| warning
            == &json!({
                "code":"variable_unavailable","message":reason,"variable_id":"check.new_variable"
            })));
}

#[test]
fn serializes_a_new_point_only_result_and_keeps_its_absolute_clock() {
    use crate::biomech::inputs::{Provenance, SampleClock, VariableSeries};

    static NEW: VariableSpec = VariableSpec {
        id: "check.point_only",
        group: VariableGroup::JointAngle,
        label: "New angle",
        unit: "deg",
        components: &["X"],
        requires: Requirements {
            static_trial: true,
            model: true,
            forceplate: false,
            body_mass: false,
        },
        compute: crate::biomech::registry::ComputeKey::Plate(
            crate::biomech::registry::PlateScope::PerPlate,
            crate::biomech::registry::PlateProduct::CopLab,
        ),
    };
    let scratch = TempDir::new("biomech_point_result");
    let file = scratch.join("markers.tak");
    fs::write(&file, crate::sample_tak::sample_tak()).unwrap();
    let selected = [&NEW];
    let frames = FrameRange {
        first: 101,
        last: 101,
    };
    let mut calculation =
        backend::calculate(&file, BiomechInputs::default(), Some(frames), &selected, None).unwrap();
    let mut point = Series::with_capacity(
        SampleClock {
            rate_hz: 100.0,
            first_frame: 100,
            samples_per_point_frame: 1,
        },
        1,
        3,
    );
    for angle in [20.0, 21.0, 22.0] {
        point.push(&[angle]);
    }
    calculation.results.variables.push(VariableResult {
        spec: &NEW,
        owner: VariableOwner::Trial,
        provenance: Provenance {
            method: "test method",
            plates: [].into(),
        },
        series: Ok(VariableSeries {
            reference: RateSeries {
                point: point.clone(),
                analog: point,
            },
            tak: None,
        }),
    });
    let point = serde_json::to_value(report(&file, &calculation, &selected, Rate::Point)).unwrap();
    assert_eq!(point["variables"][0]["available"], true);
    assert_eq!(point["series"][0]["owner"], "trial");
    assert_eq!(
        point["series"][0]["reference"]["samples"],
        json!([
            {"frame":101,"subsample":0,"values":[21.0]}
        ])
    );
    let analog =
        serde_json::to_value(report(&file, &calculation, &selected, Rate::Analog)).unwrap();
    assert_eq!(
        analog["variables"][0]["missing_reason"],
        "This rate is unavailable"
    );
    assert!(analog["series"][0]["reference"].is_null());
}

fn json_report(folder: &Path, words: &[&str]) -> Value {
    let mut out = Vec::new();
    in_folder(folder, words, &mut out).unwrap();
    serde_json::from_slice(&out).unwrap()
}

const SKELETON_WALK: &str = "000000_tsta_walk.tak";
const SKELETON_STATIC: &str = "000000_tsta_static.tak";
const SKELETON_COM: &str = "model.com.position";

mod recorded_day {
    use super::*;
    use crate::biomech::inputs::resolve_static;
    use crate::biomech::static_find::resolve_for_take;
    use crate::tak::{container::Container, nodes::utf16, read_take};

    const WALK: &str = "310102_test_walk.takm";
    const FIRST: &str = "310102_test_static.takm";
    const NEXT: &str = "310102_test_static_A.takm";

    fn write(folder: &Path, name: &str, offset_ms: Option<i64>, second: Option<&str>) -> PathBuf {
        let raw = command_skeleton_pick(name != WALK, "Primary", second);
        let mut streams = Container::parse(&raw)
            .unwrap()
            .read_named(&["Nodes.dat", "Channels.dat", "MetaData.dat"])
            .unwrap();
        if let Some(offset) = offset_ms {
            let midnight = crate::comments::unix_from_civil([2031, 1, 1, 15, 0, 0]) * 1000;
            let (_, meta) = streams.iter_mut()
                .find(|(key, _)| key == "MetaData.dat")
                .unwrap();
            let end = utf16("</properties>");
            assert!(meta.ends_with(&end));
            meta.truncate(meta.len() - end.len());
            meta.extend(utf16(&format!(
                "<property name=\"CaptureStart\" value=\"{}\"/></properties>",
                midnight + offset
            )));
        }
        let parts: Vec<_> = streams.iter_mut()
            .map(|(name, data)| (name.as_str(), std::mem::take(data)))
            .collect();
        let mut archive = Vec::new();
        let fixture = crate::sample_tak::cfb(&parts);
        crate::takm::write(&mut archive, &fixture, "fixture.tak", "2031-01-02").unwrap();
        let path = folder.join(name);
        fs::write(&path, archive).unwrap();
        path
    }

    #[test]
    fn skips_wrong_day_before_calibration() {
        let dir = TempDir::new("biomech_day_order");
        let walk = write(&dir, WALK, Some(0), None);
        let next = write(&dir, NEXT, Some(1000), None).canonicalize().unwrap();
        let args = [WALK, "--vars", "angles"];
        let mut control = json_report(&dir, &args);
        let angles = control["variables"].as_array().unwrap();
        assert_eq!(angles.len(), 6);
        assert!(angles.iter().all(|v| v["available"] == true));
        let first = write(&dir, FIRST, Some(-1), Some("Primary")).canonicalize().unwrap();
        let take = read_take(&walk).unwrap();
        assert_eq!(resolve_for_take(&take, None, false), Ok(next.clone()));
        let report = json_report(&dir, &args);
        assert_eq!(
            report["inputs"]["static_trial"],
            json!({"source":"from_static","value":next,"reason":null})
        );
        let selection = resolve_static(&walk, &BiomechInputs::default());
        assert_eq!(selection.path.value, Ok(next.clone()));
        assert_eq!(selection.search.unwrap().chosen.as_ref(), Some(&next));
        control["inputs"]["static_candidates"] = json!([first, next]);
        assert_eq!(report, control);
    }

    fn check_refusal(typed: bool) {
        let dir = TempDir::new("biomech_day_refusal");
        let walk = write(&dir, WALK, Some(0), None);
        let first = write(&dir, FIRST, Some(-1), None);
        let mut args = vec![WALK, "--vars", "angles"];
        let (source, candidate) = if typed {
            write(&dir, NEXT, Some(0), None);
            args.extend(["--static", FIRST]);
            ("typed", first.clone())
        } else {
            ("missing", first.canonicalize().unwrap())
        };
        let take = read_take(&walk).unwrap();
        let inputs = BiomechInputs {
            static_path: typed.then_some(first.clone()),
            ..Default::default()
        };
        let selection = resolve_static(&walk, &inputs);
        let reason = selection.path.value.as_ref().unwrap_err().clone();
        assert!(reason.contains("2031-01-02") && reason.contains("2031-01-01"));
        let resolved = resolve_for_take(&take, typed.then_some(first.as_path()), false);
        if typed {
            assert_eq!(resolved, Ok(first.clone()));
        } else {
            assert_eq!(resolved.unwrap_err().to_string(), reason);
        }
        let report = json_report(&dir, &args);
        assert_eq!(report["inputs"]["static_candidates"], json!([candidate]));
        assert_eq!(
            report["inputs"]["static_trial"],
            json!({"source":source,"value":null,"reason":reason})
        );
        assert_eq!(selection.path.value, Err(reason.clone()));
        assert_eq!(selection.search.is_none(), typed);
        if let Some(search) = selection.search {
            assert!(search.chosen.is_none());
            assert_eq!(search.reason, reason);
        }
        assert!(report["inputs"]["static_skeleton"].is_null());
        assert_eq!(report["series"], json!([]));
        let angles = report["variables"].as_array().unwrap();
        assert_eq!(angles.len(), 6);
        for angle in angles {
            assert_eq!(angle["available"], false);
            assert_eq!(angle["missing_reason"], reason);
        }
    }

    #[test]
    fn wrong_day_alone_leaves_angles_unavailable() {
        let dir = TempDir::new("biomech_day_controls");
        for (motion, still, second) in [
            (Some(0), Some(1), None),
            (None, Some(-1), None),
            (Some(0), None, None),
            (Some(0), Some(1), Some("Alternate")),
        ] {
            let walk = write(&dir, WALK, motion, second);
            let first = write(&dir, FIRST, still, None).canonicalize().unwrap();
            let take = read_take(&walk).unwrap();
            assert_eq!(resolve_for_take(&take, None, false), Ok(first.clone()));
            let report = json_report(&dir, &[WALK, "--vars", "angles"]);
            assert_eq!(
                report["inputs"]["static_trial"],
                json!({"source":"from_static","value":first,"reason":null})
            );
            assert_eq!(report["variables"][0]["available"], second.is_none());
            if second.is_some() {
                assert_eq!(report["skeleton_candidates"].as_array().unwrap().len(), 2);
                assert!(report["inputs"]["skeleton"]["value"].is_null());
                assert!(report["variables"][0]["missing_reason"]
                    .as_str().unwrap().contains("found 2"));
            }
        }
        check_refusal(false);
    }

    #[test]
    fn typed_wrong_day_never_falls_back() {
        let inputs = BiomechInputs {
            static_path: Some(PathBuf::new()),
            ..Default::default()
        };
        let selection = resolve_static(Path::new(WALK), &inputs);
        assert!(selection.search.is_none());
        assert_eq!(selection.path.value.unwrap_err(), "Typed static path is empty.");
        check_refusal(true);
    }
}

#[test]
fn ambiguous_walk_requires_a_pick_and_reports_frame_coverage() {
    let scratch = TempDir::new("biomech_skeleton_candidates");
    fs::write(
        scratch.join(SKELETON_WALK),
        command_skeleton_pick(false, "Primary", Some("Alternate")),
    )
    .unwrap();
    let selection = [SKELETON_WALK, "--vars", SKELETON_COM, "--frames", "105:105"];
    let report = json_report(&scratch, &selection);
    let candidates = report["skeleton_candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    for (candidate, name, frames) in [
        (&candidates[0], "Primary", 14),
        (&candidates[1], "Alternate", 13),
    ] {
        assert_eq!(candidate["asset_name"], name);
        assert_eq!(candidate["set_name"], "Conventional Full Body (39)");
        assert_eq!(candidate["declared_positive_slots"], 39);
        assert!(candidate["observed_positive_tracks"].as_u64().unwrap() > 0);
        assert_eq!(candidate["frames_with_any_set_track"], frames);
    }
    assert_eq!(
        report["inputs"]["skeleton"]["candidates"],
        report["skeleton_candidates"]
    );
    assert!(report["inputs"]["skeleton"]["value"].is_null());
    assert!(report["inputs"]["skeleton"]["source"].is_null());
    assert_eq!(report["variables"][0]["available"], false);
    assert!(report["variables"][0]["missing_reason"]
        .as_str()
        .unwrap()
        .contains("found 2"));

    let unknown = json_report(
        &scratch,
        &[&selection[..], &["--skeleton", "Absent"]].concat(),
    );
    assert_eq!(unknown["inputs"]["skeleton"]["source"], "user");
    assert!(unknown["inputs"]["skeleton"]["value"].is_null());
    assert_eq!(unknown["variables"][0]["available"], false);
    assert!(unknown["variables"][0]["missing_reason"]
        .as_str()
        .unwrap()
        .contains("was not found"));
}

#[test]
fn walking_name_and_uid_pick_only_the_selected_tracks() {
    let scratch = TempDir::new("biomech_skeleton_pick");
    for (name, is_static) in [(SKELETON_WALK, false), (SKELETON_STATIC, true)] {
        fs::write(
            scratch.join(name),
            command_skeleton_pick(is_static, "Primary", Some("Alternate")),
        )
        .unwrap();
    }
    let uid = crate::tak::uid_hex(&SECOND_ASSET);
    let select = |pick: &str| {
        json_report(
            &scratch,
            &[
                SKELETON_WALK,
                "--vars",
                SKELETON_COM,
                "--frames",
                "105:105",
                "--skeleton",
                pick,
                "--knee-width-l",
                "95",
                "--knee-width-r",
                "95",
                "--ankle-width-l",
                "95",
                "--ankle-width-r",
                "95",
                "--marker",
                "RHEE=RHEE",
            ],
        )
    };
    let by_name = select("Alternate");
    let by_uid = select(&uid.to_uppercase());
    assert_eq!(by_name, by_uid);
    assert_eq!(by_uid["inputs"]["skeleton"]["value"], uid);
    assert_eq!(by_uid["inputs"]["skeleton"]["source"], "user");
    assert_eq!(by_uid["inputs"]["static_skeleton"]["value"], uid);
    assert_eq!(by_uid["inputs"]["static_skeleton"]["source"], "same_name");
    let primary = select("Primary");
    for (report, lower_limit, upper_limit) in [(&primary, 0, 100), (&by_uid, 100, 200)] {
        let bindings = report["markers"]["bindings"].as_object().unwrap();
        for field in ["walking_uid", "static_uid"] {
            for key in ["LASI", "LKNE", "LTOE", "RHEE"] {
                let uid = bindings[key][field]
                    .as_str()
                    .unwrap_or_else(|| panic!("Missing {key} {field}: {}", bindings[key]));
                let first_byte = u8::from_str_radix(&uid[..2], 16).unwrap();
                assert!(
                    (lower_limit..upper_limit).contains(&first_byte),
                    "{key} {field} {uid}"
                );
            }
        }
        assert_eq!(
            report["variables"][0]["available"], true,
            "{}",
            report["variables"][0]
        );
        assert!(report["series"][0]["reference"]["samples"][0]["values"].is_array());
    }
    assert_ne!(primary["series"], by_uid["series"]);

    let foreign = json_report(
        &scratch,
        &[
            SKELETON_WALK,
            "--vars",
            SKELETON_COM,
            "--skeleton",
            "Primary",
            "--marker",
            "LTOE=other asset toe",
        ],
    );
    let toe = &foreign["markers"]["bindings"]["LTOE"];
    assert!(toe["walking_uid"].is_null() && toe["static_uid"].is_null());
}

#[test]
fn static_pairing_falls_back_to_sole_same_profile_and_refuses_ambiguity() {
    let scratch = TempDir::new("biomech_static_skeleton_pick");
    fs::write(
        scratch.join(SKELETON_WALK),
        command_skeleton_pick(false, "Primary", None),
    )
    .unwrap();
    let write_static = |names| {
        fs::write(
            scratch.join(SKELETON_STATIC),
            command_skeleton_pick(true, "Renamed", names),
        )
        .unwrap();
    };
    let run = || json_report(&scratch, &[SKELETON_WALK, "--vars", SKELETON_COM]);
    write_static(None);
    let renamed = run();
    assert_eq!(renamed["inputs"]["skeleton"]["source"], "only_match");
    let still = &renamed["inputs"]["static_skeleton"];
    assert_eq!(still["source"], "only_match");
    assert_eq!(still["candidates"][0]["asset_name"], "Renamed");
    assert_eq!(still["value"], still["candidates"][0]["asset_uid"]);
    assert_eq!(renamed["variables"][0]["available"], true);

    write_static(Some("Other"));
    let ambiguous = run();
    let still = &ambiguous["inputs"]["static_skeleton"];
    assert!(still["source"].is_null() && still["value"].is_null());
    assert_eq!(still["candidates"].as_array().unwrap().len(), 2);
    assert_eq!(ambiguous["variables"][0]["available"], false);
    assert_eq!(ambiguous["variables"][0]["missing_reason"], still["reason"]);

    fs::write(
        scratch.join(SKELETON_STATIC),
        command_skeleton_pick(true, "Primary", Some("Primary")),
    )
    .unwrap();
    let duplicates = run();
    let still = &duplicates["inputs"]["static_skeleton"];
    assert!(still["value"].is_null());
    assert_eq!(still["candidates"].as_array().unwrap().len(), 2);
    assert!(still["reason"]
        .as_str()
        .unwrap()
        .contains("named \"Primary\""));
}

#[test]
fn duplicate_walking_names_require_uid_even_with_matching_filename() {
    let scratch = TempDir::new("biomech_duplicate_skeleton_names");
    fs::write(
        scratch.join(SKELETON_WALK),
        command_skeleton_pick(false, "000000_tsta", Some("000000_tsta")),
    )
    .unwrap();
    let words = [SKELETON_WALK, "--vars", SKELETON_COM, "--skeleton"];
    let report = json_report(&scratch, &[&words[..], &["000000_tsta"]].concat());
    assert!(report["inputs"]["skeleton"]["value"].is_null());
    assert!(report["inputs"]["skeleton"]["reason"]
        .as_str()
        .unwrap()
        .contains("Pick a UID"));
    let uid = crate::tak::uid_hex(&SECOND_ASSET);
    let report = json_report(&scratch, &[&words[..], &[&uid]].concat());
    assert_eq!(report["inputs"]["skeleton"]["value"], uid);
}

const GEOMETRY_VARS: &str = concat!(
    "model.joint.center,model.segment.pose,",
    "joint.hip.left,joint.hip.right,joint.knee.left,joint.knee.right,joint.ankle.left,joint.ankle.right",
);

fn get_series<'a>(report: &'a Value, id: &str, owner: Option<(&str, &str)>) -> &'a Value {
    report["series"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id && owner.is_none_or(|(key, value)| row[key] == value))
        .unwrap()
}

#[test]
fn anatomical_knee_flexion_stays_on_its_axis_with_an_off_plane_thigh_marker() {
    use crate::biomech::model::tests::{command_hinge_take, PURE_KNEE_FLEXION};

    let scratch = TempDir::new("biomech_pure_knee_hinge");
    let walk = "000000_tsta_walk.tak";
    let still = "000000_tsta_static.tak";
    fs::write(scratch.join(walk), command_hinge_take(false)).unwrap();
    fs::write(scratch.join(still), command_hinge_take(true)).unwrap();
    let report = json_report(&scratch, &[walk, "--static", still]);
    // The foot turns with the shank, so the ankle keeps its static zero.
    for (id, bends) in [
        ("joint.knee.left", true),
        ("joint.knee.right", true),
        ("joint.ankle.left", false),
        ("joint.ankle.right", false),
    ] {
        for (index, angle) in PURE_KNEE_FLEXION.into_iter().enumerate() {
            let expected = if bends { angle } else { 0. };
            let sample = &get_series(&report, id, None)["reference"]["samples"][index]["values"];
            let valid = sample.as_array().is_some_and(|row| {
                row.iter()
                    .zip([expected, 0., 0.])
                    .all(|(value, want)| (value.as_f64().unwrap() - want).abs() <= 0.001)
            });
            assert!(
                valid,
                "{id}, expected [{expected}, 0, 0] degrees, got {sample}"
            );
        }
    }
    // Knee and ankle centers keep the built thigh and shank lengths.
    let center = |id: &str| {
        let row = get_series(&report, "model.joint.center", Some(("joint_center_id", id)));
        let values = &row["reference"]["samples"][0]["values"];
        std::array::from_fn::<_, 3, _>(|i| values[i].as_f64().unwrap())
    };
    for side in ["left", "right"] {
        let [hip, knee, ankle] =
            ["hip", "knee", "ankle"].map(|joint| center(&format!("{joint}.{side}")));
        for (a, b, length) in [(hip, knee, 0.42), (knee, ankle, 0.40)] {
            let squared: f64 = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum();
            assert!((squared.sqrt() - length).abs() < 1e-6);
        }
    }
}

#[test]
fn exported_pose_axes_rebuild_all_six_angles() {
    let scratch = TempDir::new("biomech_geometry");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), model_take(false)).unwrap();
    fs::write(scratch.join("000000_tsta_static.tak"), model_take(true)).unwrap();
    let report = json_report(&scratch, &[walking, "--vars", GEOMETRY_VARS]);
    assert_eq!(report["schema"], "biomech/1");
    let segment_map = &report["segment_to_joint"];
    assert_eq!(
        segment_map["pelvis"],
        json!(["joint.hip.left", "joint.hip.right"])
    );
    assert_eq!(segment_map.as_object().unwrap().len(), 7);
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let vector = |value: &Value| {
        value
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    let mut poses = BTreeMap::new();
    for row in report["series"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["id"] == "model.segment.pose")
    {
        let id = row["segment"].as_str().unwrap();
        let samples = row["reference"]["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|sample| vector(&sample["values"]))
            .collect::<Vec<_>>();
        for pose in &samples {
            assert_eq!(pose.len(), 18);
            let [x, y, z] = [&pose[3..6], &pose[6..9], &pose[9..12]];
            for axis in [x, y, z] {
                assert!((dot(axis, axis) - 1.).abs() < 1e-9);
            }
            for (a, b) in [(x, y), (x, z), (y, z)] {
                assert!(dot(a, b).abs() < 1e-9);
            }
            let cross = [
                x[1] * y[2] - x[2] * y[1],
                x[2] * y[0] - x[0] * y[2],
                x[0] * y[1] - x[1] * y[0],
            ];
            assert!((dot(&cross, z) - 1.).abs() < 1e-9);
        }
        poses.insert(id, samples);
    }
    assert_eq!(poses.len(), 7);
    for (side, yz) in [("left", -1), ("right", 1)] {
        for (joint, moving, reference, sign_x) in [
            ("hip", "thigh", "pelvis".to_owned(), 1),
            ("knee", "shank", format!("{side}_thigh"), -1),
            ("ankle", "foot", format!("{side}_shank"), 1),
        ] {
            let center_id = format!("{joint}.{side}");
            let angle_id = format!("joint.{center_id}");
            let moving = format!("{side}_{moving}");
            let variable = report["variables"]
                .as_array()
                .unwrap()
                .iter()
                .find(|variable| variable["id"] == angle_id)
                .unwrap();
            assert_eq!(
                variable["definition"],
                json!({
                    "moving_segment": moving,
                    "reference_segment": reference,
                    "decomposition_order": "Rx·Ry·Rz",
                    "component_signs": [sign_x, yz, yz],
                    "joint_center_id": center_id,
                })
            );
            assert_eq!(segment_map[&moving], json!([angle_id]));
            let angle = get_series(&report, &angle_id, None);
            let centers = get_series(
                &report,
                "model.joint.center",
                Some(("joint_center_id", &center_id)),
            );
            for (index, moving_pose) in poses[moving.as_str()].iter().enumerate() {
                let reference_pose = &poses[reference.as_str()][index];
                let axes = |i: usize| 3 + 3 * i..6 + 3 * i;
                let r = |i, j| dot(&reference_pose[axes(i)], &moving_pose[axes(j)]);
                let y = r(0, 2).clamp(-1., 1.).asin();
                let x = (-r(1, 2)).atan2(r(2, 2));
                let z = (-r(0, 1)).atan2(r(0, 0));
                let raw = [x.to_degrees(), y.to_degrees(), z.to_degrees()];
                let mut public = raw;
                for (value, sign) in public.iter_mut().zip([sign_x, yz, yz]) {
                    *value *= f64::from(sign);
                }
                for (grid, rebuilt) in [("raw", raw), ("reference", public)] {
                    let output = vector(&angle[grid]["samples"][index]["values"]);
                    // The existing angle grid publishes f32. Apply the same rounding as the API.
                    for (expected, observed) in rebuilt.into_iter().zip(output) {
                        assert!(
                            (f64::from(expected as f32) - f64::from(observed as f32)).abs() <= 1e-9
                        );
                    }
                }
                let center = vector(&centers["reference"]["samples"][index]["values"]);
                if joint == "hip" {
                    // Synthetic static ASIS are 18/64 m apart.
                    let width = 18. / 64.;
                    for i in 0..3 {
                        let hip = reference_pose[i]
                            + reference_pose[3 + i] * (f64::from(yz) * 0.36 * width)
                            - reference_pose[6 + i] * (0.19 * width)
                            - reference_pose[9 + i] * (0.30 * width);
                        assert!((center[i] - hip).abs() < 1e-12);
                    }
                } else {
                    assert_eq!(center, reference_pose[15..18]);
                }
            }
        }
    }
}

#[test]
fn angle_geometry_follows_side_specific_marker_gaps_and_input_reasons() {
    let scratch = TempDir::new("biomech_geometry_gaps");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), command_take_with_angle_gaps()).unwrap();
    let static_file = "000000_tsta_static.tak";
    fs::write(scratch.join(static_file), model_take(true)).unwrap();
    let args = [walking, "--static", static_file, "--vars", GEOMETRY_VARS];
    let report = json_report(&scratch, &args);
    let left_foot =
        |report| get_series(report, "model.segment.pose", Some(("segment", "left_foot")));
    let left_ankle = |report| {
        get_series(
            report,
            "model.joint.center",
            Some(("joint_center_id", "ankle.left")),
        )
    };
    let sample =
        |row: &Value, index: usize| row["reference"]["samples"][index]["values"].is_array();
    let angle = get_series(&report, "joint.ankle.left", None);
    for row in [angle, left_foot(&report), left_ankle(&report)] {
        assert!(sample(row, 0));
        assert!(!sample(row, 1));
        // Without the pelvis the foot carries the side axis of the shank on.
        assert!(sample(row, 2));
        assert!(row["missing_reason"].is_null());
    }
    // Lost ASIS markers remove the hip center, and with it the thigh.
    for id in ["joint.hip.left", "joint.knee.left"] {
        assert!(sample(get_series(&report, id, None), 1));
        assert!(!sample(get_series(&report, id, None), 2));
    }
    let left_shank = get_series(
        &report,
        "model.segment.pose",
        Some(("segment", "left_shank")),
    );
    let pelvis = get_series(&report, "model.segment.pose", Some(("segment", "pelvis")));
    assert!(sample(left_shank, 1));
    assert!(sample(left_shank, 2));
    assert!(!sample(pelvis, 2));
    assert!(sample(get_series(&report, "joint.ankle.right", None), 1));

    let control = "000000_tsta_control.tak";
    fs::write(scratch.join(control), model_take(false)).unwrap();
    let intact = json_report(
        &scratch,
        &[control, "--static", static_file, "--vars", GEOMETRY_VARS],
    );
    let intact_angle = get_series(&intact, "joint.ankle.left", None);
    assert_eq!(
        angle["reference"]["samples"][3],
        intact_angle["reference"]["samples"][3]
    );

    let missing_args = [&args[..], &["--marker", "LTOE=absent toe"]].concat();
    let missing = json_report(&scratch, &missing_args);
    let reason = &get_series(&missing, "joint.ankle.left", None)["missing_reason"];
    assert!(reason.as_str().unwrap().contains("absent toe"));
    assert!(missing["markers"]["bindings"]["LTOE"]["static_reason"]
        .as_str()
        .unwrap()
        .contains("absent toe"));
    for row in [left_foot(&missing), left_ankle(&missing)] {
        assert!(row["reference"].is_null());
        assert_eq!(&row["missing_reason"], reason);
    }

    // The side axis of the whole leg needs the static foot. The other leg stays.
    let knee = |side| get_series(&missing, side, None);
    assert_eq!(&knee("joint.knee.left")["missing_reason"], reason);
    assert!(sample(knee("joint.knee.right"), 0));
}

#[test]
fn an_empty_angle_sample_names_the_markers_that_are_missing_there() {
    let scratch = TempDir::new("biomech_missing_markers");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), command_take_with_angle_gaps()).unwrap();
    fs::write(scratch.join("000000_tsta_static.tak"), model_take(true)).unwrap();
    let report = json_report(&scratch, &[walking, "--vars", GEOMETRY_VARS]);
    let named = |id: &str| -> Vec<Value> {
        get_series(&report, id, None)["reference"]["samples"].as_array().unwrap().iter()
            .map(|sample| sample["missing_markers"].clone()).collect()
    };
    let none = Value::Null;
    assert_eq!(named("joint.ankle.left")[..4], [none.clone(), json!(["LHEE", "LTOE"]), none.clone(), none.clone()]);
    let pelvis = json!(["LASI", "RASI"]);
    for id in ["joint.hip.left", "joint.knee.left", "joint.hip.right", "joint.knee.right"] {
        assert_eq!(named(id)[..4], [none.clone(), none.clone(), pelvis.clone(), none.clone()], "{id}");
    }
    // Other rows and samples with values keep their fields.
    let sample = &get_series(&report, "joint.ankle.left", None)["reference"]["samples"][0];
    assert_eq!(sample.as_object().unwrap().keys().collect::<Vec<_>>(), ["frame", "subsample", "values"]);
    let pose = get_series(&report, "model.segment.pose", Some(("segment", "left_foot")));
    assert!(pose["reference"]["samples"][1].get("missing_markers").is_none());
}

#[test]
fn synthetic_com_and_forceplate_series_match_legacy_values() {
    use std::collections::BTreeSet;

    let scratch = TempDir::new("biomech_baseline_values");
    let standing = scratch.join("000000_tsta_static.tak");
    fs::write(&standing, model_take(true)).unwrap();
    let walk = scratch.join("000000_tsta_walk.tak");
    fs::write(&walk, model_take(false)).unwrap();
    let plate = scratch.join("plates.tak");
    fs::write(&plate, command_test_take_two_plates()).unwrap();
    let selected: Vec<_> = VARIABLES
        .iter()
        .filter(|spec| matches!(spec.compute, ComputeKey::Model(_) | ComputeKey::Plate(..)))
        .collect();
    let mut covered = BTreeSet::new();
    type Grid = (f64, i64, usize, usize, Vec<bool>, Vec<Option<f32>>);
    // ecaa3e3 and aeaa096 merged with the same values on macOS. Keep clocks and
    // masks exact, and bound each number separately across platforms.
    let expected: Vec<Grid> = serde_json::from_str(include_str!("legacy_series.json")).unwrap();
    let mut expected = expected.iter().enumerate();
    let mut compare = |id: &str, series: &Series| {
        let (grid, (rate, first, stride, components, valid, values)) = expected.next().unwrap();
        assert_eq!(series.clock.rate_hz, *rate, "{id}, grid {grid}");
        assert_eq!(series.clock.first_frame, *first, "{id}, grid {grid}");
        assert_eq!(
            series.clock.samples_per_point_frame, *stride,
            "{id}, grid {grid}"
        );
        assert_eq!(series.component_count, *components, "{id}, grid {grid}");
        assert_eq!(&series.valid, valid, "{id}, grid {grid}");
        assert_eq!(series.values.len(), values.len(), "{id}, grid {grid}");
        for (index, (&value, &want)) in series.values.iter().zip(values).enumerate() {
            if let Some(want) = want {
                let error = (f64::from(value) - f64::from(want)).abs();
                let tolerance = 1e-7 + 2. * f64::from(f32::EPSILON) * f64::from(want).abs();
                assert!(
                    error <= tolerance,
                    "{id}, grid {grid}, value {index}: {value} vs {want}"
                );
            } else {
                assert!(value.is_nan(), "{id}, grid {grid}, value {index}: {value}");
            }
        }
    };
    for (file, inputs) in [
        (
            walk,
            BiomechInputs {
                static_path: Some(standing),
                body_mass_kg: Some(70.),
                height_m: Some(1.7),
                ..Default::default()
            },
        ),
        (plate, BiomechInputs::default()),
    ] {
        let calculation = backend::calculate(&file, inputs, None, &selected, None).unwrap();
        for spec in &selected {
            for result in calculation
                .results
                .variables
                .iter()
                .filter(|v| v.spec == *spec)
            {
                let Ok(series) = &result.series else { continue };
                covered.insert(spec.id);
                compare(spec.id, &series.reference.point);
                compare(spec.id, &series.reference.analog);
                if let Some(tak) = &series.tak {
                    compare(spec.id, &tak.point);
                    compare(spec.id, &tak.analog);
                }
            }
        }
    }
    assert_eq!(covered, selected.iter().map(|spec| spec.id).collect());
    assert!(expected.next().is_none());
}

#[test]
fn typed_static_overrides_discovery_and_internal_adds_medial_rows() {
    let scratch = TempDir::new("biomech_typed_static");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), model_take(false)).unwrap();
    fs::write(
        scratch.join("000000_tsta_static_01.tak"),
        b"not the chosen static",
    )
    .unwrap();
    let mut static_takm = Vec::new();
    takm::write(
        &mut static_takm,
        &model_take(true),
        "standing.tak",
        "2026-11-06",
    )
    .unwrap();
    let standing = scratch.join("chosen.takm");
    fs::write(&standing, &static_takm).unwrap();

    let report = json_report(
        &scratch,
        &[
            walking,
            "--static",
            "chosen.takm",
            "--knee-width-l",
            "95",
            "--internal",
            "--vars",
            "angles",
            "--frames",
            "105:105",
        ],
    );
    let inputs = &report["inputs"];
    assert_eq!(
        inputs["static_trial"],
        json!({"source":"typed","value":standing,"reason":null})
    );
    assert_eq!(inputs["static_candidates"], json!([standing]));
    assert_eq!(
        inputs["knee_width_l_mm"],
        json!({"source":"typed","value":95.0,"reason":null})
    );
    assert_eq!(
        inputs["knee_width_r_mm"],
        json!({"source":"from_static","value":93.75,"reason":null})
    );
    let series = report["series"].as_array().unwrap();
    let medial: Vec<_> = series
        .iter()
        .filter(|row| row["owner"] == "medial")
        .collect();
    assert_eq!(medial.len(), 4);
    for (row, (side, joint)) in medial.into_iter().zip([
        ("left", "knee"),
        ("left", "ankle"),
        ("right", "knee"),
        ("right", "ankle"),
    ]) {
        assert_eq!(row["side"], side);
        assert_eq!(row["joint"], joint);
        for space in ["tak", "reference"] {
            assert_eq!(row[space]["samples"][0]["frame"], 105);
            assert!(row[space]["samples"][0]["values"].is_array());
        }
    }
    let angles: Vec<_> = series
        .iter()
        .filter(|row| row["id"].as_str().unwrap().starts_with("joint."))
        .collect();
    assert_eq!(angles.len(), 6);
    for row in angles {
        assert!(row["tak"].is_null());
        assert_eq!(row["raw"]["samples"][0]["frame"], 105);
        assert!(row["raw"]["samples"][0]["values"].is_array());
        assert!(row["reference"]["samples"][0]["values"].is_array());
    }
    assert_eq!(fs::read(standing).unwrap(), static_takm);
}

#[test]
fn automatic_static_in_walking_folder_reports_all_candidates_and_full_context() {
    let scratch = TempDir::new("biomech_automatic_static");
    let walking = scratch.join("walk");
    let standing = walking.clone();
    fs::create_dir(&walking).unwrap();
    // A sibling `static/` folder is not searched.
    let sibling = scratch.join("static");
    fs::create_dir(&sibling).unwrap();
    fs::write(sibling.join("000000_tsta_static_00.tak"), b"ignored sibling").unwrap();
    let take_name = "000000_tsta_walk.tak";
    let first = standing.join("000000_tsta_static_01.tak");
    let alternate = standing.join("000000_tsta_static_A01.tak");
    fs::write(walking.join(take_name), model_take(false)).unwrap();
    fs::write(&first, model_take(true)).unwrap();
    fs::write(&alternate, b"lower ranked").unwrap();
    fs::write(standing.join("000001_tsta_static_02.tak"), b"different day").unwrap();

    let report = json_report(&walking, &[take_name, "--frames", "105:105"]);
    let inputs = &report["inputs"];
    let first = first.canonicalize().unwrap();
    let alternate = alternate.canonicalize().unwrap();
    assert_eq!(
        inputs["static_trial"],
        json!({"source":"from_static","value":first,"reason":null})
    );
    assert_eq!(inputs["static_candidates"], json!([first, alternate]));
    assert_eq!(
        inputs["ankle_width_l_mm"],
        json!({"source":"from_static","value":93.75,"reason":null})
    );
    let result = |id| {
        report["series"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap()
    };
    let velocity = &result("model.com.velocity")["reference"]["samples"][0];
    assert_eq!(
        velocity,
        &json!({"frame":105,"subsample":0,"values":[0.5,0.5,0.25]})
    );
    assert!(result("joint.ankle.right")["reference"]["samples"][0]["values"].is_array());
    assert!(!report["variables"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| { row["group"] == "virtual_medial" || row["group"] == "segment_centroid" }));
}

#[test]
fn no_skeleton_leaves_com_and_angles_unavailable_but_cop_present() {
    let scratch = TempDir::new("biomech_missing_static");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), command_test_take(100)).unwrap();
    let report = json_report(
        &scratch,
        &[
            walking,
            "--vars",
            "plate.cop.lab,model.com.position,joint.hip.left,model.joint.center,model.segment.pose",
        ],
    );
    let inputs = &report["inputs"];
    assert_eq!(inputs["static_trial"]["source"], "missing");
    assert_eq!(inputs["static_candidates"], json!([]));
    assert!(inputs["static_trial"]["reason"]
        .as_str()
        .unwrap()
        .contains("No same-subject same-day static"));
    let reason = report["markers"]["walking_profile"]["reason"]
        .as_str()
        .unwrap();
    assert!(reason.contains("no Skeleton asset"));
    let variables = report["variables"].as_array().unwrap();
    assert_eq!(variables[0]["available"], true);
    for row in &variables[1..] {
        assert_eq!(row["available"], false);
        assert_eq!(row["missing_reason"], reason);
    }
    assert_eq!(report["series"][0]["id"], "plate.cop.lab");
    assert!(report["series"][0]["reference"]["samples"][0]["values"].is_array());
    for (id, count) in [("model.joint.center", 6), ("model.segment.pose", 7)] {
        let rows: Vec<_> = report["series"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["id"] == id)
            .collect();
        assert_eq!(rows.len(), count);
        assert!(rows
            .iter()
            .all(|row| row["missing_reason"] == reason && row["reference"].is_null()));
    }
}

#[test]
fn lower_body_command_exports_leg_geometry_and_centroids_without_whole_body_com() {
    use crate::biomech::model::tests::command_lower_body;

    let scratch = TempDir::new("biomech_lower_body");
    let walk = "000000_tsta_walk.tak";
    fs::write(scratch.join(walk), command_lower_body(false)).unwrap();
    fs::write(
        scratch.join("000000_tsta_static.tak"),
        command_lower_body(true),
    )
    .unwrap();
    let report = json_report(
        &scratch,
        &[
            walk,
            "--vars",
            "model.segment.pose,model.segment.centroid,model.com.position,joint.knee.left",
        ],
    );
    assert_eq!(
        report["markers"]["walking_profile"]["selected_set"],
        "Conventional Lower Body (16)"
    );
    assert_eq!(
        report["markers"]["static_match"],
        "same_filename_subject_day_and_set"
    );
    assert_eq!(
        report["markers"]["bindings"]["LTHI"]["walking_slot_default"]["slot"],
        27
    );
    let position = get_series(&report, "model.com.position", None);
    assert_eq!(
        position["missing_reason"],
        "upper body markers not in this marker set"
    );
    assert!(position["reference"].is_null());
    assert!(
        get_series(&report, "joint.knee.left", None)["reference"]["samples"][0]["values"]
            .is_array()
    );
    for segment in [
        "pelvis",
        "left_thigh",
        "right_thigh",
        "left_shank",
        "right_shank",
        "left_foot",
        "right_foot",
    ] {
        for id in ["model.segment.pose", "model.segment.centroid"] {
            let row = get_series(&report, id, Some(("segment", segment)));
            assert!(
                row["reference"]["samples"][0]["values"].is_array(),
                "{id} {segment}"
            );
        }
    }
}

#[test]
fn extra_segment_accepts_repeat_flags_and_rejects_invalid_or_duplicate_choices() {
    assert!(parse(&args(&[
        "walk.tak",
        "--extra-segment",
        "point one=left_thigh",
        "--extra-segment",
        "point two=right_shank",
    ]))
    .is_ok());
    for flags in [
        vec!["walk.tak", "--extra-segment", "point"],
        vec!["walk.tak", "--extra-segment", "point=forearm"],
        vec!["walk.tak", "--extra-segment", "=head"],
        vec![
            "walk.tak",
            "--extra-segment",
            "point=head",
            "--extra-segment",
            "point=pelvis",
        ],
    ] {
        assert!(matches!(
            parse(&args(&flags)),
            Err(CommandError::Argument(_))
        ));
    }
}

#[test]
fn unreadable_typed_static_keeps_original_choice_and_plate_rows() {
    let scratch = TempDir::new("biomech_unreadable_static");
    let walking = "000000_tsta_walk.tak";
    fs::write(scratch.join(walking), command_test_take(100)).unwrap();
    fs::write(scratch.join("broken.tak"), b"broken").unwrap();
    let report = json_report(
        &scratch,
        &[
            walking,
            "--static",
            "broken.tak",
            "--vars",
            "plate.cop.lab,model.com.position",
        ],
    );
    let input = &report["inputs"]["static_trial"];
    assert_eq!(input["source"], "typed");
    assert_eq!(input["value"], json!(scratch.join("broken.tak")));
    let reason = input["reason"].as_str().unwrap();
    assert!(reason.contains("정적 파일을 읽을 수 없어요."));
    assert_eq!(report["variables"][0]["available"], true);
    assert_eq!(report["variables"][1]["available"], false);
    assert!(report["variables"][1]["missing_reason"]
        .as_str()
        .unwrap()
        .contains("no Skeleton asset"));
}
