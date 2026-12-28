use super::{hidden_work::{hidden_work_write_emg, write_with_emg}, support::*};
use crate::{app::*, model::activity::{Assignment, DeviceSignature}};
use tak_core::{sample_tak::{sample_full_body_static, sample_full_body_tak, standing_marker}, test_support::TempDir};

#[test]
fn activity_demand_after_paint_without_graph_and_undo_binding() {
    let ctx = egui::Context::default();
    let dir = TempDir::new("activity_read");
    let path = dir.join("record.takm");
    hidden_work_write_emg(&path, 0, &[0.; 10]);
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.open(&ctx, path);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if app.views[0].data.as_ref().is_some_and(|d| !d.analog_pending && d.emg_pending) &&
            app.marker_ui[0].pattern_painted_file == Some(app.views[0].file_id) { break; }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    app.settings.scene.anatomy = true;
    app.settings.scene.anatomy_display.emg_colors = true;
    app.update_body_values(&ctx);
    assert!(!app.views[0].graph.request_emg);
    let signature = DeviceSignature::of(app.views[0].data.as_ref().unwrap(), 0).unwrap();
    let row = Assignment { channel: 0, structure_id: "soleus_r".into() };
    app.observe(false);
    app.settings.emg_bindings.save(signature.clone(), None, vec![row]).unwrap();
    app.observe(true);
    app.undo_redo(&ctx, false);
    assert!(app.settings.emg_bindings.get(&signature, None).is_empty());
    app.undo_redo(&ctx, true);
    assert_eq!(app.settings.emg_bindings.get(&signature, None).len(), 1);
    let painted = app.marker_ui[0].pattern_painted_file.take();
    app.update_body_values(&ctx);
    assert!(!app.views[0].graph.request_emg);
    app.marker_ui[0].pattern_painted_file = painted;
    app.settings.scene.anatomy_display.emg_colors = false;
    app.update_body_values(&ctx);
    assert!(!app.views[0].graph.request_emg);
    app.settings.scene.anatomy_display.emg_colors = true;
    app.update_body_values(&ctx);
    assert!(app.views[0].graph.request_emg);
    loop {
        frame_with(&ctx, &mut app, vec![]);
        if !app.views[0].data.as_ref().unwrap().emg_pending && !app.anatomy.signals.pending { break; }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.views[0].load_steps.iter().filter(|(s, _)| *s == "emg").count(), 1);
}

