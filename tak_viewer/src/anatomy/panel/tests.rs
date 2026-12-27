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
fn narrow_header_keeps_show_all_without_count() {
    for width in [240., 388.] {
        let mut label = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width - 12., 20.));
        label.max.x = side_columns(label)[0].left();
        label.min.x += 26.;
        let (name, count, link) = header_parts(label);
        assert_eq!(count.is_some(), width > 240.);
        assert!(name.right() <= link.left() && link.right() == label.right());
        assert_eq!(link.width(), 58.);
    }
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
        assert!(catalog.cycle(None, index).is_none());
        assert!(catalog.structure_pick(index).is_none());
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
    let frame = decorate(&renderer, &original, &Display { xray: true, stretch: true, ..Display::default() }, None, None);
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
        pub width: f32,
        pub asked: usize,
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
            panel.channels = Channels { count: 16, used: [0, 16], pending: false };
            Bench { ctx, panel, display: Display::default(), scene: Some(scene), error: None, width, asked: 0 }
        }

        pub(super) fn color(&mut self, rows: &[(&str, f32)]) {
            let scene = self.scene.as_mut().unwrap();
            scene.activity = activity(&scene.renderer.model, rows);
            self.display.emg_colors = true;
            self.panel.channels = Channels { count: 16, used: [0, 16], pending: false };
        }

        pub(super) fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(self.width, 700.));
            let raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            let ctx = self.ctx.clone();
            ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::none().inner_margin(6.).fill(Color32::from_rgb(37, 37, 38))).show(ctx, |ui| {
                    let mut on = true;
                    self.panel.show(ui, &mut on, &mut self.display, self.scene.as_ref(), self.error, None, true,
                        |event, _| if matches!(event, PanelEvent::Channels) { self.asked += 1; });
                });
            })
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
                    b.panel.show(ui, &mut true, &mut b.display, b.scene.as_ref(), None, None, true, |_, _| {});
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

    #[test]
    fn nothing_is_cut_at_any_width_or_scale() {
        for scale in [1., 1.25, 1.5, 2.] {
            for width in [177., 200., 240., 300., 330., 360., 388., 520.] {
                let mut b = Bench::new(width);
                b.ctx.set_pixels_per_point(scale);
                b.display.joint_bars = true;
                b.inside(&format!("{width} at {scale}, plain"));
                b.display.stretch = true;
                b.inside(&format!("{width} at {scale}, Stretch"));
                b.display.stretch = false;
                b.panel.channels.used = [0; 2];
                b.inside(&format!("{width} at {scale}, no muscles"));
                b.color(&SIXTEEN);
                b.panel.search = "so".into();
                b.inside(&format!("{width} at {scale}, a search"));
                b.panel.search.clear();
                b.display.hidden = Arc::new(HashSet::from([3]));
                b.inside(&format!("{width} at {scale}, EMG"));
                for name in ["Show in 3D", "Joint Bars", "Marker Gaps", "X-ray", "Stretch", "Muscles", "Bones",
                    "Tendons and fasciae", "Head", "EMG Colors", "Channels…", "16 channels · R"] {
                    let texts = b.texts();
                    assert!(texts.iter().any(|t| t.0 == name && t.1.is_positive()), "{width} at {scale}: {name}");
                }
                let texts = b.texts();
                let at = |name: &str| texts.iter().find(|t| t.0 == name).unwrap().1;
                let bars = [at("Joint Bars"), at("Marker Gaps")];
                assert!(width < 360. || (bars[0].center().y == bars[1].center().y && bars[0].right() < bars[1].left()),
                    "Joint Bars is beside Marker Gaps");
                for (i, a) in texts.iter().enumerate() {
                    for b in &texts[..i] {
                        let shared = a.1.intersect(b.1);
                        assert!(shared.width() <= 0.5 || shared.height() <= 4., "{width} at {scale}: {} on {}", a.0, b.0);
                    }
                }
            }
        }
    }

    #[test]
    fn last3_replay_explains_disabled_and_missing_colors() {
        let mut b = Bench::new(388.);
        b.panel.replay = true;
        b.display.emg_colors = false;
        assert!(b.has("녹화 당시 근전도 색 표시가 꺼져 있었어요."));
        b.display.emg_colors = true;
        b.panel.channels.used = [0, 0];
        assert!(b.has("이 녹화에는 사용할 수 있는 근전도 연결이 없어요."));
        assert!(!b.has("Channels…"));
    }

    #[test]
    fn five_states_and_the_last_color_wins() {
        let mut b = Bench::new(388.);
        assert!(b.has("16 channels · R") && !b.has("L %"));
        b.click("Joint Bars");
        assert!(b.display.joint_bars && b.has("관절 속도 0 ~ 800 °/s, 가운데 400"));
        b.panel.channels = Channels::default();
        b.display.emg_colors = true;
        assert!(b.has("이 파일에는 EMG가 없어요.") && !b.has("Channels…"));
        b.click("EMG Colors");
        assert!(b.display.emg_colors, "a file without EMG keeps the saved choice");
        b.display.emg_colors = false;
        b.panel.channels.count = 16;
        assert!(b.has("채널의 근육을 먼저 정해 주세요."));
        b.click("EMG Colors");
        assert_eq!((b.display.emg_colors, b.asked), (true, 1), "the first switch opens the table");
        assert_eq!(b.ctx.data(|d| d.get_temp::<u8>(egui::Id::new(OPEN_CHANNELS))), Some(3));
        b.click("Channels…");
        assert_eq!(b.asked, 2);

        b.color(&SIXTEEN);
        assert!(b.has("EMG 0 ~ 100 % (근육마다 이 파일의 최댓값)") && b.has("R %"));
        b.click("Stretch");
        assert_eq!((b.display.stretch, b.display.emg_colors), (true, false));
        assert!(b.has("Stretch를 켜서 꺼졌어요.") && b.has("관절 속도 0 ~ 800 °/s, 가운데 400"));
        assert!(!b.has("EMG 0 ~ 100 % (근육마다 이 파일의 최댓값)"));
        b.click("EMG Colors");
        assert_eq!((b.display.stretch, b.display.emg_colors), (false, true));
        assert!(b.has("16 channels · R"));
        b.scene.as_mut().unwrap().activity.pending = true;
        b.scene.as_mut().unwrap().activity.strengths = Arc::from([Strength::Missing]);
        assert!(b.has("EMG를 읽고 있어요."));
        b.scene.as_mut().unwrap().activity.pending = false;
        b.scene.as_mut().unwrap().activity.error = Some("장치의 표본 수를 확인할 수 없어요.".into());
        assert!(b.has("장치의 표본 수를 확인할 수 없어요.") && b.has("16 channels · R"), "the reason does not hide what is in use");

        b.scene = None;
        b.error = Some("같은 날 static 파일이 없어요.");
        for text in ["같은 날 static 파일이 없어요.", "관절 막대도 static이 있어야 나옵니다.", "Pick Static…", "몸을 그려야 칠할 수 있어요."] {
            assert!(b.has(text), "{text}");
        }
        assert!(!b.has("Channels…") && !b.has("관절 속도 0 ~ 800 °/s, 가운데 400"));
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
            emg::percent(measured.strongest(&catalog.rows[row], side)).0
        };
        assert_eq!(cell("rectus_femoris_r", 0, 1), "60");
        assert_eq!(cell("rectus_femoris_r", 0, 0), "");
        assert_eq!(cell("vastus_lateralis_r", 0, 1), "—");
        assert_eq!(cell("vastus_lateralis_r", 1, 1), "60", "the group shows its strongest");
        assert_eq!(cell("soleus_l", 0, 0), "0", "zero is a value");
        assert_eq!(cell("tibialis_anterior_r", 0, 1), "100");
        assert_eq!(cell("tibialis_anterior_r", 2, 1), "100");
        assert_eq!(measured.sides, [true; 2]);
        b.panel.channels.used = [1, 3];
        assert!(b.has("4 channels · L R"));
        // One measured side: a narrow panel gives the other column to the names.
        let mut narrow = Bench::new(177.);
        narrow.color(&SIXTEEN);
        assert!(narrow.has("R %") && !narrow.has("L %"));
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
        assert_eq!(measured.places(&catalog.rows[row], 1).unwrap(),
            "Erector spinae, lower back (L4): 62 %\nErector spinae, upper back (T10): —\nErector spinae, neck (C4): no electrode");
        assert_eq!(measured.places(&catalog.rows[row], 0), None);
        assert_eq!(measured.places(&catalog.rows[group], 1), None, "a group stays short");
        assert!(emg::Measured::new(catalog, &Activity::default()).is_none());
    }

    #[test]
    fn a_muscle_on_two_devices_says_so_in_its_own_row() {
        let mut b = Bench::new(388.);
        b.color(&[("soleus_r", f32::NAN), ("rectus_femoris_r", 0.4), ("erector_spinae_lumbar_r", f32::NAN), ("erector_spinae_thoracic_r", 0.3)]);
        let twice = ["soleus_r", "erector_spinae_lumbar_r"].map(str::to_owned);
        b.scene.as_mut().unwrap().activity.twice = Arc::new(twice.into());
        let scene = b.scene.as_ref().unwrap();
        let catalog = &scene.renderer.catalog;
        let measured = emg::Measured::new(catalog, &scene.activity).unwrap();
        let leaf = |id: &str| catalog.leaf(catalog.index(id).unwrap()).unwrap();
        let cell = |row: usize| { let (_, text, about) = measured.cell(&catalog.rows[row], 1); (text, about) };
        let (text, about) = cell(leaf("soleus_r"));
        assert_eq!((text.as_str(), about.contains("Channels…")), ("두 곳", true));
        assert_eq!(cell(catalog.parent(leaf("soleus_r")).unwrap()).0, "—", "the group");
        assert_eq!(cell(leaf("rectus_femoris_r")).0, "40");
        let (text, about) = cell(leaf("erector_spinae_r"));
        assert!(text == "30" && about.contains("(L4): 두 장치에") && about.contains("(T10): 30 %") && about.contains("(C4): no electrode"), "{about}");
        b.panel.search = "Soleus".into();
        assert!(b.has("두 곳"));
        b.inside("two devices");
    }

    #[test]
    fn a_file_still_loading_is_not_a_file_without_emg() {
        let mut b = Bench::new(388.);
        b.panel.channels = Channels { pending: true, ..Default::default() };
        assert!(b.has("EMG를 읽고 있어요.") && !b.has("이 파일에는 EMG가 없어요.") && !b.has("Channels…"));
        b.panel.channels.pending = false;
        assert!(b.has("이 파일에는 EMG가 없어요."));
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
            let start = || { let mut b = Bench::new(width); b.display.joint_bars = true; b };
            let mut states: Vec<(&str, Bench)> = vec![];
            let mut b = start(); b.color(&SIXTEEN);
            for id in ["rectus_femoris_r", "erector_spinae_r"] {
                let scene = b.scene.as_ref().unwrap();
                let pick = scene.renderer.catalog.structure_pick(scene.renderer.catalog.index(id).unwrap()).unwrap();
                b.panel.reveal(&scene.renderer.catalog, pick);
            }
            b.panel.pick = None;
            states.push(("on", b));
            let mut b = start(); b.color(&SIXTEEN);
            b.scene.as_mut().unwrap().activity = { let mut rows = SIXTEEN; rows[0].1 = f32::NAN; rows[6].1 = f32::NAN; activity(&b.scene.as_ref().unwrap().renderer.model, &rows) };
            let scene = b.scene.as_ref().unwrap();
            let pick = scene.renderer.catalog.structure_pick(scene.renderer.catalog.index("vastus_lateralis_r").unwrap()).unwrap();
            b.panel.reveal(&scene.renderer.catalog, pick); b.panel.pick = None;
            states.push(("gap", b));
            let mut b = start(); b.color(&SIXTEEN);
            let mut activity = { let mut rows = SIXTEEN; rows[6].1 = f32::NAN; activity(&b.scene.as_ref().unwrap().renderer.model, &rows) };
            activity.twice = Arc::new(["vastus_lateralis_r".to_owned()].into());
            activity.error = Some("두 장치에 함께 연결돼 색을 못 정해요: Vastus lateralis R. Channels…에서 한쪽을 지워 주세요.".into());
            let scene = b.scene.as_mut().unwrap();
            scene.activity = activity;
            let pick = scene.renderer.catalog.structure_pick(scene.renderer.catalog.index("vastus_lateralis_r").unwrap()).unwrap();
            b.panel.reveal(&scene.renderer.catalog, pick); b.panel.pick = None;
            states.push(("two_devices", b));
            let mut b = Bench::new(width); b.panel.channels.used = [0, 16]; states.push(("off", b));
            let mut b = start(); b.panel.channels = Channels::default(); states.push(("no_emg", b));
            let mut b = start(); b.panel.channels.used = [0; 2]; states.push(("no_muscles", b));
            let mut b = start(); b.scene = None; b.error = Some("같은 날 static 파일이 없어요."); states.push(("no_static", b));
            let mut b = start(); b.color(&SIXTEEN); b.click("Stretch"); states.push(("stretch", b));
            for (name, mut b) in states {
                b.ctx.set_pixels_per_point(scale);
                b.ctx.set_fonts(egui::FontDefinitions::default());
                b.frame(vec![]);
                crate::ui::theme::install_fonts(&b.ctx);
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
