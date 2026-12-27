//! Coverage and depth for independent horizontal strips. Sample zero is the
//! original center query. It never contributes weight to the color resolve.
use super::*;

const ROWS: usize = 8;
const EMPTY: u32 = u32::MAX;
const FOUR: [[f32; 2]; 5] = [
    [0.5, 0.5],
    [0.375, 0.125],
    [0.875, 0.375],
    [0.125, 0.625],
    [0.625, 0.875],
];
const EIGHT: [[f32; 2]; 9] = [
    [0.5, 0.5],
    [0.5625, 0.3125],
    [0.4375, 0.6875],
    [0.8125, 0.5625],
    [0.3125, 0.1875],
    [0.1875, 0.8125],
    [0.0625, 0.4375],
    [0.6875, 0.9375],
    [0.9375, 0.0625],
];

#[derive(Clone, Copy)]
struct Hit {
    depth: f32,
    tri: u32,
    b: f32,
    c: f32,
}

struct Triangle {
    vertices: [u32; 3],
    cell: u16,
}

fn screen(v: Clip, view: [f32; 2], origin: [f32; 2]) -> [f32; 4] {
    let w = v.p[3].recip();
    [
        (v.p[0] * w + 1.) * view[0] * 0.5 - origin[0],
        (1. - v.p[1] * w) * view[1] * 0.5 - origin[1],
        v.p[2] * w,
        w,
    ]
}

fn edge(a: [f32; 4], b: [f32; 4], x: f32, y: f32) -> f32 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}

fn bounds(q: [[f32; 4]; 3], axis: usize, limit: usize) -> std::ops::Range<usize> {
    let [a, b, c] = q.map(|v| v[axis]);
    a.min(b).min(c).floor() as usize..(a.max(b).max(c).ceil() as usize).min(limit)
}

