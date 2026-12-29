use super::*;
use std::sync::Arc;
use tak_core::anatomy::Pose;

#[test]
fn eyes_cover_pairs_middle_groups_and_regions() {
    let model = Model::bundled().unwrap();
    let c = Catalog::new(&model);
    let mut d = Display::default();
    let mut panel = Panel::default();
    let leaf = c.leaf(c.index("external_oblique_l").unwrap()).unwrap();
    let group = c.parent(leaf).unwrap();
    let region = c.parent(group).unwrap();
    d.hide_ids(&c, "external_oblique_l");
    assert_eq!(d.eye(&c.rows[leaf]), Eye::Mixed);
    d.toggle_eye(&c.rows[leaf]);
    assert!(d.hidden.is_empty());
    d.toggle_eye(&c.rows[leaf]);
    panel.refresh_eyes(&c, &d);
    assert_eq!(panel.hidden_count, 1);
    assert_eq!(panel.eyes[leaf], Eye::Hidden);
    assert_eq!(panel.eyes[group], Eye::Mixed);
    assert_eq!(panel.eyes[region], Eye::Mixed);
    d.toggle_eye(&c.rows[group]);
    assert!(d.hidden.is_empty());
    d.toggle_eye(&c.rows[group]);
    assert_eq!(d.eye(&c.rows[group]), Eye::Hidden);
    d.toggle_eye(&c.rows[region]);
    assert!(d.hidden.is_empty());
    d.toggle_eye(&c.rows[region]);
    assert_eq!(d.eye(&c.rows[region]), Eye::Hidden);
    let mid = c.rows.iter().find(|r| r.children.is_empty() && !r.sides[2].is_empty()).unwrap();
    d.show_all();
    d.toggle_eye(mid);
    assert_eq!(d.eye(mid), Eye::Hidden);
    d.show_all();
    panel.refresh_eyes(&c, &d);
    assert_eq!(panel.hidden_count, 0);
    d.hide_ids(&c, "external_oblique,erector_spinae_l");
    assert_eq!(d.hidden.len(), 3);
    panel.refresh_eyes(&c, &d);
    assert_eq!(panel.hidden_count, 2);
}

#[test]
fn anatomy_catalog_regions_and_core_search() {
    let model = Model::bundled().unwrap();
    let catalog = Catalog::new(&model);
    let mut groups = HashMap::new();
    for (index, s) in model.structures.iter().enumerate() {
        if model.filler_cells[s.cell as usize] { continue; }
        let group = catalog.parent(catalog.leaf(index).unwrap()).unwrap();
        let region = catalog.parent(group).unwrap();
        assert!(catalog.rows[region].children.contains(&group));
        groups.insert((s.layer as u8, s.group.as_str()), catalog.rows[region].name.as_str());
    }
    let mut expected = HashMap::new();
    for (layer, region, ids) in [
        (Layer::Muscles, "Core", "abs obliques deep_core lower_back"),
        (Layer::Muscles, "Lower body", "adductors calves deep_calf foot_muscles glutes hamstrings hip_abductors hip_flexors hip_rotators peroneals quads shins"),
        (Layer::Muscles, "Upper body", "biceps chest forearm_extensors forearm_flexors hand_muscles intercostals lats neck rotator_cuff serratus shoulders traps triceps upper_back"),
        (Layer::Bones, "Bones", "arm foot hand head leg pelvis ribcage shoulder_girdle spine"),
        (Layer::Connective, "Tendons and fasciae", "connective"),
        (Layer::Shell, "Lower body", "foot_muscles"),
        (Layer::Shell, "Upper body", "hand_muscles"),
        (Layer::Shell, "Upper body", "shell"),
    ] {
        for id in ids.split_whitespace() {
            expected.insert((layer as u8, id), region);
        }
    }
    assert_eq!(groups.len(), expected.len());
    for (key, region) in expected {
        assert_eq!(groups[&key], region, "{}", key.1);
    }
    for (shell, muscle) in [("hand_l", "thenar_muscles_l"), ("foot_l", "abductor_hallucis_l")] {
        let leaf = |id| catalog.leaf(catalog.index(id).unwrap()).unwrap();
        let group = catalog.parent(leaf(shell)).unwrap();
        assert_eq!(catalog.parent(leaf(muscle)), Some(group));
        let mut display = Display::default();
        for shell_on in [true, false] {
            display.layers = [!shell_on, false, false, shell_on];
            assert!(catalog.visible(group, &display, false));
            assert_eq!(catalog.visible(leaf(shell), &display, false), shell_on);
            assert_eq!(catalog.visible(leaf(muscle), &display, false), !shell_on);
        }
    }
    let core = catalog.rows.iter().position(|r| r.name == "Core").unwrap();
    for (group, name) in [
        ("Obliques", "Internal oblique"),
        ("Lower back", "Deep spinal muscles (multifidus group)"),
    ] {
        let mut hits = Vec::new();
        catalog.walk(core, 0, &Panel::default(), &Display::default(), false, name, false, &mut hits);
        let path: Vec<_> = hits.iter().map(|&(i, depth)| (catalog.rows[i].name.as_str(), depth)).collect();
        assert_eq!(path, [("Core", 0), (group, 1), (name, 2)]);
    }
}

#[test]
fn anatomy_filler_has_no_catalog_row_or_pick() {
    let model = Model::bundled().unwrap();
    let catalog = Catalog::new(&model);
    let mut fillers = 0;
    for (index, structure) in model.structures.iter().enumerate() {
        if !model.filler_cells[structure.cell as usize] {
            continue;
        }
        fillers += 1;
        assert!(catalog.index(&structure.id).is_none());
        assert!(catalog.muscle(index).is_none());
        assert!(catalog.rows.iter().all(|row| row.sides.iter().all(|side| !side.contains(&index))));
    }
    assert_eq!(fillers, 4);
    assert!(catalog.rows.iter().all(|row| !row.name.eq_ignore_ascii_case("filler")));
    assert!(catalog.index("rectus_femoris_l").is_some());
}

#[test]
fn anatomy_xray_stretch_isolates_only_directly_stretched_structures() {
    let model = Arc::new(Model::bundled().unwrap());
    let renderer = Renderer::new(model.clone());
    let mut original = Frame::new(&model, Arc::new(Pose::rest(&model)));
    let (index, covered) = model.structures.iter().enumerate().find_map(|(i, s)| {
        let covered = s.surface.first()?;
        Some((i, renderer.catalog.index(covered)?))
    }).unwrap();
    let mut stretch = vec![0.; model.structures.len()];
    stretch[index] = 0.5;
    original.direct_stretch = stretch.into();
    let frame = decorate(&renderer, &original, &Display { xray: true, stretch: true, ..Display::default() }, &Chosen::default(), None);
    assert_ne!(&frame.paint[index].rgba[..3], &renderer.default_paint[index].rgba[..3]);
    assert_eq!(frame.paint[index].rgba[3], model.shown_alone);
    assert!(!frame.paint[index].selected);
    assert_eq!(frame.paint[covered].rgba, renderer.default_paint[covered].rgba);
}

