//! Whole editor on the same GL route as the recording window.
use super::*;
use crate::anatomy::offscreen;
use crate::model::action_source::{By,Via};
use egui::{Event,PointerButton};

// Squared second differences in the Link to 3D Selection label.
fn sharpness(image:&egui::ColorImage) -> f64 {
    let mut sum=0.;
    for y in 74..99 {
        for x in 732..884 {
            let gray=|i:usize|image[(i,y)].g() as f64;
            sum+=(gray(x-1)-2.*gray(x)+gray(x+1)).powi(2);
        }
    }
    sum/(25.*152.)
}

#[test]
#[ignore = "pass a test TAKM, {out}/proof and optional old log"]
fn watch_joined() {
    let args=||std::env::args_os().map(PathBuf::from);
    let out=args().find(|p|p.is_absolute() && p.ends_with("proof")).unwrap();
    std::fs::create_dir_all(&out).unwrap();
    let take=args().find(|p|tak_core::takm::is_takm_path(p)).unwrap();
    let ctx=egui::Context::default();
    let mut app=TakViewerApp::build(&ctx,None,vec![take.clone()],None,None);
    let start=Instant::now();
    let step=|app:&mut TakViewerApp| {
        let r=Rect::from_min_size(Pos2::ZERO,Vec2::new(1200.,760.));
        let _=ctx.run(headless::frame_input(r,start,vec![]),|c|app.frame(c));
    };
    while app.view().data.is_none() || app.view().busy() {
        assert!(start.elapsed().as_secs()<20);
        step(&mut app);
    }
    app.view_mut().pb.set_frame(21,0.);
    step(&mut app);
    let v=app.view();
    let (index,pos)=v.data.as_ref().unwrap().markers.iter().enumerate().find_map(|(i,m)| {
        let p=v.cam.view(v.scene_rect).project(m.position(v.pb.frame)?)?.0;
        v.scene_rect.contains(p).then_some((i,p))
    }).unwrap();
    app.start_test_action_log(&ctx,out.join("joined"));
    let pause=|ms|std::thread::sleep(Duration::from_millis(ms));
    pause(1100);
    let mouse=ActionSource::user(By::Mouse,Some(Via::Scene)).widget(Rect::from_center_size(pos,Vec2::splat(6.)));
    app.view_mut().select(index,false);
    app.remember_view_source(app.active,"selection",mouse);
    step(&mut app);
    pause(520);
    app.log_action_from(ActionSource::shortcut("C"),"menu","Fill gaps",||serde_json::Value::Null);
    step(&mut app);
    pause(1230);
    app.log_action_from(ActionSource::shortcut("Ctrl+Z"),"menu","Undo",||serde_json::Value::Null);
    step(&mut app);
    pause(1250);
    step(&mut app);
    let log=app.finish_action_log().unwrap().unwrap();
    let old=args().find(|p|p.extension().is_some_and(|e|e=="jsonl"));
    for (prefix,log) in std::iter::once(("take",log)).chain(old.map(|p|("old",p))) {
        let rec=Recording::load(&log,Some(take.clone())).unwrap();
        println!("{prefix} {} actions, {} zooms",rec.studio.actions().len(),rec.studio.zooms().len());
        let mut window=offscreen::Context::new([1400,910]).unwrap();
        let outer=egui::Context::default();
        theme::install_fonts(&outer);
        theme::apply(&outer);
        let mut pic=picture::Picture::new(&outer,window.gl.clone(),|t|window.painter.register_native_texture(t)).unwrap();
        let mut p=Player::new(&pic.ctx,rec);
        p.playing=false;
        let screen=Rect::from_min_size(Pos2::ZERO,Vec2::new(1400.,910.));
        let moving=std::cell::Cell::new(0.);
        let mut draw=|p:&mut Player,events:Vec<Event>,name:&str| {
            let t=Instant::now();
            let output=outer.run(headless::frame_input(screen,start,events),|c|p.present(c,Some(&mut pic)));
            window.draw(&outer,output);
            let ms=t.elapsed().as_secs_f64()*1000.;
            if !name.is_empty() {
                let image=window.image();
                save(&out.join(format!("{prefix}-{name}.png")),&image);
                if prefix=="take" && name=="moving" { moving.set(sharpness(&image)); }
                if prefix=="take" && name=="pick" {
                    println!("Text edge energy moving {:.1} resting {:.1}",moving.get(),sharpness(&image));
                    assert!(moving.get() > 0.);
                    assert!((sharpness(&image) / moving.get() - 1.).abs() < 0.02);
                }
            }
            ms
        };
        let wait=Instant::now();
        while p.app.view().data.is_none() || p.strip.ids.len()<16 {
            assert!(wait.elapsed().as_secs()<25,"strip {}",p.strip.ids.len());
            draw(&mut p,vec![],"");
            pause(5);
        }
        let pick=p.studio.actions().iter().find(|a|a.target.is_some()).map_or(3532.,|a|a.start);
        if prefix=="take" {assert!(p.studio.actions().iter().any(|a|a.target.is_some()));}
        println!("captions {:?}",p.studio.actions().iter().map(|a|&a.caption).collect::<Vec<_>>());
        p.at=pick+135.;
        draw(&mut p,vec![],"moving");
        draw(&mut p,vec![],"pick");
        let button=|pos,pressed|Event::PointerButton{pos,button:PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
        if let Some(a)=p.studio.actions().iter().find(|a|a.keys=="Ctrl+Z") {
            p.at=a.start+210.;
            let tab=egui::pos2(1133.,157.);
            draw(&mut p,vec![button(tab,true)],"");
            draw(&mut p,vec![button(tab,false)],"");
            draw(&mut p,vec![],"keys");
        } else {assert_eq!(prefix,"old");}
        let head=egui::pos2(180.,702.);
        for mode in ["play","drag","zoom"] {
            let mut samples=vec![];
            p.at=0.;
            p.last=None;
            p.playing=mode=="play";
            if mode=="drag" {draw(&mut p,vec![button(head,true)],"");}
            if mode=="zoom" && p.studio.zooms().is_empty() {p.studio.add_zoom(pick);}
            for i in 0..180 {
                let mut events=vec![];
                if mode=="drag" {events.push(Event::PointerMoved(egui::pos2(180.+i as f32*6.,450.)));}
                if mode=="zoom" {p.at=pick-650.+i as f64*5.;}
                samples.push(draw(&mut p,events,""));
            }
            if mode=="drag" {
                assert!(p.at>p.studio.length()*0.7,"drag {}",p.at);
                draw(&mut p,vec![button(head,false)],"");
            }
            println!("{prefix} {mode}, 180 GL frames mean {:.3} worst {:.3} ms",samples.iter().sum::<f64>()/180.,samples.into_iter().fold(0.,f64::max));
        }
        p.playing=false;
        p.studio.cut(400.);
        p.studio.cut(800.);
        p.studio.remove_clip(1);
        p.studio.set_speed(1,2.);
        p.at=pick+135.;
        let zoom=egui::pos2(if prefix=="take" {495.} else {320.},824.);
        draw(&mut p,vec![button(zoom,true)],"");
        draw(&mut p,vec![button(zoom,false)],"");
        p.at=pick+135.;
        if let Some(a)=p.studio.actions().iter().find(|a|a.keys=="C") {
            p.at=a.start+170.;
            let centre=p.studio.zoom_at(p.at).centre;
            p.studio.aim(0,Some(centre));
        }
        draw(&mut p,vec![],"");
        draw(&mut p,vec![],"edited");
        let watch=egui::pos2(1350.,20.);
        draw(&mut p,vec![button(watch,true)],"");
        draw(&mut p,vec![button(watch,false)],"");
        draw(&mut p,vec![],"watch");
        pic.destroy();
    }
}
