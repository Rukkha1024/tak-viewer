use super::*;
use crate::model::activity::ChannelSignature;

#[test]
fn review2_same_name_personal_row_wins_across_devices() {
    let mut b=Bench::new();
    let small=with_channels("Box",8);
    let big=signature("Box");
    b.devices=vec![small.clone(),big.clone()];
    b.bindings.save(small.clone(),Some("AA"),v1_assignment("l")).unwrap();
    b.bindings.save(big.clone(),None,v1_assignment("r")).unwrap();
    b.arrive();
    assert!(b.says("Box device · 16 channels"));
    b.press("Everyone");
    b.press("L");
    assert_eq!(b.ids(None),one("soleus_l"));
    // Both rows stay, the muscle has no value, and both tables of this person say so.
    assert_eq!(b.bindings.twice([&small,&big].into_iter(),Some("AA")).into_iter().collect::<Vec<_>>(),["soleus_l"]);
    assert!(b.says("For AA, Soleus L is on two devices and has no color. Clear one of the two."));
    b.press("This person");
    assert!(b.says("Soleus L is on two devices and has no color.") && b.says("on two devices"));
    b.put_focus(0);
    b.key(Key::Delete);
    b.key(Key::Enter);
    assert!(!b.says("on two devices"));
    assert_eq!(b.ids(None),one("soleus_l"));
}

#[test]
fn review2_press_during_file_switch() {
    let mut b=Bench::new();
    b.bindings.save(signature("Box"),None,v1_assignment("r")).unwrap();
    b.arrive();
    let p=b.at("L",0);
    let button=|pressed| Event::PointerButton {pos:p,button:egui::PointerButton::Primary,pressed,modifiers:Modifiers::NONE};
    b.frame(vec![Event::PointerMoved(p)]);
    b.frame(vec![button(true)]);
    b.file=2;
    b.person=Some("BB".into());
    b.frame(vec![button(false)]);
    b.frame(vec![]);
    assert_eq!(b.ids(Some("BB")),one("soleus_r"),"release moved the first person's click to a different file");
}

#[test]
fn review2_loading_no_data_then_switch() {
    let mut b=Bench::new();
    b.bindings.save(signature("Box"),None,v1_assignment("r")).unwrap();
    b.arrive();
    b.put_focus(0);
    b.write("tib");
    b.devices.clear();
    b.open(2,None);
    b.frame(vec![press(Key::Enter)]);
    b.devices=vec![signature("Box")];
    b.open(2,Some("BB"));
    b.key(Key::Enter);
    assert_eq!(b.ids(Some("BB")),one("soleus_r"));
    assert_eq!(b.ids(Some("AA")),one("soleus_r"));
}

#[test]
fn review2_equal_then_different_and_back() {
    let mut b=Bench::new();
    let s=signature("Box");
    b.bindings.save(s.clone(),None,v1_assignment("r")).unwrap();
    b.arrive();
    b.press("L");
    b.press("Everyone");
    b.press("L");
    b.bindings=ron::from_str(&ron::to_string(&b.bindings).unwrap()).unwrap();
    b.press("R");
    assert_eq!(b.ids(Some("AA")),one("soleus_l"));
    assert_eq!(b.ids(Some("BB")),one("soleus_r"));
    b.press("This person");
    b.press("R");
    assert_eq!(b.bindings.own(&s,"AA"),None);
    b.press("Everyone");
    b.press("L");
    assert_eq!(b.ids(Some("AA")),one("soleus_l"));
    b.open(4,None);
    assert_eq!(b.owner(),None);
    b.press("R");
    assert_eq!(b.ids(None),one("soleus_l"));
}

#[test]
fn review2_undo_reset_while_anonymous() {
    let mut b=Bench::new();
    b.bindings.save(signature("Box"),None,v1_assignment("r")).unwrap();
    b.arrive();
    b.press("Everyone");
    let before=b.bindings.clone();
    b.press("Reset for everyone");
    b.open(2,None);
    b.bindings=before;
    b.frame(vec![]);
    println!("after restoring reset rows, anonymous owner {:?}",b.owner());
    b.press("L");
    assert_eq!(b.ids(None),one("soleus_r"),"without choosing Everyone");
}


