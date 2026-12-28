use super::*;

#[test]
fn action_smooth_all_fragments() {
    let root = TempDir::new("smooth_parts");
    let path = root.join("walk.takm");
    let bytes = tak_core::sample_tak::sample_full_body_tak(1800, |name, frame| {
        let t = frame as f32 * 0.13 + name.bytes().map(u32::from).sum::<u32>() as f32;
        Some([t.sin(), (t*1.7).cos(), (t*0.73).sin()])
    });
    tak_core::takm::write(&mut std::fs::File::create(&path).unwrap(), &bytes, "walk.tak", "").unwrap();
    let mut run = begin(&root, "walk.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run,3);
    edit::watch::test_edit(&mut run.app,&ctx,"smooth");
    for _ in 0..2000 {
        steps(&mut run,2);
        if !run.app.marker_job_running(0) && run.app.views[0].edit_refresh.is_none() { break; }
    }
    assert!(run.app.views[0].marker_dirty());
    finish(&mut run);
    let raw = tak_core::takm::actions::read(&path,&tak_core::takm::actions::list(&path).unwrap()[0].id).unwrap();
    let parts = String::from_utf8_lossy(&raw).matches("marker_part").count();
    let render = |flags: &[&str]| {
        let mut out = Vec::new();
        let args = std::iter::once(path.display().to_string()).chain(flags.iter().map(|s|s.to_string())).collect::<Vec<_>>();
        assert_eq!(crate::command::read_actions::run_to(&args,&mut out),0);
        String::from_utf8(out).unwrap()
    };
    let list = render(&[]);
    let counts = render(&["--counts"]);
    println!("SMOOTH {parts} parts\n{list}COUNTS\n{counts}END_SMOOTH");
    assert!(parts>1);
    assert!(!list.contains("Other action") && !counts.contains("Other action"));
    assert_eq!(list.matches("Smooth ·").count(),1);
    let rows: Value = serde_json::from_str(&render(&["--all","--json"])).unwrap();
    let replay = Recording::load(&path,None).unwrap();
    let items = rows["items"].as_array().unwrap();
    assert!(!items.iter().any(|r| r["kind"]=="marker_part"));
    let part = raw.split(|b| *b==b'\n').filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|r|r["kind"]=="marker_part").unwrap();
    let joined = items.iter().filter(|r|r["seq"]==part["seq"]).collect::<Vec<_>>();
    assert_eq!(joined.len(),1);
    assert_eq!(joined[0]["source"]["actor"], "program");
    assert_eq!(replay.timeline.rows.iter().filter(|(_,row)|row == joined[0]).count(),1);
    assert_eq!(replay.timeline.rows.iter().flat_map(|(_,r)|edit::watch::changes(r)).count(),1);
}

#[test]
fn action_recording_parity() {
    let root = TempDir::new("action_parity");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.start_test_action_log(&ctx, root.join("log"));
    steps(&mut run, 3);
    for stopper in [json!({"actor":"user","by":"keyboard","shortcut":"Space"}),
                    json!({"actor":"user","by":"mouse","via":"button"})] {
        run.app.action_log.emit(crate::model::action_source::ActionSource::program(),
            "playback_end", "Playback ended", json!({"stopper":stopper,"reason":"control"}));
    }
    let log = finish(&mut run);
    action_log_writer::embed_test_session(&path, &std::fs::read(&log).unwrap());
    let read = |file: &Path, flags: &[&str]| {
        let mut args = vec![file.display().to_string()];
        args.extend(flags.iter().map(|s| s.to_string()));
        let mut out = Vec::new();
        assert_eq!(crate::command::read_actions::run_to(&args, &mut out), 0);
        String::from_utf8(out).unwrap()
    };
    println!("legacy {}embedded {}", read(&log, &[]), read(&path, &[]));
    for args in ["", "--all", "--counts", "--json", "--counts --json"] {
        let args: Vec<_> = args.split_whitespace().collect();
        assert_eq!(read(&log, &args).replace(&json!(path).to_string(), "\"this file\""), read(&path, &args));
    }
}