mod foot {
    use super::*;
    use crate::anatomy::SceneFrame;
    use crate::model::activity::{Activity, Strength};
    use eframe::egui::{vec2, Event, Pos2, Rect};

    pub(super) struct Bench {
        pub ctx: egui::Context,
        pub panel: Panel,
        pub display: Display,
        pub scene: Option<SceneFrame>,
        pub error: Option<&'static str>,
        pub static_row: StaticRow,
        pub on: bool,
        pub width: f32,
        pub asked: usize,
        pub static_asked: usize,
        pub auto_asked: usize,
        pub pick_asked: usize,
    }

    /// Invented values for sixteen electrodes on the right side.
    pub(super) const SIXTEEN: [(&str, f32); 16] = [
        ("tibialis_anterior_r", 0.7), ("extensor_hallucis_longus_r", 0.5), ("gastrocnemius_medial_r", 0.25),
        ("soleus_r", 0.9), ("fibularis_longus_r", 0.65), ("rectus_femoris_r", 0.4), ("vastus_lateralis_r", 0.85),
        ("semitendinosus_r", 0.3), ("rectus_abdominis_r", 0.55), ("external_oblique_r", 0.35),
        ("internal_oblique_r", 0.2), ("sternocleidomastoid_r", 0.75), ("gluteus_maximus_r", 0.45),
        ("erector_spinae_cervical_r", 0.15), ("erector_spinae_thoracic_r", 0.3), ("erector_spinae_lumbar_r", 0.6),
    ];

    pub(super) fn activity(model: &Model, rows: &[(&str, f32)]) -> Activity {
        use crate::model::activity::targets;
        let mut places = [[Strength::NoElectrode; 3]; 2];
        let mut strengths = vec![Strength::NoElectrode; model.structures.len()];
        for (id, value) in rows {
            let value = if value.is_nan() { Strength::Missing } else { Strength::Value(*value) };
            let target = targets::lookup(id).unwrap();
            match target.muscle.place {
                Some(level) => places[target.side][level] = value,
                None => strengths[model.structures.iter().position(|s| s.id == *id).unwrap()] = value,
            }
        }
        Activity { strengths: strengths.into(), places, ..Default::default() }
    }

    impl Bench {
        pub(super) fn new(width: f32) -> Self {
            let ctx = egui::Context::default();
            ctx.style_mut(|s| s.animation_time = 0.);
            crate::ui::theme::install_fonts(&ctx);
            crate::ui::theme::apply(&ctx);
            let model = Arc::new(Model::bundled().unwrap());
            let frame = Frame::new(&model, Arc::new(Pose::rest(&model)));
            let scene = SceneFrame { file_id: 1, frame_index: 0, renderer: Renderer::new(model), original: frame.clone(), frame,
                activity: Default::default(), legs: Default::default(), decoration: None, pick_name: None };
            let mut panel = Panel::default();
            panel.channels = Channels { count: 16, used: [0, 16] };
            Bench { ctx, panel, display: Display::default(), scene: Some(scene), error: None,
                static_row: StaticRow::default(), on: true, width, asked: 0, static_asked: 0, auto_asked: 0, pick_asked: 0 }
        }

        pub(super) fn color(&mut self, rows: &[(&str, f32)]) {
            let scene = self.scene.as_mut().unwrap();
            scene.activity = activity(&scene.renderer.model, rows);
            self.display.emg_colors = true;
            self.panel.channels = Channels { count: 16, used: [0, 16] };
        }

