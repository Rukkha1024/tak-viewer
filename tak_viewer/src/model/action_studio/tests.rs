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

/// Parts as whole numbers: start, end, speed.
fn parts(s: &Studio) -> Vec<(f64, f64, f64)> {
    s.clips().iter().map(|c| (c.start, c.end, c.speed)).collect()
}

#[test]
fn removed_action_and_its_caption_stay_away() {
    let mut s = Studio::new(vec![action(4000., Who::Mouse)], 8000., SIZE);
    assert!(s.caption_at(4450.).is_some());
    assert!(s.extract(3400., 4400.));
    for t in [3550., 4000., 4400., 4450.] {
        assert!(s.caption_at(t).is_none(), "{t}");
    }
    assert!(!s.kept(4000.) && s.kept(4400.) && s.kept(3399.));
    assert!(s.restore(1));
    assert!(s.caption_at(4450.).is_some());
}

#[test]
fn empty_and_boundary_actions() {
    let mut s = Studio::new(vec![], 0., [0.; 2]);
    assert!(s.clips().is_empty() && s.clip_at(0.).is_none());
    assert_eq!(s.advance(0., 10., 2.), 0.);
    assert!(s.caption_at(0.).is_none());
    assert!(!s.extract(0., 0.) && !s.restore(0) && !s.join(0) && !s.pin(0) && !s.clean_up());
    let s = Studio::new(
        vec![action(10., Who::Mouse), action(0., Who::Mouse)],
        10.,
        SIZE,
    );
    assert_eq!(s.actions()[0].start, 0.);
    assert_eq!(s.caption_at(10.).unwrap().index, 1);
}

#[test]
fn cut_subframe_and_skip_deleted_spans() {
    let mut s = Studio::new(vec![action(0., Who::Mouse)], 2000., SIZE);
    assert!(!s.cut(0.) && !s.cut(2000.));
    for t in [1000., 500., 560.25] {
        assert!(s.cut(t));
    }
    assert!(s
        .clips()
        .windows(2)
        .all(|pair| pair[0].end == pair[1].start));
    assert!(s.set_speed(0, 2.));
    assert!(s.remove_clip(1) && s.remove_clip(1));
    assert_eq!(s.output_len(), 1250.);
    assert_eq!(s.output_at(700.), 250.);
    assert_eq!(s.recorded_at(250.), 1000.);
    assert_eq!(s.advance(0., 150., 2.), 1050.);
    for t in [0., 3.5, 490., 1000., 1210., 2000.] {
        assert_eq!(s.recorded_at(s.output_at(t)), t);
    }
    assert!(s.remove_clip(1));
    assert_eq!(s.output_len(), 250.);
    assert!(!s.remove_clip(0), "one part always stays");
}

#[test]
fn extract_is_one_step_without_a_gap() {
    let mut s = Studio::new(vec![], 19000., SIZE);
    assert!(s.extract(8000., 11000.));
    assert_eq!(parts(&s), [(0., 8000., 1.), (11000., 19000., 1.)]);
    assert_eq!(s.output_len(), 16000.);
    // The join plays on at once.
    assert_eq!(s.recorded_at(8000.), 11000.);
    assert_eq!([0, 1, 2, 3].map(|i| s.cut_times().get(i)), [Some(0.), Some(8000.), Some(16000.), None]);
    assert!(s.undo());
    assert_eq!(parts(&s), [(0., 19000., 1.)]);
    assert!(!s.undo(), "more than one step");
    assert!(s.redo());
    assert_eq!(s.output_len(), 16000.);
}

#[test]
fn extract_over_several_parts_and_its_limits() {
    let mut s = Studio::new(vec![], 20000., SIZE);
    for t in [5000., 7000., 12000.] {
        s.cut(t);
    }
    s.set_speed(1, 0.5);
    s.set_speed(3, 2.);
    let before = parts(&s);
    // Shorten one, drop one, shorten one.
    assert!(s.extract(4000., 9000.));
    assert_eq!(parts(&s), [(0., 4000., 1.), (9000., 12000., 1.), (12000., 20000., 2.)]);
    assert!(s.undo());
    assert_eq!(parts(&s), before);
    // A rest under 60 ms goes too, on both sides.
    assert!(s.extract(5030., 11950.));
    assert_eq!(parts(&s), [(0., 5000., 1.), (12000., 20000., 2.)]);
    s.undo();
    // Untouched neighbours keep their exact ends.
    assert!(s.extract(5000., 7000.));
    assert_eq!(parts(&s), [(0., 5000., 1.), (7000., 12000., 1.), (12000., 20000., 2.)]);
    // Nothing kept there, nothing left, or no range at all.
    assert!(!s.extract(5000., 7000.));
    assert!(!s.extract(0., 20000.) && !s.extract(30., 19950.));
    assert!(!s.extract(9000., 9000.) && !s.extract(9000., 8000.) && !s.extract(f64::NAN, 9000.));
    assert_eq!(s.output_len(), 14000.);
    // The start and the end of the recording.
    assert!(s.extract(0., 1000.) && s.extract(18000., 20000.));
    assert_eq!((s.clips()[0].start, s.clips()[2].end), (1000., 18000.));
}

