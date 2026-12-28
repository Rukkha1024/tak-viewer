//! Per-structure paint after visibility, before red selection and joint focus.
use super::{look, Frame, Layer, Mode, Paint, Renderer, Surface};
use crate::model::activity::{Activity, Strength};
use tak_core::anatomy::back;

/// What EMG Colors shows on a structure.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Signal {
    /// EMG Colors is off, or a bone or the head.
    #[default]
    Off,
    NoElectrode,
    /// An electrode without a value on this frame. Never shown as zero.
    Gap,
    /// 0 to 1.
    Value(f32),
    /// The long back muscle: lumbar, thoracic and cervical electrode.
    Places([Strength; 3]),
}

/// Grey of soft parts without an electrode.
pub(crate) const UNMEASURED: [f32; 3] = [109. / 255., 114. / 255., 124. / 255.];
/// Lighter than the muscles around it, with the same lines, so a gap is neither zero nor "no electrode".
pub(crate) const GAP: [f32; 3] = [164. / 255., 169. / 255., 178. / 255.];
/// The same own light on every measured muscle. Shadows weaken and hide less of the scale.
const OWN_LIGHT: f32 = 0.5;
const STOPS: [(f32, [u8; 3]); 3] = [(0., [0xe6, 0xc1, 0xb8]), (0.35, [0xd9, 0x77, 0x66]), (1., [0x77, 0x13, 0x0d])];

fn oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_046_8 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

fn linear([l, a, b]: [f32; 3]) -> [f32; 3] {
    let p = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let q = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * p - 3.307_711_6 * q + 0.230_969_94 * s,
        -1.268_438 * p + 2.609_757_4 * q - 0.341_319_4 * s,
        -0.004_196_086_3 * p - 0.703_418_6 * q + 1.707_614_7 * s,
    ]
}

/// The scale in OKLab, then `UNMEASURED` and `GAP` in linear light. Worked out once: the back muscle asks per pixel.
fn inks() -> &'static ([[f32; 3]; 3], [[f32; 3]; 2]) {
    static INKS: std::sync::OnceLock<([[f32; 3]; 3], [[f32; 3]; 2])> = std::sync::OnceLock::new();
    INKS.get_or_init(|| (STOPS.map(|(_, c)| oklab(c.map(|c| look::linear(c as f32 / 255.)))),
        [UNMEASURED, GAP].map(|c| c.map(look::linear))))
}

/// Linear light of a strength: pale at 0, deep red at 1, straight lines in OKLab between the stops.
/// Brightness falls evenly and most of the colorfulness comes in the first third, where most of the signal lies.
fn ink(strength: f32) -> [f32; 3] {
    let t = strength.clamp(0., 1.);
    let k = usize::from(t >= STOPS[1].0);
    let ([a, b], [from, to]) = ([inks().0[k], inks().0[k + 1]], [STOPS[k].0, STOPS[k + 1].0]);
    linear(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * (t - from) / (to - from))).map(|c| c.max(0.))
}

/// sRGB of a strength, for the body and the legend.
pub(crate) fn color(strength: f32) -> [f32; 3] {
    ink(strength).map(look::srgb)
}

/// Linear light and finish of the long back muscle at one height. Strengths are mixed, never colors.
pub(super) fn along(places: [Strength; 3], level: f32) -> ([f32; 3], f32) {
    let [none, gap] = inks().1;
    match back::strength_at(level, places) {
        Strength::Value(v) => (ink(v), OWN_LIGHT),
        Strength::Missing => (gap, -1.),
        Strength::NoElectrode => (none, -1.),
    }
}

/// Color and finish as skin.frag reads them. The long back muscle sends its three strengths in place of a color.
pub(super) fn texel(surface: &Surface) -> ([f32; 4], f32) {
    let Some(places) = surface.places else { return (surface.color, surface.finish) };
    let [a, b, c] = places.map(|p| match p {
        Strength::Value(v) if v.is_finite() => v.clamp(0., 1.),
        Strength::NoElectrode => -1.,
        Strength::Missing | Strength::Value(_) => -2.,
    });
    ([a, b, c, surface.color[3]], 2.)
}