/// Every button of the table, pressed under one key and released under another.
#[test]
fn a_press_ends_where_it_began() {
    type Change = (&'static str, fn(&mut Bench));
    let changes: [Change; 4] = [
        ("another file of the same person", |b| b.file = 2),
        ("another person", |b| { b.file = 2; b.person = Some("BB".into()); }),
        ("a file without a person code", |b| { b.file = 2; b.person = None; }),
        ("other channels", |b| b.devices[0].channels.swap(0, 1)),
    ];
    // With what the table shows before: own rows, or everyone's by choice.
    for (everyone, text, nth) in [(false, "L", 0), (false, "R", 0), (false, "L", 1), (false, "R", 1), (false, "Everyone", 0),
        (false, "Back to everyone's table", 0), (true, "L", 0), (true, "L", 1), (true, "This person", 0), (true, "Reset for everyone", 0)] {
        for (what, change) in &changes {
            let mut b = Bench::named();
            let mut swapped = signature("Box");
            swapped.channels.swap(0, 1);
            for device in [signature("Box"), swapped] {
                b.bindings.save(device.clone(), None, v1_assignment("r")).unwrap();
                for (who, side) in [("AA", "tibialis_anterior_l"), ("BB", "tibialis_anterior_r")] {
                    b.bindings.save(device.clone(), Some(who), vec![Assignment { channel: 0, structure_id: side.into() }]).unwrap();
                }
            }
            b.arrive();
            if everyone { b.press("Everyone"); }
            let at = b.at(text, nth);
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let before = (b.bindings.clone(), b.names.clone());
            b.frame(vec![Event::PointerMoved(at)]);
            b.frame(vec![button(true)]);
            change(&mut b);
            b.frame(vec![button(false)]);
            b.frame(vec![]);
            assert_eq!((&b.bindings, &b.names), (&before.0, &before.1), "{text} {nth}, then {what}");
            assert_eq!(b.owner(), b.person.as_ref().map(|_| Owner::Person), "{text} {nth}, then {what}");
            // Press and release in the first picture of the other file were meant for the last one.
            let mut b2 = Bench::named();
            b2.bindings = before.0.clone();
            b2.arrive();
            if everyone { b2.press("Everyone"); }
            let at = b2.at(text, nth);
            let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            b2.frame(vec![Event::PointerMoved(at)]);
            change(&mut b2);
            b2.frame(vec![button(true), button(false)]);
            b2.frame(vec![]);
            assert_eq!(b2.bindings, before.0, "{text} {nth} in the first picture after {what}");
        }
    }
}

#[test]
fn a_scope_that_changes_under_the_mouse_takes_no_press() {
    let mut b = Bench::new();
    b.open(1, Some("AA"));
    let table = v1_assignment("r");
    for text in ["L", "Everyone"] {
        b.bindings = Bindings::default();
        b.open(b.file + 1, Some("AA"));
        assert_eq!(b.owner(), Some(Owner::Everyone));
        let at = b.at(text, 0);
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        b.frame(vec![Event::PointerMoved(at), button(true)]);
        // Redo brings back the table that somebody made before.
        b.bindings.save(signature("Box"), None, table.clone()).unwrap();
        b.frame(vec![button(false)]);
        b.frame(vec![]);
        assert_eq!((b.owner(), b.ids(None), b.bindings.people(&signature("Box")).count()), (Some(Owner::Person), one("soleus_r"), 0), "{text}");
    }
}

/// A name begun for one file is not finished in another, and its last letters are no hotkeys there.
#[test]
fn a_begun_text_ends_with_its_file() {
    for short_name in [false, true] {
        let mut b = Bench::new();
        b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
        b.arrive();
        let field = if short_name { name_field(&b.ctx, 0) } else { muscle_field(&b.ctx, 0) };
        b.ctx.memory_mut(|m| m.request_focus(field));
        b.frame(vec![]);
        b.write("tib ant");
        let before = (b.bindings.clone(), b.names.clone());
        b.file = 2;
        b.person = Some("BB".into());
        b.frame(vec![press(Key::Enter)]);
        b.write("gas");
        b.key(Key::Enter);
        b.write("sol");
        assert_eq!((&b.bindings, &b.names), (&before.0, &before.1), "short name {short_name}");
        assert!(crate::ui::key_focus::text_input_focused(&b.ctx), "hotkeys stay off");
        assert!(b.says("Another table came on screen. Click a row to go on.") && !b.says("tib ant"));
        assert!(!b.ctx.memory(|m| m.any_popup_open()), "the list went with its field");
        let row = b.at("Soleus", 0);
        b.click(row);
        assert!(!b.says("Another table came on screen."));
        b.write("tib ant");
        b.key(Key::Enter);
        assert_eq!((b.ids(Some("BB")), b.ids(Some("AA"))), (one("tibialis_anterior_r"), one("soleus_r")));
        // Esc ends it too, and so does a file without devices.
        b.put_focus(1);
        b.write("va");
        b.devices.clear();
        b.open(3, None);
        assert!(crate::ui::key_focus::text_input_focused(&b.ctx));
        b.key(Key::Escape);
        assert_eq!(b.ctx.memory(|m| m.focused()), None);
    }
}

/// Undo in a file without a person code can empty the table and bring it back. Neither opens the lock.
#[test]
fn undo_and_redo_never_open_the_lock() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    let table = b.bindings.clone();
    b.open(1, None);
    for bindings in [Bindings::default(), table.clone(), Bindings::default(), table.clone()] {
        b.bindings = bindings.clone();
        b.frame(vec![]);
        assert_eq!(b.owner(), None);
        b.press("L");
        assert_eq!(b.bindings, bindings);
    }
    // The first table of this very file goes back and forth with its own steps, but an older one is not its own.
    let mut b = Bench::new();
    b.open(1, None);
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    let mine = b.bindings.clone();
    for bindings in [Bindings::default(), mine] {
        b.bindings = bindings;
        b.frame(vec![]);
        assert_eq!(b.owner(), Some(Owner::Everyone));
    }
    b.bindings = Bindings::default();
    b.bindings.save(signature("Box"), None, vec![Assignment { channel: 3, structure_id: "gluteus_maximus_l".into() }]).unwrap();
    b.frame(vec![]);
    assert_eq!(b.owner(), None);
}