#[test]
fn restore_brings_back_what_was_removed() {
    let mut s = Studio::new(vec![], 19000., SIZE);
    s.extract(8000., 11000.);
    s.set_speed(0, 2.);
    assert_eq!(s.joint(1), Joint::Removed(3000.));
    assert_eq!(s.restored_time(1), 1500.);
    let len = s.output_len();
    assert!(s.restore(1));
    assert_eq!(parts(&s), [(0., 11000., 2.), (11000., 19000., 1.)]);
    assert_eq!(s.output_len(), len + 1500.);
    assert!(!s.restore(1), "nothing is missing there now");
    // Both ends of the recording.
    s.extract(0., 1000.);
    s.extract(17000., 19000.);
    assert_eq!((s.joint(0), s.joint(2)), (Joint::Removed(1000.), Joint::Removed(2000.)));
    assert_eq!((s.restored_time(0), s.restored_time(2)), (500., 2000.));
    assert!(s.restore(0) && s.restore(2));
    assert_eq!((s.clips()[0].start, s.clips()[1].end), (0., 19000.));
    assert_eq!((s.joint(0), s.joint(1), s.joint(2)), (Joint::Edge, Joint::Edge, Joint::Edge));
    assert!(!s.restore(0) && !s.restore(9) && s.undo());
}

#[test]
fn join_only_through_edits() {
    let mut s = Studio::new(vec![], 10000., SIZE);
    s.cut(4000.);
    assert_eq!(s.joint(1), Joint::Through);
    s.set_speed(1, 2.);
    assert_eq!(s.joint(1), Joint::Edge);
    assert!(!s.join(1), "the speed changes there");
    s.set_speed(0, 2.);
    assert!(s.join(1));
    assert_eq!(parts(&s), [(0., 10000., 2.)]);
    s.cut(4000.);
    s.trim(0, 0., 3000.);
    assert!(!s.join(1), "a part is missing there");
    assert!(!s.join(0) && !s.join(2) && !s.join(7));
}