pub(super) fn draw(
    raster: &mut Raster,
    workers: usize,
    vertices: &[Option<Clip>],
    indices: &[u32],
    model: &Model,
    surfaces: &[Option<Surface>],
    frame: &Frame,
    projection: Projection,
) {
    let offsets = if raster.samples == 4 {
        &FOUR[..]
    } else {
        &EIGHT[..]
    };
    let n = offsets.len();
    let [width, height] = raster.size;
    if width == 0 || height == 0 {
        return;
    }
    let passes: Vec<_> = passes(frame.mode).collect();
    let layers: Vec<_> = surfaces
        .iter()
        .map(|s| s.and_then(|s| passes.iter().position(|p| p.accepts(s))))
        .collect();
    let mut bands: Vec<[Vec<u32>; 4]> = vec![Default::default(); height.div_ceil(ROWS)];
    let mut points: Vec<_> = vertices
        .iter()
        .map(|v| v.map(|v| screen(v, raster.view, raster.origin)))
        .collect();
    let mut extra = Vec::new();
    let mut triangles = Vec::with_capacity(indices.len() / 3);
    for t in indices.chunks_exact(3) {
        let ids = [t[0], t[1], t[2]];
        let cell = model.vertices[t[0] as usize].structure;
        let Some(layer) = layers[cell as usize] else {
            continue;
        };
        let [Some(a), Some(b), Some(c)] = ids.map(|i| vertices[i as usize]) else {
            continue;
        };
        let mut insert = |ids: [u32; 3], points: &[Option<[f32; 4]>]| {
            let q = ids.map(|i| points[i as usize].unwrap());
            let ys = bounds(q, 1, height);
            if ys.is_empty() || bounds(q, 0, width).is_empty() {
                return;
            }
            for band in &mut bands[ys.start / ROWS..ys.end.div_ceil(ROWS)] {
                band[layer].push(triangles.len() as u32);
            }
            triangles.push(Triangle { vertices: ids, cell });
        };
        if (0..6).all(|p| [a, b, c].iter().all(|v| distance(v.p, p) >= 0.)) {
            insert(ids, &points);
        } else {
            clipped([a, b, c], |tri| {
                let ids = tri.map(|v| {
                    extra.push(v);
                    points.push(Some(screen(v, raster.view, raster.origin)));
                    (points.len() - 1) as u32
                });
                insert(ids, &points);
            });
        }
    }
    let vertex = |i: u32| {
        let i = i as usize;
        if i < vertices.len() {
            vertices[i].unwrap()
        } else {
            extra[i - vertices.len()]
        }
    };
    let blank = Hit {
        depth: f32::INFINITY,
        tri: EMPTY,
        b: 0.,
        c: 0.,
    };
    let lights: Vec<_> = surfaces
        .iter()
        .map(|s| s.map(|s| look::lighting(s, projection)))
        .collect();
    let view = raster.view;
    raster.slivers.resize_with(bands.len(), Vec::new);
    let rows = raster
        .hits
        .chunks_mut(width * ROWS)
        .zip(raster.depth.chunks_mut(width * ROWS))
        .zip(raster.color.chunks_mut(width * ROWS))
        .zip(&mut raster.slivers)
        .enumerate();
    tak_core::for_each_cpu(
        rows,
        workers,
        background_priority,
        |(row, (((cells, depths), output), slivers))| {
            let band = &bands[row];
            let first = row * ROWS;
            let len = (height - first).min(ROWS) * width;
            if band.iter().all(Vec::is_empty) {
                return;
            }
            let mut hits = vec![blank; len * n];
            let mut colors = vec![[0.; 4]; len * n];
            for (pass, list) in band.iter().enumerate().take(passes.len()) {
                if list.is_empty() {
                    continue;
                }
                for &id in list {
                    let q = triangles[id as usize]
                        .vertices
                        .map(|i| points[i as usize].unwrap());
                    let area = edge(q[0], q[1], q[2][0], q[2][1]);
                    if area.abs() < 1e-10 || !area.is_finite() {
                        continue;
                    }
                    let ys = bounds(q, 1, (first + ROWS).min(height));
                    let xs = bounds(q, 0, width);
                    for y in ys.start.max(first)..ys.end {
                        for x in xs.clone() {
                            let start = ((y - first) * width + x) * n;
                            for (h, &[dx, dy]) in hits[start..start + n].iter_mut().zip(offsets) {
                                let (sx, sy) = (x as f32 + dx, y as f32 + dy);
                                let b = edge(q[2], q[0], sx, sy) / area;
                                let c = edge(q[0], q[1], sx, sy) / area;
                                let a = 1. - b - c;
                                if a < -1e-6 || b < -1e-6 || c < -1e-6 {
                                    continue;
                                }
                                let z = a * q[0][2] + b * q[1][2] + c * q[2][2];
                                if z < h.depth {
                                    *h = Hit {
                                        depth: z,
                                        tri: id,
                                        b,
                                        c,
                                    };
                                }
                            }
                        }
                    }
                }
                for i in 0..len {
                    let group = &mut hits[i * n..(i + 1) * n];
                    if group[0].tri != EMPTY {
                        cells[i] = Some(triangles[group[0].tri as usize].cell);
                        depths[i] = group[0].depth;
                    }
                    // Shade each visible part once. Use its center if present,
                    // otherwise a covered sample, never an extrapolated normal.
                    for k in 0..n {
                        let h = group[k];
                        if h.tri == EMPTY {
                            continue;
                        }
                        let tri = &triangles[h.tri as usize];
                        let cell = tri.cell;
                        let mut mask = 0u16;
                        for (j, other) in group.iter_mut().enumerate().skip(k) {
                            if other.tri != EMPTY && triangles[other.tri as usize].cell == cell {
                                other.tri = EMPTY; // retain depth for the next veil
                                if j != 0 {
                                    mask |= 1 << j;
                                }
                            }
                        }
                        if mask == 0 {
                            continue;
                        }
                        let v = tri.vertices.map(vertex);
                        let s = v.map(|v| v.sample);
                        let weights = [1. - h.b - h.c, h.b, h.c];
                        let w = std::array::from_fn::<_, 3, _>(|j| weights[j] * v[j].p[3].recip());
                        let sum = w.iter().sum::<f32>();
                        let sample = Sample::mix(s, w.map(|w| w / sum));
                        let light = lights[cell as usize].as_ref().unwrap();
                        let rest = if light.surface.needs_rest() { rest_at(v, weights, view) } else { Rest::default() };
                        let src = look::shade_lit(
                            light,
                            sample,
                            look::slope(s),
                            rest,
                            projection,
                            view[1],
                            pass != 0,
                        );
                        while mask != 0 {
                            let dest = &mut colors[i * n + mask.trailing_zeros() as usize];
                            for channel in 0..4 {
                                dest[channel] = src[channel] + dest[channel] * (1. - src[3]);
                            }
                            mask &= mask - 1;
                        }
                    }
                }
            }
            for i in 0..len {
                if !depths[i].is_finite() {
                    if let Some(h) = hits[i*n+1..(i+1)*n].iter().find(|h| h.depth.is_finite()) {
                        slivers.push((first * width + i, h.depth));
                    }
                }
                // A balanced sum leaves identical interior values bit-exact.
                let samples = &colors[i * n + 1..(i + 1) * n];
                output[i] = std::array::from_fn(|k| {
                    let four = |j: usize| {
                        (samples[j][k] + samples[j + 1][k]) + (samples[j + 2][k] + samples[j + 3][k])
                    };
                    if n == 5 {
                        four(0) * 0.25
                    } else {
                        (four(0) + four(4)) * 0.125
                    }
                });
            }
        },
    );
}

