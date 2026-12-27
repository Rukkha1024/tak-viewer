//! Synthetic recordings need no external take.
use super::*;

pub(super) fn texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(s: &egui::Shape, out: &mut Vec<String>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            _ => {}
        }
    }
    let mut v = vec![];
    for s in &out.shapes { walk(&s.shape, &mut v); }
    v
}
#[test]
fn last_signs() {
    use crate::model::action_studio::Who;
    let root = TempDir::new("last");
    let start = json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":[0.,0.,1200.,760.],"views":[],"active_view":1}}});
    let src = [json!({"actor":"user","by":"keyboard","via":"text_field"}), json!({"actor":"unknown","by":"unknown"}), json!({"actor":"agent","by":"command"}), json!({"actor":"user","by":"mouse"})];
    let mut rows = vec![start];
    for (i, s) in src.iter().enumerate() { rows.push(json!({"kind":"search","seq":i+2,"elapsed_ms":1000+i*3000,"text":"same words","source":s,"details":{}})); }
    rows.push(json!({"kind":"stop","seq":6,"elapsed_ms":14000,"details":{}}));
    let p = root.join("actions.jsonl"); std::fs::write(&p, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    let r = Recording::load(&p, None).unwrap();
    let who: Vec<_> = r.studio.actions().iter().map(|a| (a.who, a.keys.clone())).collect();
    assert_eq!(who, [(Who::Shortcut, "Keyboard".into()), (Who::Other, String::new()), (Who::Agent, String::new()), (Who::Mouse, String::new())]);
    let mut show = Show::new(r, [1200., 862.], 1.);
    let mut signs = vec![];
    for i in 0..4 {
        show.p.at = 1500. + i as f64 * 3000.;
        let out = egui::Context::default().run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400., 910.))), ..Default::default() }, |c| show.p.edit_frame(c, None, 0.));
        if i == 0 { assert!(texts(&out).iter().any(|t| t == "Cursor position is estimated."), "{:?}", texts(&out)); }
        signs.push(out.shapes.iter().filter(|s| s.clip_rect.height() < 59. && s.clip_rect.top() > 400. && s.clip_rect.top() < 620.).map(|s| format!("{:?}", s.shape)).collect::<Vec<_>>());
    }
    for a in 0..4 { assert!(!signs[a].is_empty()); for b in 0..a { assert_ne!(signs[a], signs[b], "{a} and {b} look the same"); } }
}

fn old(rows: &[Value]) -> Player {
    let dir = TempDir::new("last");
    let path = dir.join("actions.jsonl");
    std::fs::write(&path, rows.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")).unwrap();
    Player::new(&egui::Context::default(), Recording::load(&path, None).unwrap())
}

fn drag() -> Player {
    old(&[
        json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{
            "inner":[0,0,1200,760],"active_view":1,"views":[{"camera":{"rect":[100,100,400,300]}}]}}}),
        json!({"kind":"camera_start","seq":2,"elapsed_ms":100,"text":"orbit","source":{"actor":"user","by":"mouse"},
            "details":{"gesture":1,"context":{"view":1},"before":{"yaw":1}}}),
        json!({"kind":"path","seq":3,"details":{"view":1,"what":"camera","gesture":1,
            "fields":["seq","ms","yaw"],"samples":[[3,160,0.5]]}}),
        json!({"kind":"camera_end","seq":4,"elapsed_ms":200,"source":{"by":"mouse"},
            "details":{"gesture":1,"before":{"yaw":1},"after":{"yaw":0.5}}}),
        json!({"kind":"stop","seq":5,"elapsed_ms":5000,"details":{}})
    ])
}

#[test]
fn last_camera_bounds() {
    let p = drag();
    for ms in [100,160] {
        assert_eq!(p.film.pointer_at(ms).pos, Some(egui::pos2(388.,288.)));
    }
}

#[test]
fn last_old_edits() {
    let mut p = drag();
    let ctx = egui::Context::default();
    for edited in [false, true] {
        if edited { assert!(p.studio.cut(2000.)); }
        let out = ctx.run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.,910.))),
            ..Default::default() }, |c| p.edit_frame(c,None,0.));
        assert_eq!(texts(&out).iter().any(|t| t.contains("저장할 수 없어요")), edited);
    }
}