// One person's change must never reach another one unseen.

fn v1_assignment(side: &str) -> Vec<Assignment> {
    vec![Assignment { channel: 0, structure_id: format!("soleus_{side}") }]
}

#[test]
fn v1_reset_then_edit_personal() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.bindings.save(signature("Box"), Some("BB"), v1_assignment("l")).unwrap();
    b.arrive();
    b.press("Everyone");
    assert!(b.says("1 person keeps rows of their own: BB."));
    b.press("Reset for everyone");
    assert_eq!(b.ids(None), vec![]);
    b.person = Some("BB".into());
    assert!(b.says("A change is only for BB."));
    let right = b.at("R", 0);
    b.click(right);
    assert_eq!((b.ids(Some("BB")), b.ids(Some("CC"))), (vec![(0, "soleus_r".to_string())], vec![]));
}

#[test]
fn v1_first_person_returns() {
    let mut b = Bench::new();
    b.arrive();
    let right = b.at("R", 0);
    b.click(right);
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.person = Some("BB".into());
    b.arrive();
    assert_eq!(b.ids(Some("BB")), vec![(0, "soleus_r".to_string())]);
    b.person = Some("AA".into());
    b.arrive();
    let left = b.at("L", 0);
    b.click(left);
    assert_eq!(b.ids(Some("AA")), vec![(0, "soleus_l".to_string())]);
    assert_eq!(b.ids(Some("BB")), vec![(0, "soleus_r".to_string())]);
}

#[test]
fn v1_alias_does_not_fork_table() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.arrive();
    let name = name_field(&b.ctx, 0);
    b.ctx.memory_mut(|m| m.request_focus(name));
    b.frame(vec![]);
    b.write("SOL");
    b.key(Key::Enter);
    assert_eq!(b.names["Box"][&0], "SOL");
    b.bindings.save(signature("Box"), None, v1_assignment("l")).unwrap();
    assert_eq!(b.ids(Some("AA")), b.ids(None), "alias alone froze the old side");
}

#[test]
fn v1_device_change_discards_half_row() {
    let mut b = Bench::new();
    b.arrive();
    b.write("sol");
    b.key(Key::Enter);
    assert!(b.says("1 channel needs a side"));
    b.devices[0].channels.swap(0, 1);
    let out = b.frame(vec![]);
    assert!(!words(&out).iter().any(|t| t.contains("1 channel needs a side")), "draft appeared after channel order changed");
}

#[test]
fn v1_untouched_different_person_keeps_default() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.arrive();
    b.person = Some("BB".into());
    b.arrive();
    let left = b.at("L", 0);
    b.click(left);
    assert_eq!(b.ids(Some("AA")), vec![(0, "soleus_r".to_string())]);
    assert_eq!(b.ids(Some("BB")), vec![(0, "soleus_l".to_string())]);
}

/// An example with 16 electrodes: short name, what is typed, what it must become.
const SAMPLE: [(&str, &str, &str); 16] = [
    ("TA", "tib", "tibialis_anterior"), ("EHL", "ext hal", "extensor_hallucis_longus"),
    ("MG", "gas", "gastrocnemius_medial"), ("SOL", "sole", "soleus"), ("PL", "fib", "fibularis_longus"),
    ("RF", "rec", "rectus_femoris"), ("VL", "vas", "vastus_lateralis"), ("ST", "semit", "semitendinosus"),
    ("RA", "rec", "rectus_abdominis"), ("EO", "ext ob", "external_oblique"), ("IO", "int ob", "internal_oblique"),
    ("SCM", "ster", "sternocleidomastoid"), ("GM", "glu", "gluteus_maximus"), ("ESC", "ere n", "erector_spinae_cervical"),
    ("EST", "ere up", "erector_spinae_thoracic"), ("ESL", "ere", "erector_spinae_lumbar"),
];

struct Bench {
    ctx: egui::Context,
    names: ChannelNames,
    bindings: Bindings,
    person: Option<String>,
    file: usize,
    /// Of the file on screen.
    devices: Vec<DeviceSignature>,
}

#[test]
fn last3_link_reopen() {
    let mut b = Bench::new();
    b.devices = vec![with_channels("Box", 8), signature("Box")];
    b.arrive();
    assert_eq!(b.rows(), 16);
    b.press("Box device · 16 channels");
    b.press("Box device · 8 channels");
    assert_eq!(b.rows(), 8);
    for _ in 0..4 {
        let _ = b.ctx.run(Default::default(), |_| {});
    }
    b.arrive();
    assert_eq!(b.rows(), 8);
    b.open(2, Some("BB"));
    b.arrive();
    assert_eq!(b.rows(), 16);
    b.open(1, Some("AA"));
    b.arrive();
    assert_eq!(b.rows(), 8);
    b.devices = vec![signature("Box")];
    b.arrive();
    assert_eq!(b.rows(), 16);
    b.devices.push(with_channels("Box", 8));
    b.arrive();
    assert_eq!(b.rows(), 8);
}

