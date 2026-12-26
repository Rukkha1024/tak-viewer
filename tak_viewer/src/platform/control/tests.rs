use super::*;
use serde_json::json;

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
    assert!(rows[2].as_ref().unwrap_err().contains("다른 창"));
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
        requests: vec![request, lookup, unknown],
    }
    .apply(&session, true, |_, _, _| panic!("duplicate or lookup was applied"));
    let rows = rx.recv().unwrap().unwrap();
    assert_eq!(rows[0].as_ref().unwrap()["frame"], 6);
    assert_eq!(rows[1], rows[0]);
    assert!(rows[2].is_err());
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
