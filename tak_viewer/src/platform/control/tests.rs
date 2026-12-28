use super::*;
use serde_json::json;

#[test]
fn d9_each_legacy_packet_matches_v0_123_0() {
    // v0.123.0 platform/control/request.rs in declaration order. Its reader denies unknown fields.
    for (input, kind) in [
        (json!({}), "read"), (json!({"lookup":true}), "read"),
        (json!({"frame":12}), "view"), (json!({"select":"A,B"}), "view"),
        (json!({"select":""}), "view"), (json!({"range":[1,9]}), "view"),
        (json!({"clear_range":true}), "view"), (json!({"tab":2}), "view"),
        (json!({"tab_id":3}), "view"), (json!({"view":1}), "view"),
        (json!({"if_tab":2,"if_target":3,"if_file":5,"if_window":"test"}), "read"),
        (json!({"tab_id":3,"view":2,"frame":4,"range":[1,9],"select":"A"}), "view"),
    ] {
        let mut row: Request = serde_json::from_str(&input.to_string()).unwrap();
        row.id = Some("x".into());
        row.deadline_ms = Some(1234);
        row.prepare();
        row.validate().unwrap();
        let mut bytes = Vec::new();
        write_packet(&mut bytes, &vec![row], INPUT).unwrap();
        let expected = format!(
            r#"[{{"id":"x","kind":"{kind}","deadline_ms":1234,"lookup":{},"tab_id":{},"if_target":{},"if_file":{},"frame":{},"select":{},"range":{},"clear_range":{},"tab":{},"view":{},"if_tab":{},"if_window":{}}}]"#,
            input["lookup"].as_bool().unwrap_or(false), input["tab_id"], input["if_target"],
            input["if_file"], input["frame"], input["select"], input["range"],
            input["clear_range"].as_bool().unwrap_or(false), input["tab"], input["view"],
            input["if_tab"], input["if_window"]);
        assert_eq!(&bytes[4..], expected.as_bytes(), "{input}");
        assert_eq!(&bytes[..4], &(expected.len() as u32).to_le_bytes());
    }
}

#[test]
fn file_requests_require_only_and_preserve_recent_job_results() {
    let (tx, incoming) = mpsc::channel();
    let inbox = Inbox { incoming, session: Session::new("test".into()) };
    let run = |mut request: Request, only, ticket: &mut Option<Ticket>| {
        request.prepare();
        dispatch(&tx, || {
            inbox.incoming.recv().unwrap().apply(&inbox.session, only, |id, _, _| {
                assert!(only);
                inbox.session().start_job(id, |new| {
                    assert!(ticket.replace(new).is_none());
                    Ok(())
                })
            });
        }, vec![request], TIMEOUT).unwrap().remove(0)
    };
    let mut ticket = None;
    for action in [json!({"set":"names=off"}), json!({"edit":[]}), json!({"undo":true}), json!({"redo":true}),
        json!({"picture":"new.png"}), json!({"picture_view":"new.png"}),
        json!({"export_c3d":["new.c3d","a.takm"]}), json!({"export_c3d_batch":["dir","a.takm"]}),
        json!({"record":true}), json!({"record":false}), json!({"restore_recording":1}),
        json!({"save":true}), json!({"save_as":"new.takm"}), json!({"open":"a.takm"}),
        json!({"next":true}), json!({"previous":true}), json!({"close":true,"discard":true}),
        json!({"exit":true,"discard":true})] {
        let request = serde_json::from_str(&action.to_string()).unwrap();
        assert!(run(request, false, &mut ticket).unwrap_err().contains("--only"));
    }
    let request = Request { id: Some("save".into()), save: true, ..Default::default() };
    let lookup = Request { id: request.id.clone(), lookup: true, ..Default::default() };
    assert_eq!(run(request.clone(), true, &mut ticket).unwrap()["pending"], true);
    assert_eq!(run(lookup.clone(), true, &mut ticket).unwrap()["pending"], true);
    for i in 0..256 { inbox.session.remember(&format!("other-{i}"), &Ok(json!({}))); }
    assert_eq!(run(request.clone(), true, &mut ticket).unwrap()["pending"], true);
    ticket.take().unwrap().finish(Ok(json!({"saved":true})));
    let done = run(lookup, true, &mut ticket).unwrap();
    assert_eq!(done["pending"], false);
    assert_eq!(done["saved"], true);
    assert_eq!(run(request, true, &mut ticket).unwrap(), done);
    assert!(ticket.is_none());
}