#[test]
fn last3_keyboard() {
    let mut b = Bench::new();
    b.arrive();
    b.write("sol");
    b.key(Key::Tab);
    b.key(Key::Enter);
    assert!(b.ids(None).is_empty() && b.says("1 channel needs a side"));
    b.put_focus(1);
    b.write("tib ant");
    b.open(2, Some("BB"));
    b.key(Key::Enter);
    b.key(Key::Tab);
    b.key(Key::Space);
    assert!(b.ids(Some("BB")).iter().all(|(ch, _)| *ch == 0));
}

#[test]
fn last3_undo_header() {
    for side in ["R", "L"] {
        let mut b = Bench::new();
        b.arrive();
        b.put_focus(1);
        b.write("sol");
        b.key(Key::Enter);
        b.write("tib ant");
        b.key(Key::Enter);
        b.press("R");
        let p = b.at("L", 2);
        b.click(p);
        let before = b.bindings.clone();
        b.press(side);
        b.bindings = before;
        b.frame(vec![]);
        b.put_focus(0);
        b.write("rec fem");
        b.key(Key::Enter);
        assert!(!b.ids(None).iter().any(|(ch, _)| *ch == 0));
    }
}

#[test]
fn last3_restore_default() {
    let mut b = Bench::new();
    b.arrive();
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.open(2, Some("BB"));
    b.press("L");
    let at = b.at("L", 2);
    b.click(at);
    b.press("Back to everyone's table");
    assert_eq!(b.ids(Some("BB")), one("soleus_r"));
    b.put_focus(1);
    b.write("tib ant");
    b.key(Key::Enter);
    assert!(b.ids(Some("BB")).contains(&(1, "tibialis_anterior_r".into())));
}

#[test]
fn last3_extra_identical() {
    let mut b = Bench::new();
    let sig = signature("Box");
    b.devices = vec![sig.clone(), sig.clone()];
    b.bindings.save(sig.clone(), None, v1_assignment("r")).unwrap();
    b.arrive();
    let warned = b.says("Clear one of the two");
    assert!(!warned && b.says("share one table"));
    b.press("Box device");
    assert!(rects(&b.frame(vec![]), "Box device").len() <= 2);
    b.key(Key::Escape);
    b.put_focus(0);
    b.key(Key::Delete);
    b.key(Key::Enter);
    let after = b.ids(Some("AA"));
    assert!(after.is_empty());
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.press("R");
    assert!(b.says("share one table"));
}

#[test]
fn last3_extra_follow() {
    for side in ["R", "L"] {
        let mut b = Bench::new();
        let sig = signature("Box");
        b.bindings
            .save(
                sig.clone(),
                None,
                vec![
                    Assignment { channel: 1, structure_id: "soleus_l".into() },
                    Assignment { channel: 2, structure_id: "tibialis_anterior_r".into() },
                ],
            )
            .unwrap();
        b.arrive();
        b.press(side);
        b.press("Back to everyone's table");
        assert_eq!(b.ids(Some("AA")), b.ids(None));
        assert!(b.says("All rows follow everyone's table."));
        for _ in 0..4 {
            let _ = b.ctx.run(Default::default(), |_| {});
        }
        b.arrive();
        b.put_focus(0);
        b.write("rec fem");
        b.key(Key::Enter);
        let x = b.ids(Some("AA"));
        assert!(!x.iter().any(|(ch, _)| *ch == 0));
    }
}

#[test]
fn last3_extra_keyboard() {
    let mut outcomes = vec![];
    for count in 1..=6 {
        let mut b = Bench::new();
        b.arrive();
        b.write("sol");
        for _ in 0..count {
            b.key(Key::Tab);
        }
        b.key(Key::Space);
        outcomes.push(b.ids(None));
    }
    assert!(outcomes.contains(&one("soleus_l")) && outcomes.contains(&one("soleus_r")));
}

fn signature(name: &str) -> DeviceSignature {
    with_channels(name, 16)
}

fn with_channels(name: &str, count: usize) -> DeviceSignature {
    let channels = (0..count).map(|i| ChannelSignature { name: format!("AnalogChannel{i}"), kind: "Analog".into(), dim: 16,
        slots: 10, rate_millihz: 1_000_000 }).collect();
    DeviceSignature { name: name.into(), channels }
}

