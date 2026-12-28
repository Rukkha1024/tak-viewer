//! One outstanding idle request. A private viewer keeps seeks out of the live scene.
use super::*;
const COUNT: usize = replay::FILM;
#[derive(Default)]
pub(super) struct Strip {
    pub ids: Vec<egui::TextureId>,
    textures: Vec<egui::TextureHandle>,
    worker: Option<(std::sync::mpsc::Sender<usize>, Receiver<egui::ColorImage>)>,
    pending: bool,
}

impl Strip {
    pub fn idle(&mut self, ctx:&egui::Context, player:&Player) {
        if self.textures.len()==COUNT { self.worker=None; return; }
        if self.worker.is_none() {
            let path=player.path.clone();
            let choice=player.id.as_ref().map(|id|format!("id={id}"));
            let files=player.files.clone();
            let edits=player.edits.clone();
            let wake=ctx.clone();
            let (tx,rx)=channel();
            let (send,recv)=channel();
            self.worker=Some((tx,recv));
            std::thread::spawn(move || {
                let Ok(timeline)=crate::storage::recordings::input(&path,choice.as_deref()).and_then(Timeline::load) else {return};
                let inner=egui::Context::default();
                let size=player_size(&timeline);
                let mut p=Player::new(&inner,Recording {
                    path,files,edits,timeline,stamps:Default::default(),warning:String::new(),
                    studio:Studio::new(vec![],0.,size),storage:String::new(),revision:0,token:None,id:None,in_use:None,writable:false,
                });
                let mut textures=crate::soft_render::Textures::default();
                while let Ok(i)=rx.recv() {
                    p.at=(i as f64+0.5)*p.film.duration as f64/COUNT as f64;
                    let start=std::time::Instant::now();
                    loop {
                        let ready=p.app.views.iter().all(|v|!v.busy());
                        let screen=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(size[0] as f32,size[1] as f32));
                        let out=inner.run(egui::RawInput{screen_rect:Some(screen),..Default::default()},|c|p.scene(c,ready));
                        textures.set(&out.textures_delta);
                        if ready && p.app.views.iter().all(|v|!v.busy()) {
                            let prim=inner.tessellate(out.shapes,out.pixels_per_point);
                            let width=(36.*size[0]/size[1]).round().clamp(12.,256.) as usize;
                            let scale=(width*12) as f32/size[0] as f32;
                            let full=crate::soft_render::paint(&prim,&textures,[width*12,36*12],scale,egui::Color32::BLACK);
                            let image=average(&full,12);
                            textures.free(&out.textures_delta);
                            if send.send(image).is_err() { return; }
                            wake.request_repaint();
                            break;
                        }
                        textures.free(&out.textures_delta);
                        if start.elapsed()>Duration::from_secs(10) {return;}
                        std::thread::sleep(Duration::from_millis(8));
                    }
                }
            });
        }
        let (tx,rx)=self.worker.as_ref().unwrap();
        if let Ok(pic)=rx.try_recv() {
            let texture=ctx.load_texture("replay strip",pic,Default::default());
            self.ids.push(texture.id());
            self.textures.push(texture);
            self.pending=false;
            ctx.request_repaint();
            if self.textures.len()==COUNT { self.worker=None; return; }
        }
        if !self.pending && self.textures.len()<COUNT {
            self.pending=tx.send(self.textures.len()).is_ok();
        }
    }
}
fn player_size(film:&Timeline) -> [f64;2] {
    film.rows.iter().find_map(|(_,r)|{
        let d=&r["details"];
        let a=&d.get("state").unwrap_or(d)["inner"];
        Some([a[2].as_f64()?,a[3].as_f64()?])
    }).unwrap_or([1200.,760.])
}

fn average(src:&egui::ColorImage,n:usize) -> egui::ColorImage {
    let mut dst=egui::ColorImage::new([src.width()/n,src.height()/n],egui::Color32::BLACK);
    for y in 0..dst.height() {
        for x in 0..dst.width() {
            let mut sum=[0usize;3];
            for j in y*n..(y+1)*n {
                for i in x*n..(x+1)*n {
                    for (s,c) in sum.iter_mut().zip(src[(i,j)].to_array()) { *s+=c as usize; }
                }
            }
            let [r,g,b]=sum.map(|s|((s+n*n/2)/(n*n)) as u8);
            dst[(x,y)]=egui::Color32::from_rgb(r,g,b);
        }
    }
    dst
}

#[test]
fn strip_averages_subpixel_lines() {
    let mut src=egui::ColorImage::new([2,2],egui::Color32::BLACK);
    src[(1,0)]=egui::Color32::WHITE;
    assert_eq!(average(&src,2)[(0,0)].r(),64);
}