/// What skin.frag needs to paint as this file does.
pub(super) fn shader_constants() -> String {
    let vec = |v: &[f32]| format!("vec{}({})", v.len(), v.iter().map(|x| format!("{x:?}")).collect::<Vec<_>>().join(", "));
    let ([a, b, c], [none, gap]) = inks();
    let mut text = String::from("#define SIGNAL\n");
    for (name, value) in [("LAB_0", vec(a)), ("LAB_1", vec(b)), ("LAB_2", vec(c)), ("NO_ELECTRODE", vec(none)), ("NO_VALUE", vec(gap)),
        ("MIDDLE", format!("{:?}", STOPS[1].0)), ("OWN_LIGHT", format!("{OWN_LIGHT:?}")),
        ("ELECTRODES", vec(&back::ELECTRODES)), ("BORDERS", vec(&back::BORDERS))] {
        text += &format!("#define {name} {value}\n");
    }
    text
}

/// Colors every soft structure from this frame's strengths. A cover never takes the color of a muscle below it.
/// The eye button takes covers away.
///
/// The body stays as it is without any electrode, and until the first values arrive after opening a file.
pub(super) fn apply(renderer: &Renderer, frame: &mut Frame, activity: &Activity) {
    let mut all = activity.strengths.iter().chain(activity.places.iter().flatten());
    let value = |s: &Strength| matches!(s, Strength::Value(_));
    if all.clone().all(|s| *s == Strength::NoElectrode) || activity.pending && !all.any(value) {
        return;
    }
    // In X-ray a muscle with an electrode stands alone as a solid one. The others stay veils.
    let alone = if frame.mode == Mode::Xray { renderer.model.shown_alone } else { 1. };
    let paints = std::sync::Arc::make_mut(&mut frame.paint).iter_mut();
    for (i, (paint, s)) in paints.zip(&renderer.model.structures).enumerate() {
        if !matches!(s.layer, Layer::Muscles | Layer::Connective) {
            continue;
        }
        let places = match &*s.id {
            "erector_spinae_l" => activity.back(0),
            "erector_spinae_r" => activity.back(1),
            _ => Default::default(),
        };
        let ([r, g, b], a, signal) = match activity.strength(i) {
            _ if places != [Strength::NoElectrode; 3] => (UNMEASURED, alone, Signal::Places(places)),
            Strength::NoElectrode => (UNMEASURED, 1., Signal::NoElectrode),
            Strength::Value(v) if v.is_finite() => (color(v), alone, Signal::Value(v.clamp(0., 1.))),
            Strength::Missing | Strength::Value(_) => (GAP, alone, Signal::Gap),
        };
        paint.rgba = [r, g, b, a];
        paint.signal = signal;
    }
}

/// Own light above 0, slanted lines below. `muscle` tells a real muscle from a tendon, a sheet or a filler.
pub(super) fn finish(paint: &Paint, muscle: bool) -> f32 {
    match paint.signal {
        _ if paint.selected => 0.,
        Signal::Value(_) => OWN_LIGHT,
        Signal::Gap => -1.,
        Signal::NoElectrode if muscle => -1.,
        // Decided per pixel by `along`.
        Signal::NoElectrode | Signal::Off | Signal::Places(_) => 0.,
    }
}