#[test]
fn v1_thin_surface_without_any_center_hits_still_contributes() {
    use crate::model::camera::Camera;
    let (renderer, frame) = super::super::tests::crossing();
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1., 1.));
    let projection = Projection::new(&Camera::default().view(rect), rect);
    let vertices = [[-1., -1.], [-1., 1.], [-0.2, 1.]].map(|[x, y]| {
        Some(Clip {
            p: [x, y, 0., 1.],
            sample: Sample {
                position: v3(x, y, 0.),
                normal: v3(0., 0., 1.),
                open: 1.,
                seam: 1.,
                firm: 1.,
                near: 1.,
            },
            rest: [0.; 2],
        })
    });
    for count in [4, 8] {
        let mut raster = Raster::new([1.; 2], [0.; 2], [1; 2]);
        raster.samples = count;
        draw(
            &mut raster,
            4,
            &vertices,
            &[0, 1, 2],
            &renderer.model,
            &[frame.surface(&renderer.model, 0)],
            &frame,
            projection,
        );
        assert_eq!(raster.hits, [None]);
        assert_eq!(raster.depth, [f32::INFINITY]);
        assert!(raster.color[0][3] > 0. && raster.color[0][3] < 0.5);
        let request = Request {
            file: 1, revision: None, index: 0, activity: Default::default(), frame: frame.clone(), style: None,
            size: [1,1], view: Camera::default().view(rect), rect, projection,
            detail: Detail::Full, samples: count, sequence: 0,
        };
        let grid = Grid::new(&request, &raster);
        assert!(!grid.triangles.is_empty(), "visible sliver alpha={} has no reprojection triangles", raster.color[0][3]);
    }
}

#[test]
fn v1_xray_resolve() {
    use crate::model::camera::Camera;
    let (renderer, mut frame) = super::super::tests::crossing();
    frame.mode = Mode::Xray;
    Arc::make_mut(&mut frame.paint)[0].selected = true;
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(1., 1.));
    let projection = Projection::new(&Camera::default().view(rect), rect);
    // Move the diagonal off the center. Otherwise a standalone veil
    // shades at the center but the same veil behind a tie shades at a sample.
    let vertices = [[-1.,1.],[-0.98,-1.],[1.,1.],[1.,1.],[-0.98,-1.],[1.,-1.]].map(|[x,y]| {
        Some(Clip { p:[x,y,0.,1.], sample:Sample { position:v3(x,y,0.), normal:v3(0.,0.,1.),
            open:1., seam:0.03, firm:1., near:1. }, rest: [0.; 2] })
    });
    let render = |indices:&[u32]| {
        let mut r = Raster::new([1.;2],[0.;2],[1;2]);
        r.samples=4;
        draw(&mut r,1,&vertices,indices,&renderer.model,
            &[frame.surface(&renderer.model,0),frame.surface(&renderer.model,1)],&frame,projection);
        r.color[0]
    };
    let both=render(&[0,1,2,3,4,5]);
    let base=render(&[0,1,2]);
    let veil=render(&[3,4,5]);
    let layered=veil[3]+base[3]*(1.-veil[3]);
    assert!((both[3]-base[3]-veil[3]).abs()<0.001 && both[3] > layered, "per sample alpha {} vs resolved layers {} ({} and {})",both[3],layered,base[3],veil[3]);
}

#[test]
fn v1_capture_after_motion() {
    use crate::model::camera::Camera;
    let scene=SceneFrame::sample(1,0);
    let mut front=Front::new(scene.renderer.model.clone());
    let rect=Rect::from_min_size(Pos2::ZERO,egui::vec2(64.,64.));
    let view=Camera::default().view(rect);
    let ctx=egui::Context::default();
    let _=ctx.run(Default::default(), |ctx| {
        let painter=ctx.layer_painter(egui::LayerId::background());
        front.draw(&scene,&painter,&view,rect,0,100.,None,true,false);
        let now=Instant::now();
        while !front.status.shown && now.elapsed()<Duration::from_secs(2) {
            front.draw(&scene,&painter,&view,rect,0,100.,None,true,false);
            std::thread::yield_now();
        }
        assert!(front.status.shown && !front.status.exact);
        front.draw(&scene,&painter,&view,rect,0,100.,None,false,true);
        assert!(!front.status.exact || front.ready.as_ref().unwrap().request.samples==8,
            "export accepted {} as exact",front.ready.as_ref().unwrap().request.samples);
        while !front.status.exact && now.elapsed()<Duration::from_secs(2) {
            front.draw(&scene,&painter,&view,rect,0,100.,None,false,true);
            std::thread::yield_now();
        }
        assert!(front.status.exact);
        assert_eq!(front.ready.as_ref().unwrap().request.samples,8);
    });
}