impl Bench {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.style_mut(|s| s.animation_time = 0.0);
        theme::install_fonts(&ctx);
        theme::apply(&ctx);
        Bench { ctx, names: Default::default(), bindings: Default::default(), person: Some("AA".into()), file: 1, devices: vec![signature("Box")] }
    }

    fn named() -> Self {
        let mut b = Self::new();
        b.names.insert("Box".into(), SAMPLE.iter().enumerate().map(|(i, l)| (i, l.0.to_owned())).collect());
        b
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(620.0, 700.0));
        let raw = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
        let ctx = self.ctx.clone();
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.set_max_width(WIDTH - 8.0);
                let devices = self.devices.iter().map(|d| Device { title: d.name.clone(), caption: format!("{} device", d.name),
                    channels: d.channels.len(), signature: Some(Arc::new(d.clone())) }).collect();
                show(ui, Table { devices, file: self.file, person: self.person.clone(), names: &mut self.names, bindings: &mut self.bindings });
            });
        })
    }

    /// As after the link in the panel.
    fn arrive(&mut self) {
        self.ctx.data_mut(|d| d.insert_temp(Id::new(crate::anatomy::panel::OPEN_CHANNELS), 3_u8));
        for _ in 0..4 { self.frame(vec![]); }
    }

    fn key(&mut self, key: Key) {
        self.frame(vec![press(key)]);
        self.frame(vec![Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE }]);
    }

    fn write(&mut self, text: &str) {
        for letter in text.chars() { self.frame(vec![Event::Text(letter.into())]); }
    }

    fn at(&mut self, text: &str, nth: usize) -> egui::Pos2 {
        let out = self.frame(vec![]);
        rects(&out, text)[nth].center()
    }

    fn click(&mut self, at: egui::Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        for events in [vec![Event::PointerMoved(at)], vec![button(true)], vec![button(false)], vec![]] { self.frame(events); }
    }

    fn press(&mut self, text: &str) {
        let at = self.at(text, 0);
        self.click(at);
    }

    fn open(&mut self, file: usize, person: Option<&str>) {
        self.file = file;
        self.person = person.map(str::to_owned);
        self.frame(vec![]);
    }

    fn owner(&self) -> Option<Owner> { self.ctx.data(|d| d.get_temp::<Editor>(editor_id())).unwrap().at.unwrap().0.owner }

    fn rows(&mut self) -> usize {
        let out = self.frame(vec![]);
        (0..32).filter(|n| rects(&out, &n.to_string()).len() == 1).count()
    }

    fn focus(&self) -> Option<usize> {
        let id = self.ctx.memory(|m| m.focused())?;
        (0..16).find(|&ch| muscle_field(&self.ctx, ch) == id)
    }

    fn put_focus(&mut self, ch: usize) {
        let id = muscle_field(&self.ctx, ch);
        self.ctx.memory_mut(|m| m.request_focus(id));
        self.frame(vec![]);
    }

    fn ids(&self, person: Option<&str>) -> Vec<(usize, String)> {
        self.bindings.get(&signature("Box"), person).iter().map(|a| (a.channel, a.structure_id.clone())).collect()
    }

    fn says(&mut self, text: &str) -> bool {
        let out = self.frame(vec![]);
        words(&out).iter().any(|t| t.contains(text))
    }
}

fn press(key: Key) -> Event {
    Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }
}

fn texts(out: &egui::FullOutput) -> Vec<(String, Rect)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, Rect)>) {
        match shape {
            egui::Shape::Text(t) => found.push((t.galley.text().to_owned(), t.galley.rect.translate(t.pos.to_vec2()))),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, found)),
            _ => {}
        }
    }
    let mut found = vec![];
    out.shapes.iter().for_each(|s| walk(&s.shape, &mut found));
    found
}

fn words(out: &egui::FullOutput) -> Vec<String> { texts(out).into_iter().map(|t| t.0).collect() }
fn rects(out: &egui::FullOutput, text: &str) -> Vec<Rect> { texts(out).into_iter().filter(|t| t.0 == text).map(|t| t.1).collect() }

#[test]
fn the_three_back_muscles_and_no_short_name_finds_one() {
    let names = |text: &str| search::find(text).iter().map(|m| m.id).collect::<Vec<_>>();
    assert_eq!(names("erector"), ["erector_spinae_lumbar", "erector_spinae_thoracic", "erector_spinae_cervical"]);
    for (text, id) in [("erector lower back", "lumbar"), ("ere upper", "thoracic"), ("ere neck", "cervical"),
        ("lumbar", "lumbar"), ("thoracic", "thoracic"), ("cervical", "cervical"),
        ("L4", "lumbar"), ("t10", "thoracic"), ("c4", "cervical")] {
        assert_eq!(names(text), [format!("erector_spinae_{id}")], "{text}");
    }
    for text in ["esc", "est", "esl", "ES", "TA", "EHL", "RF", "VL", "MG", "GM", "SCM", "xyz"] {
        assert!(names(text).is_empty(), "{text}: {:?}", names(text));
    }
    assert_eq!(names("peroneus lo"), ["fibularis_longus"]);
    assert_eq!(search::find("").len(), targets::ALL.len());
}

#[test]
fn sixteen_channels_by_keyboard() {
    let mut b = Bench::named();
    b.arrive();
    assert_eq!(b.focus(), Some(0), "ready to type after the link");
    let all = b.at("R", 0);
    b.click(all);
    b.put_focus(0);
    let mut keys = 0;
    for (ch, (_, typed, _)) in SAMPLE.iter().enumerate() {
        assert_eq!(b.focus(), Some(ch));
        b.write(typed);
        b.key(Key::Enter);
        keys += typed.len() + 1;
    }
    let wanted: Vec<_> = SAMPLE.iter().enumerate().map(|(i, l)| (i, format!("{}_r", l.2))).collect();
    assert_eq!(b.ids(None), wanted);
    assert_eq!(b.ids(Some("BB")), wanted, "the first table is everyone's, row by row");
    assert_eq!(b.bindings.0.len(), 1);
    assert!(keys <= 90, "{keys} keys");
    assert!(b.says("Saved for every file from this device."));
    assert_eq!(b.focus(), None);
}