        pub(super) fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(self.width, 700.));
            let raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let ctx = self.ctx.clone();
            let (mut on, mut asked, mut static_asked, mut auto_asked, mut pick_asked) =
                (self.on, self.asked, self.static_asked, self.auto_asked, self.pick_asked);
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::none().inner_margin(6.).fill(Color32::from_rgb(37, 37, 38))).show(ctx, |ui| {
                    let picked = self.panel.show(ui, &mut on, &mut self.display, self.scene.as_ref(), self.error, true, &self.static_row,
                        |event, _| match event {
                            PanelEvent::Channels => asked += 1,
                            PanelEvent::Static => static_asked += 1,
                            PanelEvent::StaticAuto => auto_asked += 1,
                            _ => {}
                        });
                    if picked { pick_asked += 1; }
                });
            });
            (self.on, self.asked, self.static_asked, self.auto_asked, self.pick_asked) =
                (on, asked, static_asked, auto_asked, pick_asked);
            out
        }

        /// Every text with the part of it that is seen.
        pub(super) fn texts(&mut self) -> Vec<(String, Rect)> {
            for _ in 0..3 { self.frame(vec![]); }
            let out = self.frame(vec![]);
            out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()).intersect(s.clip_rect))),
                _ => None,
            }).collect()
        }

        pub(super) fn click(&mut self, text: &str) {
            let at = self.texts().into_iter().find(|t| t.0 == text).unwrap_or_else(|| panic!("no {text}")).1.center();
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![Event::PointerGone]] { self.frame(events); }
        }

        /// Every text lies whole between the margins of the pane.
        fn inside(&mut self, what: &str) {
            let width = self.width;
            for _ in 0..4 { self.frame(vec![]); }
            for shape in self.frame(vec![]).shapes {
                let egui::Shape::Text(t) = shape.shape else { continue };
                let rect = t.galley.rect.translate(t.pos.to_vec2());
                assert!(rect.left() >= 5.5 && rect.right() <= width - 5.5, "{what}: {} {rect:?}", t.galley.text());
                assert!(rect.intersect(shape.clip_rect).bottom() <= 700., "{what}: {} is below the pane", t.galley.text());
            }
        }

        fn has(&mut self, text: &str) -> bool { self.texts().iter().any(|t| t.0 == text) }
    }

    /// The painter's picture can be a frame behind while playing. Numbers and colors stay together.
    #[test]
    fn percentages_belong_to_the_picture_on_screen() {
        let mut b = Bench::new(388.);
        b.panel.search = "Soleus".into();
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(64., 64.));
        let view = crate::model::camera::Camera::default().view(rect);
        // One pass as the window makes it: first the 3D view, then the pane.
        let pass = |b: &mut Bench| {
            let mut drawn = 0;
            let ctx = b.ctx.clone();
            let out = ctx.run(egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(388., 700.))), ..Default::default() }, |ctx| {
                let scene = b.scene.as_ref().unwrap();
                scene.paint_live(&ctx.layer_painter(egui::LayerId::background()), &view, rect, scene.frame_index, 100., None, true, false);
                drawn = scene.drawn(ctx).0;
                egui::CentralPanel::default().show(ctx, |ui| {
                    b.panel.show(ui, &mut true, &mut b.display, b.scene.as_ref(), None, true, &b.static_row, |_, _| {});
                });
            });
            let numbers: std::collections::BTreeSet<_> = out.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().parse::<i32>().ok(),
                _ => None,
            }).collect();
            (drawn, numbers)
        };
        let start = std::time::Instant::now();
        b.color(&[("soleus_r", 0.17)]);
        while !b.scene.as_ref().unwrap().status().shown {
            assert!(start.elapsed().as_secs() < 20);
            pass(&mut b);
        }
        b.color(&[("soleus_r", 0.91)]);
        b.scene.as_mut().unwrap().frame_index = 1;
        let mut seen = Vec::new();
        while seen.last() != Some(&1) {
            assert!(start.elapsed().as_secs() < 20);
            let (drawn, numbers) = pass(&mut b);
            assert_eq!(numbers, [[17], [91]][drawn as usize].into(), "frame {drawn} is on screen");
            seen.push(drawn);
        }
        assert_eq!(seen[0], 0, "the older picture was on screen first");
        // With every layer hidden there is no picture. The numbers are those of the frame.
        b.color(&[("soleus_r", 0.55)]);
        b.scene.as_mut().unwrap().frame_index = 2;
        assert!(b.has("55") && !b.has("91"));
    }

    const BUTTONS: [&str; 9] = ["Show in 3D", "Joint Bars", "EMG Colors", "Marker Gaps", "X-ray", "Muscles", "Bones", "Tendons and fasciae", "Head"];

    #[test]
    fn nothing_is_cut_at_any_width_or_scale() {
        for scale in [1., 1.25, 1.5, 2.] {
            for width in [177., 200., 240., 264., 300., 330., 360., 388., 520.] {
                let mut b = Bench::new(width);
                b.ctx.set_pixels_per_point(scale);
                b.display.joint_bars = true;
                b.inside(&format!("{width} at {scale}, plain"));
                b.panel.channels.used = [0; 2];
                b.inside(&format!("{width} at {scale}, no muscles"));
                b.color(&SIXTEEN);
                b.panel.search = "so".into();
                b.inside(&format!("{width} at {scale}, a search"));
                b.panel.search.clear();
                b.display.hidden = Arc::new(HashSet::from([3]));
                b.scene.as_mut().unwrap().activity.error = Some("장치의 표본 수를 확인할 수 없어요.".into());
                b.panel.chosen = b.scene.as_ref().unwrap().renderer.catalog.choice("rectus_femoris_r,soleus_l,sacrum");
                b.inside(&format!("{width} at {scale}, EMG"));
                let texts = b.texts();
                for name in BUTTONS.iter().chain(&["Name", "Show all", "Channels…"]) {
                    assert!(texts.iter().any(|t| t.0 == *name && t.1.is_positive()), "{width} at {scale}: {name}");
                }
                assert_eq!(texts.iter().filter(|t| t.0 == "Channels…").count(), 1, "{width} at {scale}");
                for (i, a) in texts.iter().enumerate() {
                    for b in &texts[..i] {
                        let shared = a.1.intersect(b.1);
                        assert!(shared.width() <= 0.5 || shared.height() <= 4., "{width} at {scale}: {} on {}", a.0, b.0);
                    }
                }
            }
        }
    }

    impl Bench {
        fn arrow(&mut self) -> Option<Pos2> {
            let label = self.texts().into_iter().find(|t| t.0 == "Joint Bars").unwrap().1;
            self.frame(vec![]).shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Path(p) if p.points.len() == 3 && p.fill == Color32::WHITE
                    && (p.points[0].y - label.center().y).abs() < 5. && p.points[0].x > label.right() =>
                    Some(p.points[2] - vec2(0., 2.)),
                _ => None,
            })
        }

        fn click_arrow(&mut self) {
            let at = self.arrow().expect("scale arrow");
            self.press(at);
        }
    }

    #[test]
    fn joint_scale_clicks_stay_in_the_panel() {
        for width in [388., 177.] {
            let mut b = Bench::new(width);
            assert!(b.arrow().is_none());
            b.click("Joint Bars");
            assert!(b.display.joint_bars && b.arrow().is_some());
            b.click_arrow();
            assert!(b.has("Auto") && b.display.joint_bars);
            let text = b.texts();
            let auto = text.iter().find(|t| t.0 == "Auto").unwrap().1;
            let left = auto.left() - 31.;
            assert!((left + 155.) <= width - 6.);
            if width == 177. { assert!((left - 15.).abs() < 1.); }
            assert!(hover(&mut b, auto.center()).is_empty());
            assert_eq!(b.display.joint_scale, 800);
            b.click_arrow();
            assert!(!b.has("Auto"));
            for choice in JOINT_SCALES {
                b.click_arrow();
                b.click(&if choice == 0 { "Auto".to_owned() } else { format!("{choice}°/s") });
                assert!(!b.has("Auto") && b.display.joint_bars);
                assert_eq!(b.display.joint_scale, choice);
            }
            assert!(!b.display.emg_colors);
            b.scene.as_mut().unwrap().legs.set_auto_step(Some(400));
            b.click_arrow();
            assert!(b.has("Auto · 400°/s"));
            b.press(egui::pos2(8., 650.));
            assert!(!b.has("Auto · 400°/s"));
            b.click_arrow();
            b.click("Joint Bars");
            assert!(b.arrow().is_none() && !b.has("Auto · 400°/s"));
            b.click("Joint Bars");
            assert_eq!(b.display.joint_scale, 1600);
            b.scene = None;
            b.error = Some("No static");
            assert!(b.arrow().is_none());
            b.click("Joint Bars");
            assert!(b.display.joint_bars);
        }
    }

    #[test]
    fn joint_scale_keys_follow_the_split_button() {
        use egui::Key::*;
        for width in [388., 177.] {
            let mut b = Bench::new(width);
            let tap = |b: &mut Bench, key, shift| {
                for pressed in [true, false] {
                    b.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false,
                        modifiers: egui::Modifiers { shift, ..Default::default() } }]);
                }
            };
            let keys = |b: &mut Bench, seq: &[egui::Key]| for &key in seq { tap(b, key, false); };
            b.click("Joint Bars");
            b.click_arrow();
            keys(&mut b, &[Escape]);
            assert!(!b.has("Auto") && scale_has_keys(&b.ctx));
            let arrow = b.ctx.memory(|m| m.focused().unwrap());
            keys(&mut b, &[ArrowDown, Home, ArrowUp, Enter]);
            assert_eq!(b.display.joint_scale, 0);
            keys(&mut b, &[Space, End, ArrowDown, Space]);
            assert_eq!(b.display.joint_scale, 1600);
            keys(&mut b, &[Enter, ArrowUp, ArrowUp, ArrowDown, Enter]);
            assert_eq!(b.display.joint_scale, 800);
            keys(&mut b, &[ArrowDown, Home, Tab]);
            assert!(!b.has("Auto") && !scale_has_keys(&b.ctx));
            tap(&mut b, Tab, true);
            assert_eq!(b.ctx.memory(|m| m.focused()), Some(arrow));
            keys(&mut b, &[Space, End]);
            tap(&mut b, Tab, true);
            assert!(!b.has("Auto") && scale_has_keys(&b.ctx));
            assert_ne!(b.ctx.memory(|m| m.focused()), Some(arrow));
            keys(&mut b, &[Enter]);
            assert!(!b.display.joint_bars);
            keys(&mut b, &[Space, Tab]);
            assert!(b.display.joint_bars);
            assert_eq!(b.ctx.memory(|m| m.focused()), Some(arrow));
            assert_eq!(b.display.joint_scale, 800);
        }
    }

    /// The widest number, plain and in the bold letters of a checked box.
    #[test]
    fn a_hundred_fits_at_every_scale() {
        for width in [177., 239., 240., 388.] {
            for scale in [1., 1.1, 1.15, 1.2, 1.25, 1.3, 1.4, 1.5, 1.6, 1.7, 1.75, 1.8, 1.9, 2., 2.25, 2.5, 3.] {
                let mut b = Bench::new(width);
                b.ctx.set_pixels_per_point(scale);
                b.frame(vec![]);
                b.panel.bold = crate::ui::theme::title_family(&b.ctx);
                for sides in [vec![("soleus_l", 1.), ("soleus_r", 1.)], vec![("soleus_l", 1.)], vec![("soleus_r", 1.)]] {
                    b.color(&sides);
                    b.panel.search = "soleus".into();
                    for chosen in ["", "soleus"] {
                        let catalog = &b.scene.as_ref().unwrap().renderer.catalog;
                        b.panel.chosen = if chosen.is_empty() { Chosen::default() } else { catalog.choice(chosen) };
                        let texts = b.texts();
                        let seen = texts.iter().filter(|t| t.0 == "100" && t.1.is_positive()).count();
                        assert_eq!((seen, texts.iter().any(|t| t.0 == "—")), (3 * sides.len(), false), "{width} at {scale}, {sides:?} {chosen}");
                    }
                    b.inside(&format!("{width} at {scale}, 100"));
                }
            }
        }
    }

    /// Two rows of buttons in a wide panel, no more than five in the narrow start width, and the link where it belongs.
    #[test]
    fn the_buttons_need_no_more_rows_than_drawn() {
        let narrow = vec![vec!["Show in 3D", "Joint Bars"], vec!["EMG Colors", "Channels…"], vec!["Marker Gaps", "X-ray"], vec!["Muscles", "Bones", "Head"], vec!["Tendons and fasciae"]];
        for (width, wanted) in [(388., vec![vec!["Show in 3D", "Joint Bars", "EMG Colors", "Marker Gaps"], vec!["X-ray", "Muscles", "Bones", "Tendons and fasciae", "Head"]]),
            // The start layout leaves 176.
            (177., narrow.clone()), (176., narrow.clone())] {
            let mut b = Bench::new(width);
            let texts = b.texts();
            let at = |name: &str| texts.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("{width}: {name}")).1;
            let above = at("Search").top();
            let mut rows: Vec<(f32, Vec<(f32, &str)>)> = vec![];
            for (name, rect) in texts.iter().filter(|t| t.1.bottom() < above && (BUTTONS.contains(&t.0.as_str()) || t.0 == "Channels…")) {
                match rows.iter_mut().find(|r| (r.0 - rect.center().y).abs() < 6.) {
                    Some(row) => row.1.push((rect.left(), name)),
                    None => rows.push((rect.center().y, vec![(rect.left(), name)])),
                }
            }
            let rows: Vec<Vec<_>> = rows.into_iter().map(|(_, mut row)| { row.sort_by(|a, b| a.0.total_cmp(&b.0)); row.into_iter().map(|r| r.1).collect() }).collect();
            // The narrower letters of a Mac take the first button of the next row along.
            if cfg!(target_os = "macos") { assert!(rows.len() <= wanted.len() && rows.concat() == wanted.concat(), "{width}: {rows:?}"); }
            else { assert_eq!(rows, wanted, "{width}"); }
            let head = at("Name").center().y;
            assert_eq!((at("Channels…").center().y - head).abs() < 3., width == 388.);
        }
    }

    /// What comes on screen while the pointer rests here. A cut name counts as its whole letters too.
    fn hover(b: &mut Bench, at: Pos2) -> Vec<String> {
        let plain = b.texts();
        for dx in [4., 0.] { b.frame(vec![Event::PointerMoved(at + vec2(dx, 0.))]); }
        for _ in 0..60 { b.frame(vec![]); }
        let texts = b.texts();
        b.frame(vec![Event::PointerGone]);
        let mut more: Vec<_> = texts.into_iter().map(|t| t.0).collect();
        for (text, _) in plain { if let Some(i) = more.iter().position(|t| *t == text) { more.remove(i); } }
        more
    }

    /// Off without EMG, a press without muscles opens the table, else on and off.
    #[test]
    fn emg_colors_shows_its_state_by_itself() {
        let mut b = Bench::new(388.);
        assert!(!b.has("L %"));
        b.panel.channels = Channels::default();
        b.display.emg_colors = true;
        assert!(!b.has("Channels…"));
        b.click("EMG Colors");
        assert!(b.display.emg_colors, "a file without EMG keeps the saved choice");

        b.display.emg_colors = false;
        b.panel.channels.count = 16;
        b.click("EMG Colors");
        assert_eq!((b.display.emg_colors, b.asked), (true, 1), "the first switch opens the table");
        assert_eq!(b.ctx.data(|d| d.get_temp::<u8>(egui::Id::new(OPEN_CHANNELS))), Some(3));
        b.click("Channels…");
        assert_eq!(b.asked, 2);
        b.click("EMG Colors");
        assert_eq!((b.display.emg_colors, b.asked), (true, 3), "until a muscle is set, every press opens it");
        let blue = |b: &mut Bench| {
            let at = b.texts().into_iter().find(|t| t.0 == "EMG Colors").unwrap().1.center();
            b.frame(vec![]).shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == ON && r.rect.contains(at)))
        };
        assert!(!blue(&mut b), "nothing is colored yet");
        b.panel.channels.used = [0, 1];
        assert!(blue(&mut b));
        b.click("EMG Colors");
        assert_eq!((b.display.emg_colors, b.asked), (false, 3));

        // A replay offers no table, and no colors where the recording had none.
        b.panel.replay = true;
        for (colors, used) in [(false, [0, 1]), (true, [0, 0])] {
            b.display.emg_colors = colors;
            b.panel.channels.used = used;
            assert!(!b.has("Channels…"));
            b.click("EMG Colors");
            assert_eq!((b.display.emg_colors, b.asked), (colors, 3));
        }
    }

    /// The user asked for no line in the panel, in no state. What it can show: controls, names of the list, numbers.
    #[test]
    fn no_state_writes_a_sentence() {
        const OTHER: [&str; 16] = ["Name", "L", "R", "L %", "R %", "—", "Search", "×", "▼", "›", "Show all", "Channels…", "Pick Static…", "Static", "…", "3 hidden"];
        let plain = |b: &mut Bench, what: &str| {
            for (n, bars) in [false, true].into_iter().enumerate() {
                for colors in [false, true] {
                    (b.display.joint_bars, b.display.emg_colors) = (bars, colors);
                    let names: Vec<_> = Catalog::new(&Model::bundled().unwrap()).rows.into_iter().map(|r| r.name).collect();
                    for (text, rect) in b.texts() {
                        let known = BUTTONS.contains(&text.as_str()) || OTHER.contains(&text.as_str()) || names.contains(&text)
                            || text.parse::<u8>().is_ok() || text == b.panel.search;
                        assert!(known, "{what} {n} {colors}: {text} at {rect:?}");
                    }
                }
            }
        };
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            b.color(&SIXTEEN);
            plain(&mut b, "a body");
            b.scene.as_mut().unwrap().activity.pending = true;
            b.scene.as_mut().unwrap().activity.strengths = Arc::from([Strength::Missing]);
            plain(&mut b, "reading EMG");
            b.color(&SIXTEEN);
            b.scene.as_mut().unwrap().activity.error = Some("장치의 표본 수를 확인할 수 없어요.".into());
            b.scene.as_mut().unwrap().frame.lower_only = true;
            b.panel.joint = Some(JointFocus { reference: "pelvis".into(), moving: "thigh_l".into() });
            plain(&mut b, "trouble, legs, a joint");
            b.panel.search = "nothing at all".into();
            plain(&mut b, "nothing found");
            assert!(!b.texts().iter().any(|t| t.0 == "Lower body"));
            b.panel.search.clear();
            b.panel.replay = true;
            b.panel.channels = Channels { count: 16, ..Default::default() };
            plain(&mut b, "a replay without assignment");
            b.panel.replay = false;
            for channels in [Channels { count: 16, used: [0, 16] }, Channels::default()] {
                b.scene = None;
                b.panel.channels = channels;
                plain(&mut b, "no pose yet");
                b.error = Some("같은 날 static 파일이 없어요.");
                plain(&mut b, "no static");
                assert_eq!(b.texts().last().unwrap().0, "Pick Static…");
                b.error = None;
            }
        }
    }

    /// No control explains itself. Only a name that is cut shows whole.
    #[test]
    fn a_hover_text_is_only_the_whole_of_a_cut_name() {
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            b.color(&SIXTEEN);
            b.scene.as_mut().unwrap().activity.error = Some("장치의 표본 수를 확인할 수 없어요.".into());
            b.panel.search = "extensor".into();
            let names: Vec<_> = Catalog::new(&Model::bundled().unwrap()).rows.into_iter().map(|r| r.name).collect();
            let mut whole = 0;
            for (text, rect) in b.texts() {
                let shown = hover(&mut b, rect.center());
                if shown.is_empty() { continue; }
                assert!(names.contains(&text) && shown == [text.clone()], "{width}: {text} shows {shown:?}");
                whole += 1;
            }
            // Boxes and eyes have no letters: every place of one row.
            let row = b.texts().into_iter().rev().find(|t| names.contains(&t.0)).unwrap().1.center().y;
            for x in (8..width as usize - 6).step_by(6) {
                let shown = hover(&mut b, Pos2::new(x as f32, row));
                assert!(shown.iter().all(|t| names.contains(t)), "{width}: {shown:?} at {x}");
            }
            assert!(whole > 0 || width > 200., "no name is cut at {width}");
            b.scene = None;
            b.error = Some("같은 날 static 파일이 없어요.");
            for (_, rect) in b.texts() { assert_eq!(hover(&mut b, rect.center()), [""; 0], "{width}: no static"); }
        }
    }

    /// Amber warning triangles painted now.
    fn warning_marks(b: &mut Bench) -> Vec<Rect> {
        fn walk(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Path(p) if p.closed && p.points.len() == 3
                    && p.stroke.color == egui::epaint::ColorMode::Solid(crate::ui::theme::WARN) =>
                    out.push(Rect::from_points(&p.points)),
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                _ => {}
            }
        }
        let mut out = vec![];
        for clipped in b.frame(vec![]).shapes { walk(&clipped.shape, &mut out); }
        out
    }

    /// Color of the first painted text with this whole string.
    fn text_color(b: &mut Bench, text: &str) -> Option<Color32> {
        b.frame(vec![]).shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == text => t.galley.job.sections.first().map(|s| s.format.color),
            _ => None,
        })
    }

    #[test]
    fn automatic_static_row_has_a_blue_name_and_no_clear() {
        let mut b = Bench::new(388.);
        b.static_row = StaticRow { path: Some(PathBuf::from("/takes/000001_tsta_static.takm")), manual: false, differs: false, clear: false };
        let texts = b.texts();
        let label = texts.iter().find(|t| t.0 == "Static").unwrap().1;
        let name = texts.iter().find(|t| t.0 == "000001_tsta_static.takm").unwrap().1;
        let search = texts.iter().find(|t| t.0 == "Search").unwrap().1;
        assert!(label.right() < name.left() && name.bottom() < search.top());
        assert!(texts.iter().all(|t| t.0 != "×"));
        assert_eq!(text_color(&mut b, "Static"), Some(Color32::from_gray(0x8a)));
        assert_eq!(text_color(&mut b, "000001_tsta_static.takm"), Some(emg::LINK));
        assert!(warning_marks(&mut b).is_empty());
    }

    #[test]
    fn hand_pick_static_row_has_clear_and_a_mark_only_when_it_differs() {
        for (differs, marked) in [(false, false), (true, true)] {
            let mut b = Bench::new(388.);
            b.static_row = StaticRow { path: Some(PathBuf::from("/picks/000001_tstb_pick.tak")), manual: true, differs, clear: true };
            let texts = b.texts();
            let label = texts.iter().find(|t| t.0 == "Static").unwrap().1;
            let name = texts.iter().find(|t| t.0 == "000001_tstb_pick.tak").unwrap().1;
            let clear = texts.iter().find(|t| t.0 == "×").unwrap().1;
            assert!(name.right() <= clear.left(), "the × is at the right end");
            let marks = warning_marks(&mut b);
            assert_eq!(marks.len(), marked as usize, "{differs}");
            if marked {
                assert!(marks[0].left() >= label.right() && marks[0].right() <= name.left(), "{:?}", marks[0]);
            }
        }
    }

    #[test]
    fn static_name_opens_the_picker_and_clear_asks_for_auto() {
        let mut b = Bench::new(388.);
        b.static_row = StaticRow { path: Some(PathBuf::from("pick.tak")), manual: true, differs: false, clear: true };
        b.click("pick.tak");
        assert_eq!((b.static_asked, b.pick_asked, b.auto_asked), (1, 1, 0));
        b.click("×");
        assert_eq!((b.static_asked, b.pick_asked, b.auto_asked), (1, 1, 1));
    }

    #[test]
    fn loading_keeps_the_static_row_height_and_shows_a_known_hand_pick() {
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            b.scene = None;
            b.error = None;
            let plain = b.texts();
            let label = plain.iter().find(|t| t.0 == "Static").unwrap().1;
            assert!(plain.iter().all(|t| t.0 != "×"));
            b.static_row = StaticRow { path: Some(PathBuf::from("000001_tsta_pick.tak")), manual: true, differs: false, clear: true };
            let texts = b.texts();
            let name = texts.iter().find(|t| t.0 == "000001_tsta_pick.tak").unwrap().1;
            assert!((name.center().y - label.center().y).abs() < 0.5, "{width}");
            assert!(texts.iter().any(|t| t.0 == "×"));
            b.click("000001_tsta_pick.tak");
            assert_eq!((b.static_asked, b.pick_asked), (1, 1), "{width}: clickable while loading");
        }
    }

    #[test]
    fn error_keeps_only_a_hand_pick_row_above_pick_static() {
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            b.scene = None;
            b.error = Some("같은 날 static 파일이 없어요.");
            b.static_row = StaticRow { path: Some(PathBuf::from("000001_tsta_static.tak")), manual: false, differs: false, clear: false };
            let texts = b.texts();
            assert!(texts.iter().all(|t| t.0 != "Static" && t.0 != "000001_tsta_static.tak" && t.0 != "×"), "{width}: {texts:?}");
            assert_eq!(texts.last().unwrap().0, "Pick Static…");
            b.static_row = StaticRow { path: Some(PathBuf::from("000001_tsta_pick.tak")), manual: true, differs: false, clear: true };
            let texts = b.texts();
            let label = texts.iter().find(|t| t.0 == "Static").unwrap().1;
            let name = texts.iter().find(|t| t.0 == "000001_tsta_pick.tak").unwrap().1;
            let clear = texts.iter().find(|t| t.0 == "×").unwrap().1;
            let pick = texts.iter().find(|t| t.0 == "Pick Static…").unwrap().1;
            assert!(label.bottom() < pick.top() && name.bottom() < pick.top() && clear.bottom() < pick.top(), "{width}");
            b.click("000001_tsta_pick.tak");
            assert_eq!((b.static_asked, b.pick_asked), (1, 1), "{width}");
            b.click("×");
            assert_eq!(b.auto_asked, 1, "{width}");
        }
    }

    #[test]
    fn anatomy_off_has_no_static_row() {
        let mut b = Bench::new(388.);
        b.on = false;
        b.static_row = StaticRow { path: Some(PathBuf::from("000001_tsta_pick.tak")), manual: true, differs: true, clear: true };
        let texts = b.texts();
        assert!(texts.iter().all(|t| t.0 != "Static" && t.0 != "000001_tsta_pick.tak" && t.0 != "×"), "{texts:?}");
    }

    #[test]
    fn a_long_static_name_keeps_the_mark_and_clear_inside_a_177_pt_panel() {
        let name = "000001_tsta_very_long_static_file_name_with_many_parts_0123456789.takm";
        let mut b = Bench::new(177.);
        b.static_row = StaticRow { path: Some(PathBuf::from(format!("/takes/{name}"))), manual: true, differs: true, clear: true };
        let texts = b.texts();
        let label = texts.iter().find(|t| t.0 == "Static").unwrap().1;
        let file = texts.iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("no name in {texts:?}")).1;
        let clear = texts.iter().find(|t| t.0 == "×").unwrap().1;
        let marks = warning_marks(&mut b);
        assert_eq!(marks.len(), 1);
        let mark = marks[0];
        for rect in [label, file, clear, mark] {
            assert!(rect.left() >= 5.5 && rect.right() <= 177. - 5.5, "{rect:?}");
        }
        assert!(mark.left() >= label.right() && mark.right() <= file.left());
        assert!(file.right() <= clear.left());
        assert!((label.center().y - file.center().y).abs() < 1.0);
        assert!((clear.center().y - label.center().y).abs() < 2.0);
        let top = [label, file, clear, mark].iter().map(|r| r.top()).fold(f32::INFINITY, f32::min);
        let bottom = [label, file, clear, mark].iter().map(|r| r.bottom()).fold(f32::NEG_INFINITY, f32::max);
        assert!(bottom - top <= 20.5, "one row: {top}..{bottom}");
        assert_eq!(hover(&mut b, file.center()), [name.to_owned()]);
        assert!(hover(&mut b, label.center()).is_empty());
        assert!(hover(&mut b, clear.center()).is_empty());
    }

    /// Everything on: the list goes down to the end of the pane.
    #[test]
    fn nothing_stands_under_the_list() {
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            b.color(&SIXTEEN);
            b.display.joint_bars = true;
            for row in 0..b.scene.as_ref().unwrap().renderer.catalog.rows.len() { b.panel.expanded.insert(row); }
            let texts = b.texts();
            assert!(texts.iter().all(|t| !["°/s", "0 ~ ", "전극 없음", "지금 값 없음"].iter().any(|word| t.0.contains(word))), "{width}: {texts:?}");
            let last = texts.iter().map(|t| t.1.bottom()).fold(0., f32::max);
            assert!(last > 670., "{width}: the list ends at {last}");
        }
    }

    /// A command can still color the muscles by length. The panel offers no button and shows no number for it.
    #[test]
    fn stretch_is_not_in_the_panel() {
        let mut b = Bench::new(388.);
        let plain = b.texts();
        assert!(plain.iter().all(|t| !t.0.contains("Stretch") && !t.0.contains("static보다")));
        b.display.stretch = true;
        assert_eq!(b.texts(), plain);
        b.click("EMG Colors");
        assert_eq!((b.display.stretch, b.display.emg_colors), (false, true), "one color at a time");
    }

    impl Bench {
        fn press(&mut self, at: Pos2) {
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
            for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![Event::PointerGone]] { self.frame(events); }
        }

        /// Left edge of every box by its look, in the row of this name.
        fn row_boxes(&mut self, name: &str) -> Vec<(Rect, Color32)> {
            let row = self.texts().into_iter().find(|t| t.0 == name).unwrap_or_else(|| panic!("no {name}")).1.center().y;
            self.frame(vec![]).shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.size() == vec2(13., 13.) && (r.rect.center().y - row).abs() < 3. => Some((r.rect, r.stroke.color)),
                _ => None,
            }).collect()
        }

        fn chosen(&self) -> Vec<String> {
            let model = &self.scene.as_ref().unwrap().renderer.model;
            self.panel.chosen.iter().map(|i| model.structures[i].id.clone()).collect()
        }
    }

    /// Boxes add and take away. A name chooses its muscle alone, both sides.
    #[test]
    fn boxes_add_and_names_choose_alone() {
        for (width, colored) in [(388., false), (388., true), (177., false), (177., true)] {
            let mut b = Bench::new(width);
            if colored { b.color(&SIXTEEN); }
            let press = |b: &mut Bench, name: &str, side: usize| { let at = b.row_boxes(name)[side].0.center(); b.press(at); };
            b.panel.search = "adductor magnus".into();
            press(&mut b, "Adductors", 1);
            let group = b.chosen();
            assert!(group.len() > 3 && group.iter().all(|id| id.ends_with("_r")), "{group:?}");
            press(&mut b, "Adductors", 1);
            assert!(b.chosen().is_empty(), "{width}: the second press takes them away");
            b.panel.search = "soleus".into();
            press(&mut b, "Calves", 0);
            let calves = b.chosen();
            press(&mut b, "Soleus", 0);
            assert_eq!(b.chosen().len(), calves.len() - 1);
            let color = |b: &mut Bench, name: &str| b.row_boxes(name).into_iter().map(|b| b.1).collect::<Vec<_>>();
            let (empty, part) = (Color32::from_gray(0x8a), Color32::from_rgb(0x5a, 0xa9, 0xff));
            assert_eq!(color(&mut b, "Calves"), [part, empty]);
            press(&mut b, "Soleus", 1);
            assert_eq!(color(&mut b, "Soleus"), [empty, Color32::from_rgb(0xa9, 0xd4, 0xff)]);
            assert_eq!(color(&mut b, "Calves"), [part, part]);
            assert_eq!(b.chosen().len(), calves.len(), "two muscles at once");
            b.click("Soleus");
            assert_eq!(b.chosen().iter().collect::<HashSet<_>>(), [&"soleus_l".into(), &"soleus_r".into()].into());
            b.panel.search = "sacrum".into();
            assert_eq!(b.row_boxes("Sacrum").len(), 1);
            press(&mut b, "Sacrum", 0);
            assert_eq!(b.chosen().len(), 3);
            assert_eq!(color(&mut b, "Pelvis"), [part, part]);
            press(&mut b, "Sacrum", 0);
            assert_eq!(b.chosen().len(), 2);
        }
    }

    /// The letters stand once, in the head of the list. A muscle checked on a side makes its row blue.
    #[test]
    fn rows_have_no_letters_and_checked_rows_are_blue() {
        for width in [177., 388.] {
            let mut b = Bench::new(width);
            let texts = b.texts();
            for letter in ["L", "R"] { assert_eq!(texts.iter().filter(|t| t.0 == letter).count(), 1, "{width}: {letter}"); }
            let catalog = &b.scene.as_ref().unwrap().renderer.catalog;
            let leaf = catalog.leaf(catalog.index("rectus_femoris_r").unwrap()).unwrap();
            b.panel.reveal(catalog, leaf);
            b.panel.chosen = catalog.choice("rectus_femoris_r,vastus_lateralis_l,vastus_medialis");
            for _ in 0..4 { b.frame(vec![]); }
            let blue = b.frame(vec![]).shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == Color32::from_rgb(30, 76, 106))).count();
            assert_eq!(blue, 3, "{width}: the muscles, not their groups");
        }
    }

    #[test]
    fn a_gap_is_a_dash_and_a_muscle_without_electrode_is_empty() {
        let mut b = Bench::new(388.);
        b.color(&[("rectus_femoris_r", 0.6), ("vastus_lateralis_r", f32::NAN), ("soleus_l", 0.), ("tibialis_anterior_r", 1.4)]);
        let scene = b.scene.as_ref().unwrap();
        let catalog = &scene.renderer.catalog;
        let measured = emg::Measured::new(catalog, &scene.activity).unwrap();
        let cell = |id: &str, up: usize, side| {
            let mut row = catalog.leaf(catalog.index(id).unwrap()).unwrap();
            for _ in 0..up { row = catalog.parent(row).unwrap(); }
            emg::percent(measured.strongest(&catalog.rows[row], side))
        };
        assert_eq!(cell("rectus_femoris_r", 0, 1), "60");
        assert_eq!(cell("rectus_femoris_r", 0, 0), "");
        assert_eq!(cell("vastus_lateralis_r", 0, 1), "—");
        assert_eq!(cell("vastus_lateralis_r", 1, 1), "60", "the group shows its strongest");
        assert_eq!(cell("soleus_l", 0, 0), "0", "zero is a value");
        assert_eq!(cell("tibialis_anterior_r", 0, 1), "100");
        assert_eq!(cell("tibialis_anterior_r", 2, 1), "100");
        assert_eq!(measured.sides, [true; 2]);
        // One measured side: a narrow panel gives the room of the other numbers to the names.
        let mut narrow = Bench::new(177.);
        narrow.color(&SIXTEEN);
        assert!(narrow.has("R %") && narrow.has("L") && !narrow.has("L %"));
        let mut both = Bench::new(177.);
        both.color(&[("soleus_l", 0.2), ("soleus_r", 0.2)]);
        assert!(both.has("R %") && both.has("L %"));
    }

    #[test]
    fn the_back_muscle_is_one_row_with_its_strongest_place() {
        let mut b = Bench::new(388.);
        b.color(&[("erector_spinae_lumbar_r", 0.62), ("erector_spinae_thoracic_r", f32::NAN)]);
        let scene = b.scene.as_ref().unwrap();
        let catalog = &scene.renderer.catalog;
        let measured = emg::Measured::new(catalog, &scene.activity).unwrap();
        assert_eq!(measured.sides, [false, true]);
        let row = catalog.leaf(catalog.index("erector_spinae_r").unwrap()).unwrap();
        assert_eq!(catalog.rows.iter().filter(|r| r.name.contains("rector spinae")).count(), 1);
        let group = catalog.parent(row).unwrap();
        for row in [row, group, catalog.parent(group).unwrap()] {
            assert_eq!(measured.strongest(&catalog.rows[row], 1), Strength::Value(0.62), "{}", catalog.rows[row].name);
            assert_eq!(measured.strongest(&catalog.rows[row], 0), Strength::NoElectrode);
        }
        assert!(emg::Measured::new(catalog, &Activity::default()).is_none());
    }

    #[test]
    fn a_muscle_on_two_devices_has_an_orange_dash_in_its_own_row() {
        let mut b = Bench::new(388.);
        b.color(&[("soleus_r", f32::NAN), ("rectus_femoris_r", 0.4), ("erector_spinae_lumbar_r", f32::NAN), ("erector_spinae_thoracic_r", 0.3)]);
        let twice = ["soleus_r", "erector_spinae_lumbar_r"].map(str::to_owned);
        b.scene.as_mut().unwrap().activity.twice = Arc::new(twice.into());
        let scene = b.scene.as_ref().unwrap();
        let catalog = &scene.renderer.catalog;
        let measured = emg::Measured::new(catalog, &scene.activity).unwrap();
        let leaf = |id: &str| catalog.leaf(catalog.index(id).unwrap()).unwrap();
        let cell = |row: usize| { let (value, twice) = measured.cell(&catalog.rows[row], 1); (emg::percent(value), twice) };
        assert_eq!(cell(leaf("soleus_r")), ("—".into(), true));
        assert_eq!(cell(catalog.parent(leaf("soleus_r")).unwrap()), ("—".into(), false), "the group");
        assert_eq!(cell(leaf("rectus_femoris_r")), ("40".into(), false));
        assert_eq!(cell(leaf("erector_spinae_r")), ("30".into(), false), "another place has a value");
        b.panel.search = "Soleus".into();
        let dashes: Vec<_> = b.frame(vec![]).shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "—" => Some(t.galley.job.sections[0].format.color),
            _ => None,
        }).collect();
        assert_eq!(dashes.iter().filter(|c| **c == emg::WRONG).count(), 1, "{dashes:?}");
        b.inside("two devices");
    }

    /// `cargo test … panel_time -- --ignored --nocapture`. Layout and tessellation of the whole panel, 600 frames each.
    #[test]
    #[ignore = "measures time"]
    fn panel_time() {
        let mut b = Bench::new(388.);
        b.color(&SIXTEEN);
        let scene = b.scene.as_ref().unwrap();
        let all: Vec<_> = (0..scene.renderer.catalog.rows.len()).collect();
        for row in all { b.panel.expanded.insert(row); }
        let mut times = vec![];
        for round in 0..6 {
            let on = round % 2 == 1;
            b.display.emg_colors = on;
            b.display.joint_bars = on;
            for _ in 0..60 { b.frame(vec![]); }
            let start = std::time::Instant::now();
            for _ in 0..600 {
                let out = b.frame(vec![]);
                std::hint::black_box(b.ctx.tessellate(out.shapes, 1.));
            }
            times.push((on, start.elapsed().as_secs_f64() / 0.6));
        }
        for (on, ms) in times { println!("EMG Colors and Joint Bars {}: {ms:.3} ms per frame", if on { "on " } else { "off" }); }
    }

    /// `cargo test … panel_pictures -- --ignored '{out}/panel_pictures'`. Invented values, body at rest.
    #[test]
    #[ignore = "writes pictures"]
    fn panel_pictures() {
        let Some(dir) = std::env::args().find(|a| a.ends_with("panel_pictures") && a.contains('/')) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        for (width, scale) in [(388., 1.), (388., 1.5), (177., 1.), (177., 1.5), (177., 2.)] {
            let start = || Bench::new(width);
            // The groups of these are open, these are chosen.
            let show = |b: &mut Bench, open: &str, ids: &str| {
                let catalog = &b.scene.as_ref().unwrap().renderer.catalog;
                for i in catalog.named(open).unwrap() { b.panel.reveal(catalog, catalog.leaf(i).unwrap()); }
                b.panel.chosen = if ids.is_empty() { Chosen::default() } else { catalog.choice(ids) };
            };
            let mut states: Vec<(&str, Bench)> = vec![];
            for (name, colored, open, ids) in [
                ("emg_one_right", true, "vastus_lateralis", "vastus_lateralis_r"), ("nothing", false, "vastus_lateralis", ""),
                ("one_right", false, "vastus_lateralis", "vastus_lateralis_r"), ("one_both", false, "vastus_lateralis", "vastus_lateralis"),
                ("part_folded", false, "", "vastus_lateralis_r"), ("emg_no_electrode", true, "vastus_lateralis", "vastus_medialis_r"),
                ("several", false, "vastus_lateralis,tibialis_anterior", "rectus_femoris_r,vastus_lateralis_l,tibialis_anterior_r"),
                ("emg_several", true, "vastus_lateralis,tibialis_anterior", "rectus_femoris_r,vastus_lateralis_l,tibialis_anterior_r"),
                ("middle", false, "sacrum,lumbar_vertebrae", "sacrum,lumbar_vertebrae")] {
                let mut b = start();
                if name == "middle" { b.panel.expanded.clear(); }
                if colored { b.color(&SIXTEEN); }
                if !open.is_empty() { show(&mut b, open, ids); } else { b.panel.chosen = b.scene.as_ref().unwrap().renderer.catalog.choice(ids); }
                states.push((name, b));
            }
            let mut b = start(); show(&mut b, "vastus_lateralis", ""); b.display.emg_colors = true; b.panel.channels.used = [0; 2]; states.push(("no_muscles", b));
            let mut b = start(); show(&mut b, "vastus_lateralis", ""); b.panel.channels = Channels::default(); states.push(("no_emg", b));
            let mut b = start(); show(&mut b, "vastus_lateralis", "");
            b.display.hide_ids(&b.scene.as_ref().unwrap().renderer.catalog, "vastus_lateralis"); states.push(("hidden", b));
            let mut b = start(); b.panel.search = "vastus".into(); states.push(("search", b));
            for (name, file, manual, differs) in [("static_auto", "still_01.takm", false, false),
                ("static_hand", "still_02.takm", true, false), ("static_other", "still_of_another_person_with_a_long_name.takm", true, true)] {
                let mut b = start();
                b.static_row = StaticRow { path: Some(PathBuf::from("/takes").join(file)), manual, differs, clear: manual };
                states.push((name, b));
            }
            let mut b = start(); b.color(&[("soleus_l", 0.2), ("soleus_r", 1.), ("vastus_lateralis_r", f32::NAN), ("rectus_femoris_l", 0.4)]);
            show(&mut b, "vastus_lateralis", "soleus,rectus_femoris_l"); states.push(("emg_both_sides", b));
            let mut b = start(); b.color(&SIXTEEN); show(&mut b, "vastus_lateralis", "");
            let mut activity = { let mut rows = SIXTEEN; rows[6].1 = f32::NAN; activity(&b.scene.as_ref().unwrap().renderer.model, &rows) };
            activity.twice = Arc::new(["vastus_lateralis_r".to_owned()].into());
            activity.error = Some("두 장치에 함께 연결돼 색을 못 정해요: Vastus lateralis R. Channels…에서 한쪽을 지워 주세요.".into());
            b.scene.as_mut().unwrap().activity = activity;
            states.push(("two_devices", b));
            let mut b = start(); b.scene = None; b.error = Some("같은 날 static 파일이 없어요."); b.display.joint_bars = true; states.push(("no_static", b));
            let mut b = start(); show(&mut b, "vastus_lateralis", ""); b.scene.as_mut().unwrap().frame.lower_only = true; states.push(("legs_only", b));
            for (name, mut b) in states {
                b.ctx.set_pixels_per_point(scale);
                b.ctx.set_fonts(egui::FontDefinitions::default());
                b.frame(vec![]);
                crate::ui::theme::install_fonts(&b.ctx);
                b.panel.bold = egui::FontFamily::Name("Pane Bold".into());
                let mut textures = crate::pictures::soft_render::Textures::default();
                let mut out = b.frame(vec![]);
                for _ in 0..4 { textures.set(&out.textures_delta); out = b.frame(vec![]); }
                textures.set(&out.textures_delta);
                let size = [(width * scale) as usize, (700. * scale) as usize];
                let image = crate::pictures::soft_render::paint(&b.ctx.tessellate(out.shapes, scale), &textures, size, scale, Color32::BLACK);
                let rgba: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                crate::pictures::shot::save_png(&std::path::Path::new(&dir).join(format!("{name}_{width}_{scale}.png")), size[0], size[1], &rgba).unwrap();
            }
        }
    }
}