#[test]
fn v1_xray_pick_tie() {
    let (source, mut frame) = super::super::tests::crossing();
    let mut model=(*source.model).clone();
    for v in &mut model.vertices {v.position[2]=0.;}
    let renderer=Renderer::new(Arc::new(model));
    frame.mode=Mode::Xray;
    Arc::make_mut(&mut frame.paint)[1].selected=true;
    let rect=Rect::from_min_size(Pos2::ZERO,egui::vec2(65.,65.));
    let view=v1_view(rect);
    let (_,hits)=diagnostic(&renderer.model,&frame,Projection::new(&view,rect),[65,65],8);
    assert_eq!(hits[32*65+32],Some(1));
    assert_eq!(renderer.pick(&frame,&view,rect,rect.center()),Some("blue"));
}

#[cfg(test)]
fn v1_view(rect:Rect) -> View {
    View {eye:v3(0.,0.,0.),forward:v3(0.,0.,-1.),right:v3(1.,0.,0.),up:v3(0.,1.,0.),
        focal_px:1.,center:rect.center(),ortho_distance:Some(1.)}
}

#[test]
fn v1_native() {
    use eframe::glow::{self,HasContext};
    let mut gl=offscreen::Context::new([64,64]).unwrap();
    let ctx=egui::Context::default();
    let rect=Rect::from_min_size(Pos2::ZERO,egui::vec2(64.,64.));
    let view=v1_view(rect);
    let (source,mut frame)=super::super::tests::crossing();
    let mut model=(*source.model).clone();
    model.joints.push(model.joints[0].clone());
    model.vertices[2].joints[0]=1;
    let build=|x:f32| {
        let mut m=model.clone();
        for (v,[a,b]) in m.vertices.iter_mut().zip([[x,-28.],[x,28.],[-28.,0.],
                                                      [x,-28.],[x,28.],[28.,0.]]) {
            v.position=[a,b,0.];
            v.normal=[1.,0.,0.];
        }
        Renderer::new(Arc::new(m))
    };
    let mut render=|renderer:&Arc<Renderer>,frame:&Frame,ms:bool| {
        let out=ctx.run(egui::RawInput{screen_rect:Some(rect),..Default::default()},|ctx|{
            renderer.paint_layer(&ctx.layer_painter(egui::LayerId::background()),frame,&view,rect,ms);
        });
        gl.draw(&ctx,out);
        let img=gl.image();
        assert_eq!(unsafe {gl.gl.get_error()},glow::NO_ERROR);
        img
    };
    frame.pose=Arc::new(Pose::rest(&model));
    frame.mode=Mode::Xray;
    Arc::make_mut(&mut frame.paint)[0].selected=true;
    let r=build(0.5);
    let both=render(&r,&frame,true);
    Arc::make_mut(&mut frame.paint)[1].visible=false;
    let red=render(&r,&frame,true);
    Arc::make_mut(&mut frame.paint)[0].visible=false;
    Arc::make_mut(&mut frame.paint)[1].visible=true;
    let veil=render(&r,&frame,true);
    let i=32*64+32;
    let expected=red.pixels[i].r() as i32+veil.pixels[i].r() as i32;
    let actual=both.pixels[i].r() as i32;
    println!("disjoint red contributions {:?} {:?}, together {:?}, expected red {}",red.pixels[i],veil.pixels[i],both.pixels[i],expected);
    let gap=build(0.25);
    frame.mode=Mode::Solid;
    Arc::make_mut(&mut frame.paint)[0].visible=true;
    Arc::make_mut(&mut frame.paint)[1].visible=false;
    Arc::make_mut(&mut frame.pose).visible[1]=false;
    let count=|image:ColorImage|image.pixels.iter().filter(|p|p.r()>0).count();
    let a=count(render(&gap,&frame,true));
    let b=count(render(&gap,&frame,false));
    let c=count(gap.image(&frame,&view,rect,[64,64]));
    println!("missing joint: GL4 {a}, filter {b}, CPU8 {c}");
    for renderer in [r,gap] {
        if let Some(gpu)=renderer.gpu.lock().unwrap().take(){unsafe{gpu.destroy(&gl.gl)}};
    }
    assert!(a==0 && b==0 && c==0 && (expected-actual).abs()<=2);
}