#[test]
fn a_fast_typist_loses_no_letter() {
    let mut b = Bench::new();
    b.arrive();
    b.frame(vec![Event::Text("ti".into()), Event::Text("b".into()), press(Key::Enter), Event::Text("gas".into()),
        press(Key::Enter), Event::Text("so".into())]);
    b.write("l");
    b.key(Key::Enter);
    assert_eq!(b.focus(), Some(3));
    // Without a side nothing is saved, and the table says so.
    assert!(b.ids(None).is_empty());
    assert!(b.says("3 channels need a side. Press L or R."));
    let left = b.at("L", 0);
    b.click(left);
    assert_eq!(b.ids(None).iter().map(|r| r.1.as_str()).collect::<Vec<_>>(), ["tibialis_anterior_l", "gastrocnemius_medial_l", "soleus_l"]);
}

#[test]
fn a_short_name_never_decides_a_muscle() {
    let mut b = Bench::named();
    b.arrive();
    b.click(egui::pos2(5.0, 690.0));
    assert!(b.ids(None).is_empty(), "short names alone set nothing");
    for (ch, (short, _, _)) in SAMPLE.iter().enumerate() {
        for typed in [short.to_string(), short.to_lowercase()] {
            b.put_focus(ch);
            b.write(&typed);
            b.key(Key::Enter);
            assert_eq!(b.focus(), Some(ch), "{typed}: Enter stays, nothing was chosen");
            b.key(Key::Tab);
            assert!(b.says("Type a muscle name, then press Enter."), "{typed}: no muscle");
            assert!(b.bindings.0.is_empty(), "{typed}");
        }
    }
    b.put_focus(13);
    b.write("esc");
    assert!(b.says("Not found. Type a name like tibialis."));
    b.key(Key::Escape);
    // The Down key is a choice of the person, also after the short name.
    b.put_focus(3);
    b.write("sol");
    assert!(b.says("Press the Down key to choose."));
    b.key(Key::ArrowDown);
    b.key(Key::Enter);
    assert!(b.says("1 channel needs a side. Press L or R."));
}

#[test]
fn half_typed_names_and_escape_change_nothing() {
    let mut b = Bench::new();
    b.person = None;
    b.bindings.save(signature("Box"), None, vec![Assignment { channel: 0, structure_id: "soleus_r".into() }]).unwrap();
    let before = b.bindings.clone();
    b.press("Everyone");
    b.put_focus(0);
    b.write("tib");
    assert!(b.says("Tibialis anterior"));
    b.key(Key::Escape);
    assert_eq!((b.focus(), &b.bindings), (None, &before));
    b.put_focus(0);
    b.write("esc");
    assert!(b.says("Not found. Type a name like tibialis."), "also in a row with a muscle");
    b.key(Key::Escape);
    b.put_focus(0);
    b.write("tib");
    b.click(egui::pos2(600.0, 690.0));
    assert_eq!(b.bindings, before, "a click elsewhere is no choice");
    assert!(b.says("Soleus"));
    // The whole name is one.
    b.put_focus(0);
    b.write("tibialis ANTERIOR");
    b.click(egui::pos2(600.0, 690.0));
    assert_eq!(b.ids(None), [(0, "tibialis_anterior_r".to_owned())]);
    // Tab takes the marked line and goes to the L button.
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Tab);
    assert_eq!(b.ids(None), [(0, "soleus_r".to_owned())]);
    // Every line of the list lies inside it, also the words for nothing found.
    for typed in ["xyz", "s", "erector"] {
        b.put_focus(0);
        b.write(typed);
        let out = b.frame(vec![]);
        let list = muscle_field(&b.ctx, 0).with("list");
        let list = b.ctx.memory(|m| m.area_rect(list)).unwrap();
        let inside: Vec<_> = texts(&out).into_iter().filter(|(_, r)| list.contains(r.left_center())).collect();
        assert!(!inside.is_empty() && inside.iter().all(|(_, r)| r.right() <= list.right()), "{typed}: {inside:?}");
        b.key(Key::Escape);
    }
    // An emptied field clears the row and the device's table with it.
    b.put_focus(0);
    b.key(Key::Delete);
    b.key(Key::Enter);
    assert!(b.bindings.0.is_empty());
    assert_eq!(b.focus(), Some(1));
}

#[test]
fn the_mouse_opens_the_whole_list_and_a_used_muscle_cannot_be_taken_twice() {
    let mut b = Bench::new();
    b.arrive();
    let all = b.at("R", 0);
    b.click(all);
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.write("sol");
    assert!(b.says("on channel 0"));
    b.key(Key::Enter);
    assert_eq!((b.focus(), b.ids(None).len()), (Some(1), 1));
    b.key(Key::Escape);
    let field = b.at("No muscle", 0);
    b.click(field);
    let line = b.at("Vastus lateralis", 0);
    b.click(line);
    assert_eq!(b.ids(None), [(0, "soleus_r".to_owned()), (1, "vastus_lateralis_r".to_owned())]);
    // The other leg: its row's L, then every row below follows it.
    let out = b.frame(vec![]);
    let l = rects(&out, "L")[3].center();
    b.click(l);
    b.put_focus(2);
    b.write("sol");
    b.key(Key::Enter);
    b.write("vas");
    b.key(Key::Enter);
    assert_eq!(b.ids(None)[2..], [(2, "soleus_l".to_owned()), (3, "vastus_lateralis_l".to_owned())]);
    // Both sides are used: one side for all is not possible, and neither is the other side of a row.
    let before = b.bindings.clone();
    let out = b.frame(vec![]);
    let r = rects(&out, "R");
    b.click(r[0].center());
    b.click(r[3].center());
    assert_eq!(b.bindings, before);
}