#[test]
fn replay_action_graph_parity() {
    use crate::model::graph_cells::{Axes, Cell, Joint, Layout};
    let root = TempDir::new("graph_parity");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("d.takm");
    let mut run = begin(&dir, "d.takm");
    run.app.set_graph_float(false);
    run.app.show_pane(Pane::Graph);
    let mut grid = Layout::default();
    grid.rows = 4;
    grid.cols = 2;
    grid.chosen = true;
    grid.cells = vec![Cell::com(Axes::only(0), None), Cell::com(Axes::only(1), None),
        Cell::com(Axes::only(2), None), Joint::Hip.sides()[0].clone(), Cell::Tracks,
        Cell::Combined, Cell::Selected { axes: Axes::default() },
        Cell::Marker { name:"M".into(), group:String::new(), uid:None, binding:None, axes:Axes::default() }]
        .into_iter().map(Some).collect();
    run.app.views[0].graph.layout = Some(grid);
    steps(&mut run, 5);
    run.app.start_test_action_log(&run.ctx.clone(), root.join("log"));
    steps(&mut run, 3);
    let d = run.app.views[0].data.clone().unwrap();
    let mut channels = Layout::channels();
    channels.fill_grid(&d, 0);
    run.app.views[0].graph.layout = Some(channels);
    run.app.settings.scene.anatomy_display.xray = true;
    run.app.views[0].filters.lock().unwrap().devices.entry(0).or_default().settings =
        crate::model::device_filter::Settings { enabled:true, show_raw:false,
            steps:vec![tak_core::signal::Step::Demean, tak_core::signal::Step::Rectify] };
    steps(&mut run, 5);
    run.app.views[0].graph.layout = Some(Layout::plates(&d));
    steps(&mut run, 4);
    let log = finish(&mut run);
    let mut old = Recording::load(&log, None).unwrap();
    let bytes = std::fs::read(&log).unwrap();
    action_log_writer::embed_test_session(&path, &bytes);
    let mut new = Recording::load(&path, None).unwrap();
    let first = &new.timeline.rows[0].1["details"]["state"]["views"][0]["graph"];
    assert_eq!((first["rows"].as_u64(),first["cols"].as_u64()),(Some(4),Some(2)));
    let normalize = |value: &Value| {
        let mut v: Value = serde_json::from_str(&value.to_string()
            .replace(&json!(path).to_string(), "\"this file\"")).unwrap();
        fn clean(v: &mut Value) {
            match v {
                Value::Array(a) => a.iter_mut().for_each(clean),
                Value::Object(m) => {
                    for k in ["messages","comment_types","channel_names","layout_name","scope"] { m.remove(k); }
                    if let Some(tabs) = m.get_mut("tabs").and_then(Value::as_array_mut) {
                        for t in tabs {
                            if let Some(name) = t.get_mut(1) {
                                if !name.as_str().is_some_and(|n| n.starts_with("tab")) { *name = json!("[hidden]"); }
                            }
                        }
                    }
                    m.values_mut().for_each(clean);
                }
                _ => (),
            }
        }
        clean(&mut v);
        v
    };
    assert_eq!(old.timeline.rows.len(), new.timeline.rows.len());
    let reference = root.join("reference.jsonl");
    let normalized = String::from_utf8(bytes).unwrap().lines().map(|line| {
        normalize(&serde_json::from_str(line).unwrap()).to_string() + "\n"
    }).collect::<String>();
    std::fs::write(&reference, normalized).unwrap();
    for flags in ["--all --json","--at 0","--at 0 --json","--at 60000 --json"] {
        let read = |file: &Path| {
            let mut args = vec![file.display().to_string()];
            args.extend(flags.split_whitespace().map(str::to_owned));
            let mut result = Vec::new();
            assert_eq!(crate::command::read_actions::run_to(&args, &mut result),0);
            String::from_utf8(result).unwrap()
        };
        assert_eq!(read(&reference), read(&path), "{flags}");
    }
    for ((_,a),(_,b)) in old.timeline.rows.iter().zip(&new.timeline.rows) {
        assert_eq!(normalize(a), normalize(b), "row {}", a["seq"]);
    }
    let cues = |r: &Recording| r.timeline.cues.iter().map(|c| (c.ms,c.key,c.text.clone())).collect::<Vec<_>>();
    assert_eq!(cues(&old), cues(&new));
    let times: Vec<_> = (1..=old.timeline.count()).map(|seq| old.timeline.time_of(seq as u64)).collect();
    for &ms in &times {
        assert_eq!(normalize(old.timeline.seek(ms)), normalize(new.timeline.seek(ms)), "{ms}");
    }
    let mut a = Show::new(old,[1600.,1062.],1.);
    let mut b = Show::new(new,[1600.,1062.],1.);
    for ms in [0, times[times.len()/2], *times.last().unwrap()] {
        a.to(ms);
        b.to(ms);
        assert_eq!(picture(&a.p.app,&a.ctx),picture(&b.p.app,&b.ctx), "{ms}");
        assert_eq!(a.p.app.settings.scene, b.p.app.settings.scene);
        assert_eq!(a.p.app.settings.marker_order, b.p.app.settings.marker_order);
        assert_eq!(a.p.app.settings.marker_orders, b.p.app.settings.marker_orders);
    }
}