#[test]
fn d7_failed_target_skips_every_following_row() {
    let session = Session::new("window".into());
    let (reply, rx) = mpsc::channel();
    let mut requests = vec![
        Request { tab: Some(999), ..Default::default() },
        Request { close: true, discard: Some("token".into()), ..Default::default() },
        Request::default(),
    ];
    for r in &mut requests { r.prepare(); }
    let mut calls = 0;
    Batch { reply, requests, expires: Instant::now() + TIMEOUT }.apply(&session, true, |_, _, _| {
        calls += 1;
        Err("bad tab".into())
    });
    let rows = rx.recv().unwrap().unwrap();
    assert_eq!(calls, 1);
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0], Err("bad tab".into()));
    for row in &rows[1..] { assert!(row.as_ref().unwrap_err().contains("앞선 요청")); }
}

#[test]
fn d7_pending_survives_history_and_wire_trimming() {
    let session = Session::new("window".into());
    let pending = json!({"job":"save","pending":true});
    session.remember("save", &Ok(pending.clone()));
    let big = json!({"text":"x".repeat(OUTPUT)});
    session.remember("pressure", &Ok(big.clone()));
    let history = session.history.borrow();
    let mut wire = Vec::new();
    write_reply(&mut wire, Ok(vec![Ok(pending), Ok(big)])).unwrap();
    let rows = read_packet::<Reply>(&mut wire.as_slice(), OUTPUT).unwrap().unwrap();
    for row in [&history[0].1, &rows[0]] {
        let state = row.as_ref().unwrap();
        assert_eq!(state["job"], "save");
        assert_eq!(state["pending"], true);
    }
}

#[test]
fn d7b_rejects_mixed_replay_in_both_orders_and_duplicate_fresh_ids() {
    for ids in [["pick","fresh"], ["fresh","pick"], ["fresh","fresh"]] {
        let session = Session::new("window".into());
        session.remember("pick", &Ok(json!({"view":2})));
        let (reply, rx) = mpsc::channel();
        let requests = ids.map(|id| {
            let mut r = Request { id:Some(id.into()), close:true, ..Default::default() };
            r.prepare();
            r
        }).to_vec();
        Batch { reply, requests, expires:Instant::now()+TIMEOUT }
            .apply(&session,true,|_,_,_| panic!("fresh action executed"));
        let rows = rx.recv().unwrap().unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(Result::is_err));
    }
}

#[test]
fn d7b_cached_file_guard_is_checked_without_replaying_the_action() {
    let session = Session::new("window".into());
    session.remember("pick", &Ok(json!({"view":2})));
    for lookup in [false, true] {
        let mut request = Request {
            id: Some("pick".into()), lookup, if_file: Some(77),
            view: (!lookup).then_some(2), ..Default::default()
        };
        request.prepare();
        let (reply, rx) = mpsc::channel();
        Batch { reply, requests: vec![request], expires: Instant::now() + TIMEOUT }
            .apply(&session, true, |_, kind, r| {
                assert_eq!(kind, Kind::Read);
                assert!(r.lookup);
                assert_eq!(r.if_file, Some(77));
                Err("file changed".into())
            });
        assert_eq!(rx.recv().unwrap().unwrap(), vec![Err("file changed".into())]);
    }
}

#[test]
fn missing_window_and_closed_window() {
    assert!(send(u32::MAX, vec![Request::default()]).is_err());
    let (tx, rx) = mpsc::channel();
    let error = dispatch(&tx, || drop(rx), vec![Request::default()], TIMEOUT).unwrap_err();
    assert_eq!(error, CLOSED);
    assert!(read_packet::<Reply>(&mut io::empty(), OUTPUT)
        .unwrap_err()
        .contains(CLOSED));
}

#[test]
fn expired_work_cannot_apply_later() {
    let (tx, rx) = mpsc::channel();
    let mut request = Request::default();
    request.prepare();
    let result = dispatch(&tx, || {}, vec![request], Duration::ZERO);
    assert_eq!(result.unwrap_err(), LATE);
    rx.recv()
        .unwrap()
        .apply(&Session::new("window".into()), true, |_, _, _| panic!("late apply"));
}

#[test]
fn ordinary_window_refuses_changes_and_reused_pid_rejects_old_window() {
    let (tx, rx) = mpsc::channel();
    let mut requests = vec![
        Request::default(),
        Request {
            frame: Some(3),
            ..Default::default()
        },
        Request {
            if_window: Some("previous".into()),
            ..Default::default()
        },
    ];
    for request in &mut requests {
        request.prepare();
    }
    let stale = requests.pop().unwrap();
    let rows = dispatch(
        &tx,
        || {
            let batch: Batch = rx.recv().unwrap();
            batch.apply(&Session::new("new".into()), false, |_, _, r| {
                assert!(r.is_state());
                Ok(json!({}))
            });
        },
        requests,
        TIMEOUT,
    )
    .unwrap();
    assert_eq!(rows[0], Ok(json!({"window":"new","only":false})));
    assert!(rows[1].as_ref().unwrap_err().contains("--only"));
    let rows = dispatch(&tx, || {
        rx.recv().unwrap().apply(&Session::new("new".into()), false, |_, _, _| panic!("stale window"));
    }, vec![stale], TIMEOUT).unwrap();
    assert!(rows[0].as_ref().unwrap_err().contains("다른 창"));
}