fn one(id: &str) -> Vec<(usize, String)> { vec![(0, id.to_owned())] }

#[test]
fn the_choice_at_the_top_says_whose_table_it_is() {
    let mut b = Bench::new();
    b.arrive();
    assert_eq!(b.owner(), Some(Owner::Everyone), "the first table is everyone's");
    assert!(b.says("A change is for everyone, in every file from this device."));
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    assert!(b.says("Saved for every file from this device."));
    // Still the first table, in another file of the same person and after Settings was closed for a while.
    b.open(2, Some("AA"));
    assert_eq!(b.owner(), Some(Owner::Everyone));
    for _ in 0..5 { b.ctx.run(Default::default(), |_| {}).shapes.clear(); }
    b.frame(vec![]);
    assert_eq!(b.owner(), Some(Owner::Everyone));

    b.open(3, Some("BB"));
    assert_eq!(b.owner(), Some(Owner::Person));
    assert!(b.says("A change is only for BB. Short names are for everyone.") && b.says("All rows follow everyone's table."));
    b.press("L");
    assert_eq!((b.ids(Some("AA")), b.ids(Some("BB")), b.ids(None)), (one("soleus_r"), one("soleus_l"), one("soleus_r")));
    assert!(b.says("1 row is only for BB, with a blue number. The others follow everyone's table."));
    // The choice shows the other table, and a change goes to what is shown.
    b.press("Everyone");
    assert!(b.says("A change is for everyone. 1 person keeps rows of their own: BB."));
    b.put_focus(1);
    b.write("tib ant");
    b.key(Key::Enter);
    assert_eq!(b.ids(Some("BB")), [(0, "soleus_l".to_owned()), (1, "tibialis_anterior_r".to_owned())]);
    assert_eq!(b.ids(Some("AA")), [(0, "soleus_r".to_owned()), (1, "tibialis_anterior_r".to_owned())]);

    // Everyone was chosen for that file only. Also the person who set it up starts with their own table now.
    b.open(1, Some("AA"));
    assert_eq!(b.owner(), Some(Owner::Person));
    b.press("Everyone");
    b.open(2, Some("AA"));
    assert_eq!(b.owner(), Some(Owner::Person), "every file starts there");
    b.press("Everyone");
    for _ in 0..5 { b.ctx.run(Default::default(), |_| {}).shapes.clear(); }
    b.frame(vec![]);
    assert_eq!(b.owner(), Some(Owner::Person), "and Settings opened again");
    b.open(3, Some("BB"));
    b.press("Back to everyone's table");
    assert_eq!((b.ids(Some("BB")), b.bindings.people(&signature("Box")).count()), (b.ids(None), 0));
}

#[test]
fn another_persons_file_ends_the_first_table_also_with_settings_closed() {
    let mut b = Bench::new();
    b.arrive();
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    let devices = [("Box".to_owned(), Arc::new(signature("Box")))];
    file_shown(&b.ctx, &devices, 2, Some("BB"));
    file_shown(&b.ctx, &devices, 1, Some("AA"));
    for _ in 0..3 { b.ctx.run(Default::default(), |_| {}).shapes.clear(); }
    b.frame(vec![]);
    assert_eq!(b.owner(), Some(Owner::Person));
}

#[test]
fn a_cleared_row_is_only_that_persons() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.arrive();
    b.put_focus(0);
    b.key(Key::Delete);
    b.key(Key::Enter);
    assert_eq!((b.ids(Some("AA")), b.ids(None)), (vec![], one("soleus_r")));
    assert!(b.says("1 row is only for AA"));
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.press("R");
    assert_eq!(b.bindings.people(&signature("Box")).count(), 0, "as everyone's again");
}

/// Without a code nobody can be told apart: everyone's table shows, and changes only after the choice.
#[test]
fn a_file_without_a_person_code_changes_nothing_by_itself() {
    let mut b = Bench::new();
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.open(1, None);
    assert_eq!(b.owner(), None);
    assert!(b.says("Press Everyone to change the table.") && b.says("Soleus"));
    let before = b.bindings.clone();
    for text in ["L", "This person", "Soleus"] { b.press(text); }
    b.frame(vec![Event::Text("tib".into()), press(Key::Enter)]);
    assert_eq!((b.owner(), &b.bindings), (None, &before));
    b.press("Everyone");
    b.press("L");
    assert_eq!(b.ids(None), one("soleus_l"));
    // Two such files may be two people, so the first table ends with the first of them.
    let mut b = Bench::new();
    b.open(1, None);
    assert_eq!(b.owner(), Some(Owner::Everyone));
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.write("tib ant");
    b.press("L");
    b.open(2, None);
    assert_eq!(b.owner(), None);
}