#[test]
fn replay_action_legacy_missing_fields() {
    let root = TempDir::new("old_filter");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("a.takm");
    let raw = br#"{"kind":"start","seq":1,"elapsed_ms":0,"text":"start","details":{"format":2,"state":{"views":[{"frame":1,"file":{"path":"this file"}}]}}}
{"kind":"playback_end","seq":2,"elapsed_ms":5,"text":"playback end","details":{}}
{"kind":"selection","seq":3,"elapsed_ms":6,"text":"selection","source":{"actor":"user","by":"mouse"},"details":{"context":{"file":"this file","view":1},"data":{"parts":[{"data":{"change":null}}]}}}
{"kind":"state","seq":4,"elapsed_ms":7,"details":{"state":{"views":{"0":{"order":[],"selected":[]}}}}}
{"kind":"stop","seq":5,"elapsed_ms":10,"text":"stop","details":{}}
"#;
    let mut recording = tak_core::takm::actions::Recording::open(&path).unwrap();
    recording.finish(0,10,raw).unwrap();
    drop(recording);
    let mut out = Vec::new();
    assert_eq!(crate::command::read_actions::run_to(&[path.display().to_string()], &mut out),0);
    assert!(String::from_utf8(out).unwrap().contains("reason unknown"));
    let mut old = Recording::load(&path,None).unwrap();
    assert!(old.studio.actions().iter().any(|a| a.caption == "Picked a marker"));
    assert_eq!(old.timeline.seek(5)["views"][0]["frame"],1);
    Show::new(old,[1600.,1062.],1.).to(5);
}