#[test]
fn two_live_connections_each_apply_once_and_get_their_own_answer() {
    let pid = std::process::id();
    let inbox = Inbox::start(&eframe::egui::Context::default());
    let start = Instant::now();
    loop {
        #[cfg(unix)]
        let ready = unix::connect(pid).is_ok();
        #[cfg(windows)]
        let ready = windows::connect(pid).is_ok();
        if ready {
            break;
        }
        assert!(start.elapsed() < TIMEOUT);
        thread::sleep(Duration::from_millis(10));
    }
    let clients = [12, 45].map(|frame| {
        thread::spawn(move || {
            let request = Request {
                frame: Some(frame),
                ..Default::default()
            };
            let rows = send(pid, vec![request]).unwrap();
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].as_ref().unwrap()["frame"], frame);
        })
    });
    let mut applied = Vec::new();
    for _ in 0..2 {
        inbox
            .incoming
            .recv_timeout(TIMEOUT)
            .unwrap()
            .apply(&inbox.session, true, |_, _, r| {
                applied.push(r.frame.unwrap());
                Ok(json!({"frame":r.frame}))
            });
    }
    for client in clients {
        client.join().unwrap();
    }
    applied.sort();
    assert_eq!(applied, [12, 45]);
    assert!(inbox.next().is_none());
}

#[test]
fn sender_deadline_survives_wire_delay_before_dispatch() {
    let mut request = Request {
        frame: Some(6),
        ..Default::default()
    };
    request.prepare();
    request.deadline_ms = Some(1);
    let mut packet = Vec::new();
    write_packet(&mut packet, &[request], INPUT).unwrap();
    let requests = read_packet(&mut packet.as_slice(), INPUT).unwrap();
    let (tx, rx) = mpsc::channel();
    let rows = dispatch(
        &tx,
        || {
            let batch: Batch = rx.recv().unwrap();
            batch.apply(&Session::new("window".into()), true, |_, _, _| panic!("expired change"));
        },
        requests,
        TIMEOUT,
    )
    .unwrap();
    assert_eq!(rows[0], Err(LATE.into()));
}

#[test]
fn retry_and_lookup_after_lost_reply_never_repeat_a_change() {
    let session = Session::new("window".into());
    let mut request = Request {
        frame: Some(6),
        ..Default::default()
    };
    request.prepare();
    let (reply, lost) = mpsc::channel();
    drop(lost);
    Batch {
        reply,
        expires: Instant::now() + TIMEOUT,
        requests: vec![request.clone()],
    }
    .apply(&session, true, |id, _, _| {
        assert_eq!(Some(id), request.id.as_deref());
        Ok(json!({"frame":6}))
    });
    let mut lookup = Request {
        lookup: true,
        id: request.id.clone(),
        ..Default::default()
    };
    lookup.prepare();
    let unknown = Request {
        id: Some("unknown".into()),
        ..lookup.clone()
    };
    let (reply, rx) = mpsc::channel();
    Batch {
        reply,
        expires: Instant::now() + TIMEOUT,
        requests: vec![request, lookup],
    }
    .apply(&session, true, |_, _, _| panic!("duplicate or lookup was applied"));
    let rows = rx.recv().unwrap().unwrap();
    assert_eq!(rows[0].as_ref().unwrap()["frame"], 6);
    assert_eq!(rows[1], rows[0]);
    let (reply, rx) = mpsc::channel();
    Batch { reply, expires: Instant::now() + TIMEOUT, requests: vec![unknown] }
        .apply(&session, true, |_, _, _| panic!("unknown lookup executed"));
    assert!(rx.recv().unwrap().unwrap()[0].is_err());
}

#[test]
fn oversized_response_keeps_each_success_and_error() {
    let mut rows = vec![Ok(json!({"text":"x".repeat(134_000)})); 128];
    rows[7] = Err("unknown marker".into());
    let mut wire = Vec::new();
    write_reply(&mut wire, Ok(rows)).unwrap();
    let rows = read_packet::<Reply>(&mut wire.as_slice(), OUTPUT).unwrap().unwrap();
    assert_eq!(rows.len(), 128);
    assert_eq!(rows[7], Err("unknown marker".into()));
    assert_eq!(rows[127], Ok(json!({"state_omitted":true})));
}