#[test]
fn unfinished_rows_stay_with_their_person_and_table() {
    let mut b = Bench::new();
    b.arrive();
    b.write("sol");
    b.key(Key::Enter);
    let open = "1 channel needs a side";
    assert!(b.says(open));
    b.press("This person");
    assert!(!b.says(open), "it was begun for everyone");
    b.open(2, Some("BB"));
    assert!(!b.says(open));
    b.press("R");
    assert!(b.bindings.0.is_empty());
    b.open(1, Some("AA"));
    assert!(b.says(open));
}

#[test]
fn two_devices_with_one_name_are_two_tables() {
    let mut b = Bench::new();
    b.devices = vec![with_channels("Box", 8), signature("Box")];
    b.arrive();
    assert!(b.says("Box device · 16 channels"), "the largest first");
    assert_eq!(b.rows(), 16);
    b.press("R");
    b.put_focus(0);
    b.write("sol");
    b.key(Key::Enter);
    b.press("Box device · 16 channels");
    b.press("Box device · 8 channels");
    assert_eq!(b.rows(), 8);
    b.put_focus(0);
    b.write("tib ant");
    b.press("L");
    b.put_focus(0);
    b.write("tib ant");
    b.key(Key::Enter);
    b.press("L");
    assert_eq!(b.bindings.get(&with_channels("Box", 8), None)[0].structure_id, "tibialis_anterior_l");
    assert_eq!(b.ids(None), one("soleus_r"));
    // The next file has only the large one, then only the small one. The rows are those of the file on screen.
    b.devices = vec![signature("Box")];
    b.open(2, Some("AA"));
    assert_eq!(b.rows(), 16);
    assert!(b.says("Soleus") && !b.says("channels ·") && !b.says("· 16 channels"));
    b.devices = vec![with_channels("Box", 8)];
    b.open(3, Some("AA"));
    assert_eq!(b.rows(), 8);
    assert!(b.says("Tibialis anterior"));
    // As many channels, but another recording speed.
    let mut fast = signature("Box");
    for channel in &mut fast.channels { channel.rate_millihz *= 2; }
    let of = |s: DeviceSignature| Device { title: "Box".into(), caption: "Box".into(), channels: 16, signature: Some(Arc::new(s)) };
    assert_eq!(captions(&[of(signature("Box")), of(fast)]), ["Box · 16 channels · 1", "Box · 16 channels · 2"]);
}

#[test]
fn short_names_are_for_everyone_and_other_devices_keep_their_muscles() {
    let mut b = Bench::new();
    b.devices = vec![signature("Box"), signature("Second")];
    b.bindings.save(signature("Box"), None, v1_assignment("r")).unwrap();
    b.bindings.save(signature("Second"), None, vec![Assignment { channel: 0, structure_id: "tibialis_anterior_r".into() }]).unwrap();
    b.frame(vec![]);
    let before = b.bindings.clone();
    let name = name_field(&b.ctx, 0);
    b.ctx.memory_mut(|m| m.request_focus(name));
    b.frame(vec![]);
    b.write("SOL");
    b.key(Key::Enter);
    assert_eq!((b.names["Box"][&0].as_str(), &b.bindings), ("SOL", &before));
    assert_eq!(b.ctx.memory(|m| m.focused()), Some(name_field(&b.ctx, 1)), "Enter goes to the next name");
    b.put_focus(1);
    b.write("tib ant");
    assert!(b.says("on another device"));
}

#[test]
fn the_table_fits_its_window_and_cuts_no_name() {
    let mut b = Bench::named();
    let longest = targets::ALL.iter().max_by_key(|m| m.name.len()).unwrap();
    b.bindings.save(signature("Box"), None, vec![Assignment { channel: 0, structure_id: format!("{}_r", longest.id) }]).unwrap();
    b.arrive();
    let out = b.frame(vec![]);
    let name = rects(&out, longest.name)[0];
    assert!(name.width() + 8.0 <= WIDTHS[2], "{} is {} wide", longest.name, name.width());
    let total = WIDTHS.iter().sum::<f32>() + GAP * 3.0 + 4.0;
    assert!(total <= WIDTH, "{total}");
    let combo = rects(&out, "Box device")[0];
    assert!(combo.right() + 20.0 < rects(&out, "Table for")[0].left());
    // Every line stays one line, and no words touch.
    let of = |id: &str| vec![Assignment { channel: 3, structure_id: id.into() }];
    for who in ["BB", "CC", "DD", "EE"] { b.bindings.save(signature("Box"), Some(who), of("soleus_l")).unwrap(); }
    for (person, owner) in [(Some("BB"), "This person"), (Some("BB"), "Everyone"), (None, "Table for"), (None, "Everyone")] {
        b.open(1 + usize::from(person.is_none()), person);
        b.press(owner);
        let all = texts(&b.frame(vec![]));
        for (i, (text, at)) in all.iter().enumerate() {
            assert!(at.right() <= WIDTH + 8.0 && at.height() < 24.0, "{person:?} {owner}: {text} {at:?}");
            for (other, o) in &all[..i] {
                let shared = at.intersect(*o);
                assert!(shared.width() <= 0.5 || shared.height() <= 4.0, "{person:?} {owner}: {text} on {other}");
            }
        }
    }
    assert!(b.says("A change is for everyone. 4 people keep rows of their own: BB, CC, DD and 1 more."));
}