#[test]
fn last_notice_width() {
    let mut p=drag();
    p.missing=vec!["folder contents","open window or menu","inactive tab editors"];
    for width in [900.,1200.] {
        for (storage,warning,expected) in [
            ("편집 저장 실패. 파일을 열 수 없어요. 위치를 확인해 주세요.","녹화 끝이 잘렸어요. 남은 부분만 볼 수 있어요.","편집 저장 실패"),
            ("","녹화 끝이 잘렸어요. 남은 부분만 볼 수 있어요. Reopened file. Unsaved marker edits may differ.","녹화 끝"),
            ("","Reopened file. Unsaved marker edits may differ.","저장하기 전의 마커"),
            ("","","화면에서 빠진 항목"),
            ("","Markers not shown: LONG","보이지 않는 마커"),
        ] {
            p.storage=storage.into();
            p.warning=warning.replace("LONG",&"긴 이름 ".repeat(200));
            let out=egui::Context::default().run(egui::RawInput { screen_rect:Some(Rect::from_min_size(Pos2::ZERO,Vec2::new(width,820.))), ..Default::default() },|ctx|p.edit_frame(ctx,None,0.));
            let line=out.shapes.iter().find_map(|shape|match &shape.shape {
                egui::Shape::Text(t) if t.galley.text().starts_with(expected)=>Some(t),
                _=>None,
            }).unwrap_or_else(||panic!("{:?}",texts(&out)));
            let text=line.galley.text();
            println!("NOTICE {width} {text}");
            assert!(line.galley.size().x <= width-226.);
            if !storage.is_empty() {assert!(text.ends_with("외 2개"));}
            if warning.contains("LONG") { assert!(text.contains('…') && p.editor.notice.len()>text.len()); }
        }
    }
}

#[test]
fn last_removed_click() {
    let mut p=old(&[
        json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":[0,0,1200,760],"views":[]}}}),
        json!({"kind":"path","seq":2,"details":{"what":"pointer","view":0,
            "fields":["seq","ms","x","y","buttons"],"samples":[[2,4000,150,100,1],[3,4100,150,100,0]]}}),
        json!({"kind":"stop","seq":4,"elapsed_ms":5000,"details":{}})
    ]);
    assert!(p.fitted_pointer(4450,false).unwrap().click.is_some());
    assert!(p.studio.cut(3400.) && p.studio.cut(4400.) && p.studio.set_removed(1,true));
    assert!(p.fitted_pointer(4000,false).is_none());
    assert!(p.fitted_pointer(4450,false).unwrap().click.is_none());
}

#[test]
fn last_resize() {
    let mut p = old(&[
        json!({"kind":"start","seq":1,"elapsed_ms":0,"details":{"format":2,"state":{"inner":[0,0,1200,760],"views":[]}}}),
        json!({"kind":"menu","seq":2,"elapsed_ms":10,"text":"Test","source":{"actor":"user","by":"mouse"},"details":{}}),
        json!({"kind":"state","seq":3,"elapsed_ms":100,"details":{"inner":[0,0,600,380],"views":[]}}),
        json!({"kind":"path","seq":4,"details":{"what":"pointer","view":0,
            "fields":["seq","ms","x","y","buttons"],"samples":[[4,200,150,100,1]]}}),
        json!({"kind":"stop","seq":5,"elapsed_ms":500,"details":{}})
    ]);
    let pointer = p.fitted_pointer(200,false).unwrap();
    assert_eq!(pointer.at,[300.,200.]);
    assert_eq!(pointer.click.unwrap().0,pointer.at);
}

#[test]
fn last_list_and_button() {
    let root = TempDir::new("last_list");
    let dir = root.join("takes");
    takes(&dir);
    let mut run = begin(&dir, "a.takm");
    let ctx = run.ctx.clone();
    run.app.toggle_action_log(&ctx);
    steps(&mut run, 4);
    let file = finish(&mut run);
    assert_eq!(start_time(0), "");
    for ext in ["tak","C3D","takm"] {
        assert_eq!(recording_file(file.with_extension(ext)), Some(file.clone()));
    }
    let mut list = Recordings::default();
    list.open(&ctx, crate::model::action_source::unknown_source(), Some(file.with_extension("c3d")));
    list.rows = list.pending.take().unwrap().recv_timeout(Duration::from_secs(10)).unwrap();
    let row = &list.rows[0];
    assert_eq!(row.0,file);
    assert_eq!(row.2.as_deref(),Some(tak_core::takm::actions::list(&file).unwrap()[0].id.as_str()));
    assert!(row.1.contains(" · 20"), "{}",row.1);
    run.app.action_log.saved_log = Some(file);
    run.app.action_log.note = Some(("Actions saved".into(), 0.));
    let out = ctx.run(egui::RawInput { time:Some(60.), ..Default::default() }, |c| run.app.status_bar(c));
    assert!(texts(&out).iter().any(|t| t == "Watch"));
    assert!(!texts(&out).iter().any(|t| t == "Actions saved"));
    run.app.toggle_action_log(&ctx);
    assert!(run.app.action_log.saved_log.is_none());
    let saved = finish(&mut run);
    run.app.action_log.saved_log = Some(saved);
    run.app.close_view(0);
    let out = ctx.run(egui::RawInput::default(), |c| run.app.status_bar(c));
    assert!(!texts(&out).iter().any(|t| t == "Watch"));
    assert!(run.app.action_log.saved_log.is_none());
}