#[test]
fn activity_numbers_from_synthetic_take_and_reread_protection() {
    let dir = TempDir::new("activity_cli");
    // The pose driver requires matching session prefixes even with an explicit static.
    let synthetic = |kind| dir.join(format!("000001_tsta_{kind}.takm"));
    let (record, still, map, output) = (synthetic("record"), synthetic("stance"),
        dir.join("map.json"), dir.join("values.jsonl"));
    let values: Vec<_> = (0..300).map(|i| (i as f32 * 2.7).sin()).collect();
    write_with_emg(&record, 0, &values, sample_full_body_tak(300, |marker, frame| {
        let gap = (frame == 150 && matches!(marker, "LFHD" | "LBHD"))
            || ((200..=210).contains(&frame) && matches!(marker, "C7" | "CLAV"));
        (!gap).then(|| standing_marker(marker, 0.))
    }));
    write_with_emg(&still, 0, &[0.; 20], sample_full_body_static());
    std::fs::write(&map, r#"[{"device":0,"assignments":[{"channel":0,"structure_id":"soleus_r","short_name":"SOL"}]}]"#).unwrap();
    let owned = |p: &Path| p.to_string_lossy().into_owned();
    let args = vec![owned(&record), "--static".into(), owned(&still), "--emg-map".into(), owned(&map),
        "--out".into(), owned(&output)];
    let mut no_static = args.clone();
    no_static[2] = owned(&synthetic("missing"));
    no_static.extend(["--joint-bar-scale", "auto"].map(String::from));
    assert_eq!(crate::command::activity::run(&no_static), 1);
    assert!(!output.exists());
    assert_eq!(crate::command::activity::run(&args), 0);
    let text = std::fs::read_to_string(&output).unwrap();
    let rows: Vec<serde_json::Value> = text.lines().map(|s| serde_json::from_str(s).unwrap()).collect();
    assert_eq!(rows.len(), 300);
    assert!(rows.iter().all(|row| row["jointBarScale"] == "800" && row["jointBarStep"] == 800));
    for (choice, step) in [("auto", 100), ("1600", 1600)] {
        let scaled_output = dir.join(format!("values-{choice}.jsonl"));
        let mut scaled = args.clone();
        *scaled.last_mut().unwrap() = owned(&scaled_output);
        scaled.extend(["--joint-bar-scale", choice].map(String::from));
        assert_eq!(crate::command::activity::run(&scaled), 0);
        let text = std::fs::read_to_string(scaled_output).unwrap();
        assert_eq!(text.lines().count(), rows.len());
        for (line, original) in text.lines().zip(&rows) {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(row["jointBarScale"], choice);
            assert_eq!(row["jointBarStep"], step);
            assert_eq!(row["turnSpeed"], original["turnSpeed"]);
        }
    }
    assert_eq!(rows[0]["frame"], 0);
    assert_eq!(rows[299]["frame"], 299);
    assert!(rows[0]["turnSpeed"]["LHip"].is_null());
    for id in ["Trunk", "Neck"] {
        assert!(rows[0]["turnSpeed"][id].is_null());
        assert!(rows[100]["turnSpeed"][id].as_f64().unwrap() < 0.001);
        assert!(rows[205]["turnSpeed"][id].is_null());
    }
    for (frame, count) in [(100, 8), (150, 7), (156, 8), (205, 6), (216, 8)] {
        let joints = rows[frame]["turnSpeed"].as_object().unwrap();
        assert_eq!(joints.len(), 8);
        assert_eq!(joints.values().filter(|v| v.is_number()).count(), count);
    }
    assert!(rows[150]["turnSpeed"]["Neck"].is_null());
    assert!(rows[100]["turnSpeed"]["RKnee"].as_f64().unwrap() < 0.001);
    assert!(rows[100]["emgOfMaxSmooth"]["soleus_r"].is_number());
    assert!(rows[100]["emgOfMaxSmooth"].get("soleus_l").is_none());
    let peak = rows[0]["peakFrame"]["soleus_r"].as_u64().unwrap() as usize;
    assert_eq!(rows[peak]["emgOfMaxSmooth"]["soleus_r"], 1.);
    assert_eq!(crate::command::activity::run(&args), 2);
    assert_eq!(std::fs::read_to_string(&output).unwrap(), text);

    // This generated static supports angles but has no fitted Skeleton. Exercise both
    // workers even when the pose driver cannot draw a body.
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![record], None, None);
    super::close_wait_until(&ctx, &mut app, |a| a.views[0].data.is_some() && !a.views[0].busy());
    let signature = DeviceSignature::of(app.views[0].data.as_ref().unwrap(), 0).unwrap();
    let row = Assignment { channel: 0, structure_id: "soleus_r".into() };
    app.settings.emg_bindings.save(signature, None, vec![row]).unwrap();
    app.settings.scene.anatomy = true;
    app.settings.scene.anatomy_display.joint_bars = true;
    app.settings.scene.anatomy_display.emg_colors = true;
    app.choose_body_static(0, still);
    super::close_wait_until(&ctx, &mut app, |a| {
        let v = &a.views[0];
        let Some(input) = TakViewerApp::angle_input(v, &a.marker_ui[0], true) else { return false };
        a.angles.ready(0, &input) && !a.anatomy.signals.pending && !input.data.emg_pending
    });
    let input = TakViewerApp::angle_input(&app.views[0], &app.marker_ui[0], true).unwrap();
    let model = tak_core::anatomy::Model::bundled().unwrap();
    let catalog = crate::anatomy::panel::Catalog::new(&model);
    for frame in [100, 150, 156, 205, 216, 230, 0] {
        let values = app.angles.speeds(0, &input, frame).unwrap().unwrap().1;
        let signal = app.anatomy.signals.snapshot(frame, &model, &catalog);
        let r = rows[frame as usize]["emgOfMaxSmooth"]["soleus_r"].as_f64().unwrap() as f32;
        assert_eq!(signal.strength(catalog.index("soleus_r").unwrap()), crate::model::activity::Strength::Value(r));
        for (j, id) in crate::model::activity::JOINTS.iter().enumerate() {
            let expected = rows[frame as usize]["turnSpeed"][*id].as_f64().map(|x| x as f32);
            assert_eq!(values[j].is_finite().then_some(values[j]), expected);
        }
    }
}

#[cfg(all(test, feature = "private-tests"))]
mod private_tests;