#[test]
fn clip_under_a_time_and_rows() {
    let mut s = Studio::new(
        vec![action(1000., Who::Agent), action(2000., Who::Mouse), action(3000., Who::Agent), action(4000., Who::Other)],
        9000.,
        SIZE,
    );
    s.extract(3000., 6000.);
    assert_eq!([0., 2999., 6000., 9000.].map(|t| s.clip_at(t)), [0, 0, 1, 1].map(Some));
    // In a removed part, the one that plays next.
    assert_eq!(s.clip_at(4000.), Some(1));
    assert_eq!((s.lane(0), s.lane(1), s.lane(2)), (&[][..], &[1][..], &[0, 2][..]));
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
            speed: 8.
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
fn edits_share_history_and_drag_is_one_step() {
    let mut s = Studio::new(vec![action(0., Who::Shortcut)], 2500., SIZE);
    s.set_hidden(0, true);
    s.cut(700.);
    s.begin_drag();
    for end in 1..301 {
        s.trim(1, 700. + end as f64, 2500.);
    }
    s.end_drag();
    assert_eq!(s.clips()[1].start, 1000.);
    assert!(s.undo());
    assert_eq!(s.clips()[1].start, 700.);
    assert!(s.undo() && s.undo() && !s.undo());
    assert!(!s.hidden(0) && s.clips().len() == 1);
    assert!(s.redo() && s.redo() && s.redo());
    assert!(s.hidden(0) && s.clips()[1].start == 1000.);
    s.remove_clip(1);
    assert!(s.undo());
    s.set_speed(0, 3.);
    assert!(!s.redo());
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
    s.set_singles(false);
    s.undo();
    assert!(!s.singles);
    assert!(!s.trim(0, 500., 799.), "300 ms stay");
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
    s.label_size+=1.;
    assert!(s.edited());
}

/// 60 ms on both sides of a cut, 300 ms for a trim, exactly met.
#[test]
fn least_lengths_hold_to_the_last_bit() {
    let new = || Studio::new(vec![], 1000., SIZE);
    let mut s = new();
    for t in [1., 59.9, 940.1, 999.] {
        assert!(!s.cut(t), "{t}");
    }
    assert!(s.cut(60.) && s.cut(940.));
    let mut s = new();
    assert!(s.cut(100.2) && s.extract(160.2, 500.));
    assert!((s.output_len() - 660.2).abs() < 1e-9, "{}", s.output_len());
    let mut s = new();
    assert!(s.trim(0, 212.3, 512.3));
    assert!(!new().trim(0, 212.3, 512.2));
}

/// Clean Up touches idle time only. What plays keeps its speed and at least 60 ms of its own.
#[test]
fn clean_up_leaves_playback_alone() {
    // The key that starts it ends the idle time.
    let new = || Studio::with_playback(vec![Action { length: 0., ..action(5000., Who::Shortcut) }], 10_000., SIZE, vec![(5000., 10_000.)]);
    let mut s = new();
    assert!(s.cut(5050.) && s.clean_up());
    assert_eq!(parts(&s), [(0., 900., 1.), (900., 4990., 8.), (4990., 5050., 1.), (5050., 10_000., 1.)]);
    assert!(!s.can_clean());
    for cut in (4700..5400).step_by(7) {
        let mut s = new();
        s.cut(cut as f64);
        s.clean_up();
        for c in s.clips() {
            assert!(c.end - c.start >= 60. && (c.speed == 1. || c.end <= 5000.), "{cut} {c:?}");
        }
    }
}

/// While an edge moves, rows and captions show the same as right after it is let go.
#[test]
fn a_drag_shows_what_its_release_shows() {
    let mut s = Studio::new(vec![action(9999., Who::Shortcut), action(10_000., Who::Shortcut)], 10_000., SIZE);
    s.begin_drag();
    assert!(s.trim(0, 0., 9999.));
    assert_eq!(s.last_shown(0, 10_000.), None);

    let mut seed = 11_u64;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    let mut held = 0;
    for _ in 0..400 {
        let mut list: Vec<_> = (0..12).map(|_| action((next(11) * 1000) as f64, Who::Shortcut)).collect();
        list[0].length = 6000.;
        let mut s = Studio::new(list, 10_000., SIZE);
        for _ in 0..4 {
            let t = (next(20) * 500) as f64;
            if next(2) == 0 { s.cut(t); } else { s.extract(t, t + 500. * (1 + next(3)) as f64); }
        }
        let i = next(s.clips().len() as u64) as usize;
        s.begin_drag();
        for _ in 0..3 {
            let ((lo, _), (_, hi)) = (s.gap(i), s.gap(i + 1));
            let (a, b) = (lo + next(5) as f64 * 250., hi - next(5) as f64 * 250.);
            s.trim(i, a, b);
        }
        let look = |s: &Studio| -> Vec<_> {
            (0..=40).map(|k| k as f64 * 250.).flat_map(|t| [t, t + 1.]).map(|t| (s.last_shown(0, t).map(|i| s.actions()[i].start),
                s.caption_at(t).map(|c| (c.index, c.opacity)))).collect()
        };
        let live = look(&s);
        held += s.dragging() as u32;
        s.end_drag();
        assert_eq!(live, look(&s), "part {i} of {:?}", parts(&s));
    }
    assert_eq!(held, 400);
}

/// A caption over many cuts costs the same as one without, also during a drag.
#[test]
fn a_long_caption_does_not_count_the_cuts() {
    let time = |n: usize| {
        let mut one = action(0., Who::Shortcut);
        one.length = n as f64 * 100.;
        let mut s = Studio::new(vec![one], n as f64 * 100., SIZE);
        let clips: Vec<_> = (0..n).map(|i| serde_json::json!({"start":i as f64 * 100.,"end":(i + 1) as f64 * 100.,"speed":1.0,"removed":false})).collect();
        let mut block: serde_json::Value = serde_json::from_slice(&s.encode().unwrap()).unwrap();
        block["clips"] = clips.into();
        s.decode(block.to_string().as_bytes()).unwrap();
        s.begin_drag();
        assert!(s.set_speed(n - 2, 2.));
        let at = n as f64 * 100. - 300.;
        assert!(s.caption_at(at).is_some());
        (0..9).map(|_| {
            let t = std::time::Instant::now();
            for _ in 0..200 { std::hint::black_box(s.caption_at(std::hint::black_box(at))); }
            t.elapsed().as_secs_f64()
        }).fold(f64::MAX, f64::min) / 200.
    };
    let (few, many) = (time(200), time(50_000));
    println!("CAPTION 200 cuts {:.2} us, 50,000 cuts {:.2} us", few * 1e6, many * 1e6);
    assert!(many < few * 8. + 2e-6, "{few} {many}");
}

/// An edge pulled back to its neighbour touches it, whatever the rounding on the way. No hidden rest of removed time.
#[test]
fn an_edge_back_at_its_neighbour_touches_it() {
    let mut s = Studio::new(vec![], 9000., [800., 600.]);
    assert!(s.cut(3000.) && s.trim(0, 0., 2000.) && s.trim(0, 0., 3000. - 3e-14 * 3000.));
    assert_eq!((s.clips()[0].end, s.joint(1)), (3000., Joint::Through));
    assert!(s.trim(1, 4000., 9000.) && s.trim(1, 3000. + 1e-9, 9000. - 1e-9));
    assert_eq!((s.joint(1), s.joint(2)), (Joint::Through, Joint::Edge));
    // In and Out at one place take nothing out.
    assert!(!s.can_extract(5000., 5000. + 1e-9) && !s.extract(5000., 5000. + 1e-9));
}