pub(super) fn places(paint: &Paint) -> Option<[Strength; 3]> {
    match paint.signal {
        Signal::Places(places) if !paint.selected => Some(places),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anatomy::{gpu::{Gpu, Stage}, offscreen, panel, Model, Pose, Projection, Surface};
    use crate::model::camera::{Camera, Preset};
    use eframe::egui::{self, Pos2, Rect};
    use std::sync::Arc;

    fn activity(renderer: &Renderer, values: &[(&str, Strength)]) -> Activity {
        let mut strengths = vec![Strength::NoElectrode; renderer.model.structures.len()];
        for &(id, value) in values {
            strengths[renderer.catalog.index(id).unwrap()] = value;
        }
        Activity { strengths: strengths.into(), ..Default::default() }
    }

    fn body() -> (Arc<Renderer>, Frame) {
        let model = Arc::new(Model::bundled().unwrap());
        let frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
        (Renderer::new(model), frame)
    }

    fn on() -> panel::Display {
        panel::Display { emg_colors: true, ..Default::default() }
    }

    fn surfaces(renderer: &Renderer, frame: &Frame, id: &str) -> Vec<Surface> {
        let (model, index) = (&renderer.model, renderer.catalog.index(id));
        (0..model.cells.len()).filter(|&c| model.cells[c] == index)
            .filter_map(|c| frame.surface(model, c as u16)).collect()
    }

    /// Reference colors in linear light at 256 strength steps.
    #[test]
    fn the_scale_matches_reference_colors() {
        for (strength, expected) in [
            (0., [0.79130, 0.53328, 0.47932]),
            (26. / 255., [0.77213, 0.41181, 0.35119]),
            (51. / 255., [0.74610, 0.31094, 0.25012]),
            (89. / 255., [0.69426, 0.18520, 0.13350]),
            (128. / 255., [0.53768, 0.11805, 0.08233]),
            (191. / 255., [0.33414, 0.04514, 0.02940]),
            (1., [0.18447, 0.00651, 0.00402]),
        ] {
            for (a, b) in color(strength).map(look::linear).into_iter().zip(expected) {
                assert!((a - b).abs() < 2e-5, "{strength}: {a} instead of {b}");
            }
        }
        assert_eq!([color(-1.), color(7.)], [color(0.), color(1.)]);
        let bytes = |c: [f32; 3]| c.map(|x| (x * 255.).round() as u8);
        assert_eq!([0., 0.35, 1.].map(|s| bytes(color(s))), STOPS.map(|s| s.1));
    }

    #[test]
    fn without_an_electrode_or_before_the_first_values_nothing_is_painted() {
        let (renderer, frame) = body();
        let plain = panel::decorate(&renderer, &frame, &Default::default(), &Default::default(), None);
        // While the signal is being read, connected muscles have no value yet. That is not a gap.
        let mut reading = activity(&renderer, &[("soleus_r", Strength::Missing)]);
        reading.pending = true;
        for activity in [Activity::default(), activity(&renderer, &[]), reading] {
            let shown = panel::decorate_activity(&renderer, &frame, &on(), &Default::default(), None, &activity);
            assert!(Arc::ptr_eq(&plain.paint, &shown.paint));
        }
    }

    #[test]
    fn value_gap_and_no_electrode_differ_and_the_last_switch_wins() {
        let (renderer, mut frame) = body();
        // Colors a Stretch frame leaves behind.
        for paint in Arc::make_mut(&mut frame.paint) { paint.rgba[2] = 1.; }
        let index = |id: &str| renderer.catalog.index(id).unwrap();
        let activity = activity(&renderer, &[("soleus_r", Strength::Value(0.)), ("tibialis_anterior_r", Strength::Missing),
            ("vastus_lateralis_r", Strength::Value(3.)), ("rectus_femoris_r", Strength::Value(f32::NAN))]);
        for xray in [false, true] {
            let display = panel::Display { stretch: true, xray, ..on() };
            let shown = panel::decorate_activity(&renderer, &frame, &display, &Default::default(), None, &activity);
            let look = |id: &str| { let p = shown.paint[index(id)]; ([p.rgba[0], p.rgba[1], p.rgba[2]], p.rgba[3], p.signal) };
            let alone = if xray { renderer.model.shown_alone } else { 1. };
            assert_eq!(look("soleus_r"), (color(0.), alone, Signal::Value(0.)));
            assert_eq!(look("vastus_lateralis_r"), (color(1.), alone, Signal::Value(1.)));
            assert_eq!(look("tibialis_anterior_r"), (GAP, alone, Signal::Gap));
            assert_eq!(look("rectus_femoris_r"), (GAP, alone, Signal::Gap));
            for id in ["soleus_l", "calcaneal_tendon_r"] {
                assert_eq!(look(id), (UNMEASURED, 1., Signal::NoElectrode));
            }
            assert_eq!(shown.paint[index("sacrum")].signal, Signal::Off);
            let finish = |id| surfaces(&renderer, &shown, id).iter().map(|s| (s.finish, s.solid)).collect::<Vec<_>>();
            assert_eq!(finish("soleus_r"), [(OWN_LIGHT, xray)]);
            assert_eq!(finish("tibialis_anterior_r"), [(-1., xray)]);
            assert_eq!(finish("soleus_l"), [(-1., false)]);
            assert_eq!(finish("calcaneal_tendon_r"), [(0., false)]);
        }
    }

    #[test]
    fn a_cover_never_takes_a_signal_from_below_and_a_chosen_muscle_is_blue() {
        let (renderer, frame) = body();
        let index = |id: &str| renderer.catalog.index(id).unwrap();
        let model = &renderer.model;
        let deep: Vec<_> = model.patch_deep.iter().flatten().map(|&i| (&*model.structures[i].id, Strength::Value(1.))).collect();
        let activity = activity(&renderer, &deep);
        let show = |display: &panel::Display, ids: &str| panel::decorate_activity(&renderer, &frame, display,
            &if ids.is_empty() { Default::default() } else { renderer.catalog.choice(ids) }, None, &activity);
        let same = |s: &Surface, rgb: [f32; 3], finish| s.color[..3] == rgb && s.finish == finish;
        let shown = show(&on(), "");
        for (id, finish) in [("trapezius_lower_r", -1.), ("latissimus_dorsi_r", -1.), ("vastus_lateralis_r", -1.),
            ("thoracolumbar_fascia_r", 0.), ("external_oblique_aponeurosis_r", 0.)] {
            assert!(surfaces(&renderer, &shown, id).iter().all(|s| same(s, UNMEASURED, finish)), "{id}");
        }
        let blue = panel::BLUE;
        for xray in [false, true] {
            let picked = show(&panel::Display { xray, ..on() }, "internal_oblique_r");
            assert!(surfaces(&renderer, &picked, "internal_oblique_r").iter().all(|s| same(s, blue, 0.)));
            // The pick still shows through its cover, as without EMG Colors.
            let cover = surfaces(&renderer, &picked, "external_oblique_aponeurosis_r");
            assert_eq!(cover.iter().any(|s| same(s, blue, 0.)), !xray);
        }
    }

    /// Muscles deep in the body carry a dark baked shadow. With the covers hidden it must not make a weak
    /// signal look strong: the eye button lifts it, and the color keeps the light of a bare surface.
    #[test]
    fn hiding_the_covers_shows_the_true_color_below() {
        let (renderer, frame) = body();
        let model = &renderer.model;
        let size = [700, 1000];
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(700., 1000.));
        let spine = model.structures.iter().map(|s| &*s.id).filter(|id| id.starts_with("erector_spinae") && id.ends_with("_r"));
        let cases = [("vastus_intermedius_r", "rectus_femoris,vastus_lateralis", 0.4), ("soleus_r", "gastrocnemius_medial,gastrocnemius_lateral", 3.1)];
        for (id, hide, yaw) in cases.into_iter().chain(spine.map(|id| (id, BACK, 3.1))) {
            let index = renderer.catalog.index(id).unwrap();
            let activity = activity(&renderer, &[(id, Strength::Value(0.35))]);
            let mut display = on();
            display.hide_ids(&renderer.catalog, hide);
            let shown = panel::decorate_activity(&renderer, &frame, &display, &Default::default(), None, &activity);
            let camera = Camera { pivot: crate::anatomy::v3(0., 1., 0.), distance: 2.4, yaw, preset: Preset::Perspective, ..Camera::default() };
            let projection = Projection::new(&camera.view(rect), rect);
            let light = |shade: f32| {
                let mut f = shown.clone();
                Arc::make_mut(&mut f.paint)[index].rgba[3] = shade;
                let (image, hits) = super::super::cpu::diagnostic(model, &f, projection, size, 8);
                let red: Vec<f32> = (0..hits.len()).filter(|&i| hits[i] == Some(model.structures[index].cell))
                    .map(|i| look::linear(image.pixels[i].r() as f32 / 255.)).collect();
                (red.len(), red.iter().sum::<f32>() / red.len() as f32)
            };
            let ((count, bare), (_, now), (_, full)) = (light(0.), light(shown.paint[index].rgba[3]), light(1.));
            println!("{id} uncovered: {count} points, light kept {:.3}, with the full baked shadow {:.3}", now / bare, full / bare);
            assert!(count > 100 && now / bare > 0.85, "{id}: {count} points, {}", now / bare);
        }
    }

    /// Paints one view with the graphics card and with the processor. Prints and checks the difference inside
    /// each surface that `kind` names.
    fn compare(renderer: &Arc<Renderer>, shown: &Frame, camera: Camera, title: &str, kind: impl Fn(&Surface) -> Option<&'static str>) {
        compare_on(renderer, shown, camera, title, false, kind);
    }

    /// `fails`: the device could not build the program for EMG Colors.
    fn compare_on(renderer: &Arc<Renderer>, shown: &Frame, camera: Camera, title: &str, fails: bool,
        kind: impl Fn(&Surface) -> Option<&'static str>) {
        let size = [480, 640];
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(480., 640.));
        let view = camera.view(rect);
        let mut gl = offscreen::Context::new(size).unwrap();
        if fails { *renderer.gpu.lock().unwrap() = Some(failed(&gl, renderer)); }
        let ctx = egui::Context::default();
        let input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        let out = ctx.run(input, |ctx| {
            renderer.paint(&ctx.layer_painter(egui::LayerId::background()), shown, &view, rect);
        });
        gl.draw(&ctx, out);
        let device = gl.image();
        // SAFETY: the context of `gl` is current and made these objects.
        if let Some(gpu) = renderer.gpu.lock().unwrap().take() { unsafe { gpu.destroy(&gl.gl) } }
        let (processor, hits) = super::super::cpu::diagnostic(&renderer.model, shown, Projection::new(&view, rect), size, 8);
        let kinds: Vec<_> = (0..renderer.model.cells.len())
            .map(|c| shown.surface(&renderer.model, c as u16).as_ref().and_then(&kind)).collect();
        for name in kinds.iter().flatten().collect::<std::collections::BTreeSet<_>>() {
            let (mut count, mut far, mut sum) = (0, 0, 0u32);
            for i in 481..480 * 639 - 1 {
                let same = |j: usize| hits[j].is_some_and(|c| kinds[c as usize] == Some(*name)) && hits[j] == hits[i];
                if ![i, i - 1, i + 1, i - 480, i + 480].into_iter().all(same) { continue; }
                let delta = processor.pixels[i].to_array().into_iter().zip(device.pixels[i].to_array())
                    .take(3).map(|(a, b)| a.abs_diff(b)).max().unwrap();
                count += 1;
                sum += delta as u32;
                far += u32::from(delta > 12);
            }
            if count == 0 { continue; }
            let (mean, far) = (sum as f64 / count as f64, 100. * far as f64 / count as f64);
            println!("painters {title}, {name}: {count} points, mean {mean:.3}/255, over 12: {far:.2} %");
            assert!(count > 100 && mean < 2. && far < 3., "{title}, {name}: mean {mean}, over 12 {far} %");
        }
    }

    #[test]
    fn processor_and_device_agree_on_signals() {
        let (renderer, frame) = body();
        let activity = activity(&renderer, &[("rectus_femoris_r", Strength::Value(0.)), ("vastus_lateralis_r", Strength::Value(0.35)),
            ("tibialis_anterior_r", Strength::Value(1.)), ("rectus_abdominis_r", Strength::Missing)]);
        for (distance, missing) in [(2.6, false), (1.1, false), (1.1, true)] {
            let camera = Camera { pivot: crate::anatomy::v3(0., 0.8, 0.), distance, yaw: 0.4, preset: Preset::Perspective, ..Camera::default() };
            for xray in [false, true] {
                let mut shown = panel::decorate_activity(&renderer, &frame, &panel::Display { xray, ..on() }, &Default::default(), None, &activity);
                if missing {
                    let j = renderer.model.joints.iter().position(|j| j.name == "shin_l").unwrap();
                    Arc::make_mut(&mut shown.pose).visible[j] = false;
                }
                // Leave out veils: edges of the layers behind them differ between four and eight samples anyway.
                compare(&renderer, &shown, camera, &format!("{distance} m, xray {xray}, missing joint {missing}"),
                    |s| (!xray || s.solid).then_some(if s.finish > 0. { "signal" } else if s.finish < 0. { "lines" } else if xray { return None } else { "plain" }));
            }
        }
    }

    fn failed(gl: &offscreen::Context, renderer: &Renderer) -> Gpu {
        // SAFETY: the context of `gl` was just made and is current.
        let mut gpu = unsafe { Gpu::new(&gl.gl, &renderer.model, Stage::Complete) }.unwrap();
        gpu.fail_signals();
        gpu
    }

    /// Without its program the device would take the three strengths of the back for red, green and blue.
    #[test]
    fn a_device_without_the_signal_program_never_shows_a_wrong_color() {
        let (renderer, frame) = body();
        let mut display = on();
        display.hide_ids(&renderer.catalog, BACK);
        let places = [Strength::Value(0.1), Strength::Value(1.), Strength::Value(0.1)];
        let activity = Activity { places: [places; 2], ..Default::default() };
        let shown = panel::decorate_activity(&renderer, &frame, &display, &Default::default(), None, &activity);
        let plain = panel::decorate(&renderer, &frame, &Default::default(), &Default::default(), None);
        assert!(shown.signals() && !plain.signals());
        let camera = Camera { pivot: crate::anatomy::v3(0., 1.2, 0.), distance: 0.9, yaw: 3.1, preset: Preset::Perspective, ..Camera::default() };
        let back = |s: &Surface| s.places.is_some().then_some("back");
        compare_on(&renderer, &shown, camera, "back, working device", false, back);
        compare_on(&renderer, &shown, camera, "back, device without the program", true, back);

        // The moment it fails: no body in that picture. With EMG Colors off the same device draws again.
        let size = [480, 640];
        let gl = offscreen::Context::new(size).unwrap();
        let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(480., 640.));
        let mut gpu = failed(&gl, &renderer);
        for (body, drawn) in [(&shown, false), (&plain, true), (&shown, false)] {
            let info = egui::PaintCallbackInfo { viewport: rect, clip_rect: rect, pixels_per_point: 1., screen_size_px: [480, 640] };
            // SAFETY: the context of `gl` is current and made this device.
            unsafe { gpu.paint(&gl.gl, &renderer.model, body, Projection::new(&camera.view(rect), rect), info, true, None) };
            assert_eq!((gpu.presented.is_some(), gpu.can_draw(body)), (drawn, drawn));
        }
        // SAFETY: as above.
        unsafe { gpu.destroy(&gl.gl) };
    }

    const BACK: &str = "trapezius_lower,trapezius_middle,trapezius_upper,latissimus_dorsi,thoracolumbar_fascia";

    /// The long back muscle changes along its height, pixel by pixel, with the same bends in both painters.
    #[test]
    fn processor_and_device_agree_along_the_back() {
        use Strength::{Missing, NoElectrode, Value};
        let (renderer, frame) = body();
        let mut display = on();
        display.hide_ids(&renderer.catalog, BACK);
        let back = |s: &Surface| s.places.is_some().then_some("back");
        for (title, places) in [("three places", [Value(1.), Value(0.), Value(0.6)]), ("no thoracic", [Value(0.9), NoElectrode, Value(0.2)]),
            ("cervical gap", [Value(0.1), Value(0.8), Missing]), ("one place", [NoElectrode, NoElectrode, Value(0.5)])] {
            let activity = Activity { places: [places; 2], ..Default::default() };
            for (distance, xray) in [(2.4, false), (0.9, false), (0.9, true)] {
                let shown = panel::decorate_activity(&renderer, &frame, &panel::Display { xray, ..display.clone() }, &Default::default(), None, &activity);
                assert_eq!(surfaces(&renderer, &shown, "erector_spinae_r").len(), 1);
                let camera = Camera { pivot: crate::anatomy::v3(0., 1.2, 0.), distance, yaw: 3.1, preset: Preset::Perspective, ..Camera::default() };
                compare(&renderer, &shown, camera, &format!("back, {title}, {distance} m, xray {xray}"), back);
            }
        }
        // Without any place it is a muscle without an electrode. A pick covers all of it.
        let lone = Activity { strengths: activity(&renderer, &[("soleus_r", Value(0.5))]).strengths, ..Default::default() };
        let shown = panel::decorate_activity(&renderer, &frame, &display, &Default::default(), None, &lone);
        assert!(surfaces(&renderer, &shown, "erector_spinae_l").iter().all(|s| s.places.is_none() && s.finish == -1. && s.color[..3] == UNMEASURED));
        let pick = renderer.catalog.choice("erector_spinae_l");
        let activity = Activity { places: [[Value(1.); 3]; 2], ..Default::default() };
        let shown = panel::decorate_activity(&renderer, &frame, &display, &pick, None, &activity);
        assert!(surfaces(&renderer, &shown, "erector_spinae_l").iter().all(|s| s.places.is_none() && s.finish == 0. && s.color[..3] == panel::BLUE));
    }

    #[test]
    fn along_the_back_strengths_are_mixed_before_the_color() {
        use Strength::{Missing, NoElectrode, Value};
        let [low, mid, high] = back::ELECTRODES;
        let places = [Value(1.), Value(0.), Value(0.5)];
        for (level, strength) in [(low - 3., 1.), (low, 1.), ((low + mid) / 2., 0.5), (mid, 0.), ((mid + high) / 2., 0.25), (high, 0.5), (high + 9., 0.5)] {
            let (rgb, finish) = along(places, level);
            assert_eq!(finish, OWN_LIGHT);
            for (a, b) in rgb.into_iter().zip(ink(strength)) { assert!((a - b).abs() < 1e-5, "{level}"); }
        }
        let none = [UNMEASURED, GAP].map(|c| (c.map(look::linear), -1.));
        assert_eq!(along([NoElectrode, Value(0.3), Missing], 0.), none[0]);
        assert_eq!(along([NoElectrode, Value(0.3), Missing], 20.), none[1]);
        assert_eq!(along([NoElectrode, Value(0.3), Missing], 6.), (ink(0.3), OWN_LIGHT));
    }
}