#[cfg(target_os="linux")]
#[test]
#[ignore = "large TAKM as extra test filter, run alone for peak RSS"]
fn recording_embedded_200() {
    use crate::model::action_replay::{markers::{Track,pack,result_digest},take_digest};
    let root = TempDir::new("memory");
    let path = root.join("large.takm");
    let input = std::env::args_os().map(PathBuf::from).find(|p|tak_core::takm::is_takm_path(p)).unwrap();
    std::fs::copy(input,&path).unwrap();
    {
        let take = tak_core::tak::read_take(&path).unwrap();
        let order: Vec<_> = take.trajectories.iter().map(Track::present).collect();
        let pos = take.trajectories.iter().enumerate().filter(|(_,t)|!t.frames.is_empty())
            .min_by_key(|(_,t)|t.frames.len().abs_diff(1500)).unwrap().0;
        let mut t = take.trajectories[pos].clone();
        println!("tracks={} frames={} edited samples={} opened={} MiB",order.len(),take.frame_count(),t.frames.len(),rss());
        let mut before = order[pos].clone();
        let mut raw = Vec::new();
        let mut row = |seq:u64,ms:u64,mut v:Value| {
            v["seq"]=seq.into();
            v["elapsed_ms"]=ms.into();
            serde_json::to_writer(&mut raw,&v).unwrap();
            raw.push(b'\n');
        };
        row(1,0,json!({"kind":"start","details":{"format":2,"marker_digest":take_digest(&take),
            "state":{"views":[{"file":{"path":path}}]}}}));
        for n in 1..=200u64 {
            let seq = 3*n-1;
            t.xyz[0][0]=n as f32;
            let after=Track::present(&t);
            let samples: Vec<_> = t.frames.iter().zip(t.xyz.iter()).map(|(&f,&p)|tak_core::edit::RawSample::new(f,p)).collect();
            let archive=json!({"doc":0,"start":(n==1).then_some(&order),"delta":[[before,after,pos]],
                "images":{(after.key.clone()):pack(&samples).unwrap()},"omitted":[]});
            let data=json!({"file":path,"marker_start":archive,"change":{"changes":[{
                "uid":tak_core::tak::uid_hex(&t.uid),"before":before.name,"after":after.name}]}});
            row(seq,n,json!({"kind":"edit_request","details":{"context":{"file":path},"request":{}}}));
            row(seq+1,n,json!({"kind":"edit","source":{"cause":seq},"details":{"data":{"parts":[{"data":data}]}}}));
            let hash=result_digest(&[Some(after.clone())],&vec![]);
            row(seq+2,n,json!({"kind":"edit_result","source":{"cause":seq},"details":{"accepted":true,"marker_sha256":hash}}));
            before=after;
        }
        row(602,201,json!({"kind":"stop","details":{}}));
        action_log_writer::embed_test_session(&path,&raw);
    }
    let before=rss();
    let start=Instant::now();
    let r=Recording::load(&path,None).unwrap();
    println!("load={:?} before={} MiB after={} MiB peak={} MiB",start.elapsed(),before,rss(),vz_peak());
    assert!(r.warning.is_empty(),"{}",r.warning);
    let images=&r.edits[&path];
    assert_eq!(images.len(),201);
    let uid=edit::watch::changes(&r.timeline.rows[2].1).next().unwrap()["change"]["changes"][0]["uid"].clone();
    for n in (1..=200).map(|i|i*97%200+1) {
        let track=images[n].1.take.trajectories.iter().find(|t|tak_core::tak::uid_hex(&t.uid)==uid.as_str().unwrap()).unwrap();
        assert_eq!(track.xyz[0][0],n as f32);
    }
}

