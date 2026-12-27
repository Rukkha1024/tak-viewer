use super::*;

const SIZE: Point = [1200., 800.];

fn action(start: f64, who: Who) -> Action {
    Action {
        seq: start.to_bits(),
        start,
        length: 100.,
        who,
        keys: "Ctrl+Shift+Z".into(),
        caption: "Redo".into(),
        target: (who == Who::Mouse).then_some([0., 800.]),
    }
}

#[test]
fn replay_removed_action() {
    let mut s = Studio::new(vec![action(4000., Who::Mouse)], 8000., SIZE);
    assert!(s.cut(3400.) && s.cut(4400.) && s.set_removed(1,true));
    for t in [3550.,4000.,4450.] {
        assert!(s.caption_at(t).is_none());
        assert_eq!(s.zoom_at(t).scale,1.);
    }
    assert!(s.set_removed(1,false));
    assert!(s.caption_at(4450.).is_some() && s.zoom_at(4450.).scale>1.);
}

#[test]
fn empty_and_boundary_actions() {
    let mut s = Studio::new(vec![], 0., [0.; 2]);
    assert!(s.clips().is_empty() && s.zooms().is_empty());
    assert_eq!(s.add_zoom(0.), None);
    assert_eq!(s.advance(0., 10., 2.), 0.);
    assert_eq!(s.zoom_at(0.).scale, 1.);
    assert!(s.caption_at(0.).is_none());
    let mut s = Studio::new(
        vec![action(10., Who::Mouse), action(0., Who::Mouse)],
        10.,
        SIZE,
    );
    assert_eq!(s.actions()[0].start, 0.);
    assert_eq!(s.caption_at(10.).unwrap().index, 1);
    assert_eq!(s.zooms().len(), 1);
    assert!(!s.resize_zoom(0, -500., 8000.));
    assert_eq!((s.zooms()[0].start, s.zooms()[0].end), (0., 10.));
    assert_eq!(s.zoom_at(10.).scale, 1.);
}

#[test]
fn cut_subframe_and_skip_deleted_spans() {
    let mut s = Studio::new(vec![action(0., Who::Mouse)], 2000., SIZE);
    assert!(!s.cut(0.) && !s.cut(2000.));
    for t in [1000., 500., 500.25] {
        assert!(s.cut(t));
    }
    assert!(s
        .clips()
        .windows(2)
        .all(|pair| pair[0].end == pair[1].start));
    assert!(s.set_speed(0, 2.));
    s.set_removed(1, true);
    s.set_removed(2, true);
    assert_eq!(s.output_len(), 1250.);
    assert_eq!(s.output_at(700.), 250.);
    assert_eq!(s.recorded_at(250.), 1000.);
    assert_eq!(s.advance(0., 150., 2.), 1050.);
    assert_eq!(s.zoom_at(s.advance(0., 300., 1.)), s.zoom_at(1050.));
    for t in [0., 3.5, 490., 1000., 1210., 2000.] {
        assert_eq!(s.recorded_at(s.output_at(t)), t);
    }
    s.set_removed(0, true);
    s.set_removed(3, true);
    assert_eq!(s.output_len(), 0.);
    assert_eq!(s.recorded_at(0.), 2000.);
    s.set_removed(0, false);
    assert_eq!(s.output_len(), 250.);
}

#[test]
fn pauses_keep_margins_and_active_time() {
    let mut long = action(0., Who::Other);
    long.length = 3000.;
    let mut s = Studio::new(vec![long, action(6000., Who::Agent)], 9000., SIZE);
    assert_eq!(s.clips().len(), 1);
    assert!(s.clean_up());
    assert_eq!(s.clips().len(), 4);
    assert_eq!(
        s.clips()[1],
        Clip {
            start: 3900.,
            end: 5300.,
            speed: 8.,
            removed: false
        }
    );
    assert_eq!(s.clips()[3].start, 7000.);
    assert_eq!(s.clips()[3].speed, 8.);
    assert_eq!(Studio::new(vec![], 2600., SIZE).output_len(), 2600.);
}

#[test]
fn caps_fades_hidden_and_resuming_captions() {
    let mut a = action(0., Who::Agent);
    a.length = 3000.;
    let mut s = Studio::new(
        vec![a, action(100., Who::Shortcut), action(1600., Who::Mouse)],
        3200.,
        SIZE,
    );
    let c = s.caption_at(155.).unwrap();
    assert_eq!(c.action.caps().collect::<Vec<_>>(), ["Ctrl", "Shift", "Z"]);
    assert_eq!(c.action.caption, "Redo");
    assert_eq!(c.opacity, 0.5);
    assert_eq!(s.caption_at(1410.).unwrap().opacity, 0.5);
    assert_eq!(s.caption_at(1500.).unwrap().index, 0);
    assert!(s.set_hidden(1, true));
    s.set_visibility(false, false);
    assert_eq!(s.caption_at(1800.).unwrap().index, 0);
    s.set_visibility(true, true);
    assert_eq!(s.caption_at(1800.).unwrap().index, 2);
    assert_eq!(s.caption_at(155.).unwrap().index, 0);
    assert!(s.hidden(1));
    assert!(s.caption_at(3000.).is_none());
}