#[test]
fn recording_cut_two_processes() {
    use tak_core::{takm,test_support::{ChildGuard,child_test}};
    const KEY: &str = "TAK_REPLAY_TEST_COPY";
    if let Some(path) = std::env::var_os(KEY) {
        let r = Recording::load(Path::new(&path),None).unwrap();
        let mut p = Player::new(&egui::Context::default(),r);
        let key = p.studio.actions().iter().position(|a|a.keys=="Ctrl+S").unwrap();
        assert!(p.studio.hide_key(key,true));
        assert!(p.studio.trim(0,0.,40000.));
        p.dirty = Some(0.);
        p.finish();
        assert!(p.storage.is_empty(),"{}",p.storage);
        return;
    }
    for layout in 1..=3 {
        let dir = TempDir::new("two_windows");
        let path = dir.join("walk.takm");
        let raw = tak_core::sample_tak::sample_tak_for_label_walk();
        if layout==3 {
            let seed = dir.join("seed.bin");
            std::fs::write(&seed,raw).unwrap();
            let input = dir.join("walk.c3d");
            tak_core::c3d::Source::read(&seed).unwrap().save(&Default::default(),&input,tak_core::c3d::Taken::Refuse).unwrap();
            assert_eq!(takm::convert(&input,None).unwrap().out,path);
        } else {
            let mut bytes = Vec::new();
            takm::write(&mut bytes,&raw,"synthetic.tak","").unwrap();
            if layout==1 { std::fs::write(&path,bytes).unwrap(); }
            else { takm::write_v2_from_v1(&mut std::fs::File::create(&path).unwrap(),&bytes).unwrap(); }
        }
        let mut run = begin(&dir,"walk.takm");
        let ctx = run.ctx.clone();
        run.app.start_test_action_log(&ctx,dir.join("log"));
        steps(&mut run,3);
        let log = finish(&mut run);
        let mut rows:Vec<Value> = std::fs::read_to_string(&log).unwrap().lines()
            .map(|s|serde_json::from_str(s).unwrap()).collect();
        let mut stop=rows.pop().unwrap();
        let seq=stop["seq"].as_u64().unwrap();
        for (n,key) in ["Ctrl+Z","Ctrl+S"].into_iter().enumerate() {
            rows.push(json!({"kind":"menu","seq":seq+n as u64,"elapsed_ms":50000+n*1000,
                "text":"Save","source":{"actor":"user","by":"keyboard","shortcut":key},"details":{}}));
        }
        stop["seq"]=json!(seq+2);
        stop["elapsed_ms"]=json!(60000);
        rows.push(stop);
        let bytes = rows.iter().map(|row|format!("{row}\n")).collect::<String>();
        action_log_writer::embed_test_session(&path,bytes.as_bytes());
        drop(run);
        let mut run = begin(&dir,"walk.takm");
        let ctx = run.ctx.clone();
        let old = crate::model::action_replay::take_digest(&tak_core::tak::read_take(&path).unwrap());
        let (ticket,reply) = crate::platform::control::Ticket::test_pair();
        run.app.live_edit(&ctx,br#"[{"op":"delete","tracks":["A"],"range":[1,1]}]"#.to_vec(),ticket,false).unwrap();
        for _ in 0..100 {
            steps(&mut run,3);
            if !run.app.marker_job_running(0) && run.app.views[0].edit_refresh.is_none() { break; }
        }
        reply.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_or_else(|e| panic!("layout {layout}: {e}"));
        assert!(run.app.views[0].marker_dirty());
        let expected = crate::model::action_replay::take_digest(&run.app.views[0].data.as_ref().unwrap().take);
        assert_ne!(expected,old);
        ChildGuard(child_test(module_path!(),"recording_cut_two_processes").env(KEY,&path).spawn().unwrap()).assert_one_passed();
        let mut player = Player::new(&egui::Context::default(), Recording::load(&path, None).unwrap());
        assert!(player.studio.cut(20000.));
        player.dirty = Some(0.);
        run.app.save_markers(&ctx,0,false,false);
        for _ in 0..100 {
            steps(&mut run,3);
            if !run.app.marker_saving(0) { break; }
        }
        assert!(!run.app.views[0].marker_dirty(),"layout {layout}");
        drop(run);
        assert_eq!(crate::model::action_replay::take_digest(&tak_core::tak::read_take(&path).unwrap()),expected);
        player.finish();
        assert!(player.storage.is_empty(), "{}", player.storage);
        let studio=Recording::load(&path,None).unwrap().studio;
        assert_eq!(studio.clips().len(), 2);
        assert_eq!(studio.output_len(),40000.);
        for (n,key) in ["Ctrl+Z","Ctrl+S"].into_iter().enumerate() {
            let i=studio.actions().iter().position(|a|a.seq==seq+n as u64).unwrap();
            assert_eq!(studio.actions()[i].keys,key);
            assert_eq!(studio.hidden(i),n==1);
        }
        println!("layout {layout} saved marker and cut");
    }
}

#[test]
fn recording_caption_targets() {
    let root = TempDir::new("caption");
    let dir = root.join("w");
    takes(&dir);
    let path = dir.join("a.takm");
    let mut run = begin(&dir,"a.takm");
    let ctx = run.ctx.clone();
    run.app.start_test_action_log(&ctx,root.join("log"));
    steps(&mut run,3);
    let log = finish(&mut run);
    let mut rows:Vec<Value> = std::fs::read_to_string(&log).unwrap().lines()
        .map(|s|serde_json::from_str(s).unwrap()).collect();
    let mut stop = rows.pop().unwrap();
    let seq = stop["seq"].as_u64().unwrap();
    for (n,title) in ["Record my actions","Smooth","Go to frame 7","Save"].iter().enumerate() {
        rows.push(json!({"kind":"menu","seq":seq+n as u64,"elapsed_ms":500+n*1000,"text":format!("{title} [mouse]"),
            "source":{"actor":"user","by":"mouse","rect":[100+n,200,180,260]},"details":{}}));
    }
    let marker = &run.app.views[0].data.as_ref().unwrap().markers[0].name;
    rows.push(json!({"kind":"state","seq":seq+4,"elapsed_ms":4490,"text":"Screen",
        "details":{"views":{"0":{"selected":[0],"order":[0]}}}}));
    rows.push(json!({"kind":"selection","seq":seq+5,"elapsed_ms":4500,"text":"Selection",
        "source":{"actor":"user","by":"mouse","pos":[220,330]},
        "details":{"context":{"file":path,"view":1,"frame":1},"data":{"parts":[{"data":{"data":{
            "file":path,"change":{"after":{"markers":[marker],"indices":[0]}}
        }}}]}}}));
    for (n,ms) in [40000,50000].into_iter().enumerate() {
        rows.push(json!({"kind":"menu","seq":seq+6+n as u64,"elapsed_ms":ms,"text":"Save",
            "source":{"actor":"user","by":"mouse","pos":[110,170]},"details":{}}));
    }
    rows.push(json!({"kind":"menu","seq":seq+8,"elapsed_ms":55000,"text":"Save",
        "source":{"actor":"user","by":"keyboard","shortcut":"Ctrl+S"},"details":{}}));
    stop["seq"]=json!(seq+9);
    stop["elapsed_ms"]=json!(60000);
    rows.push(stop);
    let bytes = rows.iter().map(|row|format!("{row}\n")).collect::<String>();
    std::fs::write(&log,&bytes).unwrap();
    let old = Recording::load(&log,None).unwrap();
    action_log_writer::embed_test_session(&path,bytes.as_bytes());
    let new = Recording::load(&path,None).unwrap();
    let captions = |s:&Studio| s.actions().iter().map(|a|(a.caption.clone(),a.target,a.start,a.length,a.keys.clone())).collect::<Vec<_>>();
    assert_eq!(captions(&old.studio),captions(&new.studio));
    assert!(new.studio.actions().iter().any(|a|a.caption=="Smooth the track" && a.target.is_some()));
    assert_eq!(old.studio.clips(),new.studio.clips());
    assert_eq!(old.studio.zooms(),new.studio.zooms());
    for t in (0..60000).step_by(50) { assert_eq!(old.studio.zoom_at(t as f64),new.studio.zoom_at(t as f64)); }
    assert_eq!(old.storage,NOT_KEPT);
    let open = || Player::new(&ctx,Recording::load(&path,None).unwrap());
    let mut p = open();
    let key = p.studio.actions().iter().position(|a|a.keys=="Ctrl+S").unwrap();
    assert!(p.studio.hide_key(key,true));
    assert!(p.studio.trim(0,0.,40000.));
    assert!(p.studio.zooms().iter().any(|z|z.start<40000. && z.end>40000.));
    let encoded:Value = serde_json::from_slice(&p.studio.encode().unwrap()).unwrap();
    assert_eq!(encoded["hidden"],json!([seq+8]));
    p.dirty=Some(0.);
    p.finish();
    let mut p=open();
    assert_eq!(p.studio.output_len(),40000.);
    assert!(p.studio.hidden(key));
    assert!(p.studio.cut(10000.));
    assert!(p.studio.remove_clip(0));
    p.dirty=Some(0.);
    p.finish();
    let p=open();
    assert_eq!(p.studio.output_len(),30000.);
    assert_eq!(p.studio.clips()[0].start,10000.);
    assert!(p.studio.hidden(key));
    let id = new.id.unwrap();
    for version in [1,2] {
        tak_core::takm::actions::write_edits(&path,&id,version,b"bad").unwrap();
        let mut p = open();
        assert_eq!(p.writer.is_some(),version==1);
        assert_eq!(p.writable,version==1);
        assert!(p.storage.contains(if version==1 {"손상"} else {"업데이트"}));
        assert_eq!(p.studio.output_len(),60000.);
        let read = || tak_core::takm::actions::read_edits(&path,&id,2).unwrap();
        let original=read();
        p.finish();
        assert_eq!(read(),original);
        let mut p=open();
        assert!(p.studio.trim(0,0.,40000.));
        p.dirty=Some(0.);
        p.finish();
        if version==1 {
            assert_eq!(open().studio.output_len(),40000.);
        } else {
            assert!(tak_core::takm::actions::write_edits(&path,&id,1,b"stale").is_err());
            assert_eq!(read(),original);
        }
    }
}

#[test]
#[ignore = "one minute wall clock"]
fn recording_cut_minute() {
    let root = TempDir::new("cut_minute");
    let dir = root.join("w");
    takes(&dir);
    let mut run = begin(&dir,"a.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run,3);
    std::thread::sleep(Duration::from_secs(50));
    let click = ActionSource::user(crate::model::action_source::By::Mouse,None)
        .widget(Rect::from_min_size(Pos2::new(110.,170.),Vec2::splat(30.)));
    run.app.action_log.emit(click,"menu","Save",json!({}));
    std::thread::sleep(Duration::from_secs(10));
    steps(&mut run,3);
    run.app.toggle_action_log(&ctx);
    let path = finish(&mut run);
    assert_eq!(path,dir.join("a.takm"));
    let open = || Player::new(&ctx,Recording::load(&path,None).unwrap());
    let mut p = open();
    let id = p.id.clone().unwrap();
    let bytes = || tak_core::takm::actions::read(&path,&id).unwrap();
    let original = bytes();
    let full = p.studio.length();
    assert!(full >= 60000.);
    assert!(p.studio.actions().iter().any(|a|a.start>=50000. && a.target.is_some()));
    let lock = tak_core::takm::lock_path(&path).unwrap();
    for end in [50000.,40000.] {
        assert!(p.studio.trim(0,0.,end));
        p.dirty = Some(0.);
        if end == 50000. { p.save(); }
    }
    let release = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        drop(lock);
    });
    p.finish();
    release.join().unwrap();
    assert!(p.storage.is_empty(),"{}",p.storage);
    drop(p);
    let mut p = open();
    assert_eq!(p.studio.output_len(),40000.);
    assert!(p.studio.pin(1));
    p.dirty = Some(0.);
    p.finish();
    drop(p);
    assert_eq!(open().studio.output_len(),full);
    assert_eq!(bytes(),original);
    println!("{full} -> 40000 -> {full} ms, {} bytes identical",original.len());
}

#[test]
#[ignore = "large TAKM copy as extra test filter"]
fn recording_large_smooth() {
    use tak_core::takm::actions;
    let input = std::env::args_os().map(PathBuf::from).find(|p| tak_core::takm::is_takm_path(p)).unwrap();
    let root = TempDir::new("large_smooth");
    let path = root.join("walk.takm");
    std::fs::copy(input,&path).unwrap();
    let mut run = begin(&root,"walk.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run,3);
    edit::watch::test_edit(&mut run.app,&ctx,"smooth");
    for _ in 0..2000 {
        steps(&mut run,2);
        if !run.app.marker_job_running(0) && run.app.views[0].edit_refresh.is_none() { break; }
    }
    assert!(run.app.views[0].marker_dirty());
    for i in 0..20 { undo(&mut run,i%2==1); }
    run.app.toggle_action_log(&ctx);
    // Stop then Watch keeps the viewer open until the writer signals completion.
    let wait = Instant::now();
    while run.app.action_log.finishing_paths().next().is_some() {
        steps(&mut run,1);
        assert!(wait.elapsed().as_secs()<120,"{:?}",run.app.action_log.trouble());
    }
    drop(run);
    let info = actions::list(&path).unwrap().remove(0);
    assert!(info.complete);
    let id = info.id;
    let bytes = actions::read(&path,&id).unwrap();
    let largest = bytes.split_inclusive(|b|*b==b'\n').map(|l|l.len()).max().unwrap();
    let text = tak_core::takm::read_tail_text(&path).unwrap();
    let sizes:Vec<_> = text.lines().filter(|s|s.contains(&id)).map(str::len).collect();
    println!("Smooth All expanded={} max_fragment={} stored_rows={} max_stored={} stored_bytes={}",
        bytes.len(),largest,sizes.len(),sizes.iter().max().unwrap(),sizes.iter().sum::<usize>());
    drop((bytes,text));
    let before = rss();
    let t = Instant::now();
    let r = Recording::load(&path,None).unwrap();
    let count = r.timeline.rows.iter().flat_map(|(_,row)|edit::watch::changes(row)).count();
    println!("load {:?} RSS {} -> {} MiB edits={} images={} {}",t.elapsed(),before,rss(),count,
        r.edits.get(&path).map_or(0,Vec::len),r.warning);
    assert_eq!(count,21);
}