#[test]
fn zoom_merge_glide_and_defaults() {
    let mut b = action(2000., Who::Mouse);
    b.target = Some([1200., 0.]);
    let mut s = Studio::new(
        vec![action(1000., Who::Mouse), b, action(5050., Who::Mouse)],
        7000.,
        SIZE,
    );
    assert_eq!(s.zooms().len(), 2);
    assert_eq!((s.zooms()[0].start, s.zooms()[0].end), (350., 3500.));
    assert_eq!(s.zoom_at(800.).centre, [300., 600.]);
    assert_eq!(s.zoom_at(1650.).centre, [600., 400.]);
    assert_eq!(s.zoom_at(1950.).centre, [900., 200.]);
    s.set_zoom_settings(true, Motion::Smooth, 5.);
    assert_eq!(s.zoom_settings(), (true, Motion::Smooth, 4.));
    assert_eq!(s.zoom_at(775.).scale, 2.5);
    s.set_zoom_settings(false, Motion::Focused, 2.);
    assert_eq!(s.zoom_at(900.).scale, 1.);
}

#[test]
fn edits_share_history_and_drag_is_one_step() {
    let mut s = Studio::new(vec![action(0., Who::Shortcut)], 2500., SIZE);
    s.set_hidden(0, true);
    s.cut(700.);
    let i = s.add_zoom(0.).unwrap();
    s.begin_drag();
    for start in 1..501 {
        s.move_zoom(i, start as f64);
    }
    s.end_drag();
    assert_eq!(s.zooms()[i].start, 500.);
    assert!(s.undo());
    assert_eq!(s.zooms()[i].start, 0.);
    assert!(s.undo() && s.undo() && s.undo() && !s.undo());
    assert!(!s.hidden(0) && s.zooms().is_empty() && s.clips().len() == 1);
    assert!(s.redo() && s.redo() && s.redo() && s.redo());
    assert!(s.hidden(0) && s.zooms()[i].start == 500.);
    s.remove_zoom(i);
    assert!(s.undo());
    s.set_level(i, Some(3.));
    assert!(!s.redo());
}

#[test]
fn random_overlaps_stay_continuous_and_in_bounds() {
    let mut seed = 7_u32;
    let mut rand = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / u32::MAX as f64
    };
    let mut s = Studio::new(vec![action(500., Who::Mouse)], 5000., SIZE);
    for _ in 0..80 {
        let i = s.add_zoom(rand() * 5000.).unwrap();
        let a = rand() * 4000.;
        s.resize_zoom(i, a, a + rand() * 3000. + 1.);
        s.move_zoom(i, rand() * 5000.);
        s.set_level(i, Some(rand() * 5.));
        s.aim(i, Some([rand() * 1600., rand() * 1200.]));
        if i > 8 {
            s.remove_zoom((rand() * 8.) as usize);
        }
        for z in s.zooms() {
            for t in [z.start, z.end, z.start + 450., z.end - 450., rand() * 5000.] {
                let x = s.zoom_at(t - 1e-6);
                let y = s.zoom_at(t + 1e-6);
                assert!((x.scale - y.scale).abs() < 1e-5);
                for (axis, size) in SIZE.into_iter().enumerate() {
                    let r = size / 2. / x.scale;
                    assert!((r..=size - r).contains(&x.centre[axis]));
                    assert!((x.centre[axis] - y.centre[axis]).abs() < 0.001);
                }
            }
        }
    }
}

#[test]
fn ten_thousand_actions_indexed_seek() {
    let actions = (0..10000)
        .map(|i| action(i as f64 * 4000., Who::Mouse))
        .collect();
    let s = Studio::new(actions, 40000000., SIZE);
    let start = std::time::Instant::now();
    for n in 0..10000 {
        let i = (n * 7919) % 10000;
        let t = i as f64 * 4000. + 500.;
        assert_eq!(s.recorded_at(s.output_at(t)), t);
        assert_eq!(s.caption_at(t).unwrap().index, i);
        assert_eq!(s.zoom_at(t).scale, 2.);
    }
    let mean = start.elapsed() / 10000;
    eprintln!("Mean seek {mean:?}");
    assert!(mean.as_micros() < 250, "{mean:?}");
}

#[test]
fn trimmed_time_and_settings_survive_history() {
    let mut s = Studio::new(vec![], 10000., SIZE);
    s.cut(5000.);
    s.trim(0, 500., 3600.);
    s.trim(1, 6000., 9000.);
    assert_eq!(s.output_at(400.), 0.);
    assert_eq!(s.output_at(4800.), 3100.);
    assert_eq!(s.recorded_at(3100.), 6000.);
    assert_eq!(s.recorded_at(6100.), 9000.);
    s.set_speed(0, 32.);
    assert_eq!(s.clips()[0].speed, 16.);
    s.set_zoom_settings(false, Motion::Smooth, 3.);
    s.set_singles(false);
    s.undo();
    assert_eq!(s.zoom_settings(), (false, Motion::Smooth, 3.));
    assert!(!s.singles);
    s.pin(0);
    s.pin(2);
    s.pin(1);
    s.pin(1);
    assert_eq!(s.output_len(), 10000.);
    assert_eq!(s.clips().len(), 1);
}

#[test]
fn display_change_counts_as_an_edit() {
    let mut s=Studio::new(vec![],1000.,[1200.,760.]);
    assert!(!s.edited());
    s.cursor.size+=1.;
    assert!(s.edited());
    s.cursor=Cursor::default();
    assert!(!s.edited());
    s.set_zoom_settings(false,Motion::Focused,2.);
    assert!(s.edited());
}
