use super::*;
use crate::model::action_source::By;
use crate::model::folder_browser::Start;
use crate::storage::folder_reader::tests::{write, Gate};
use egui::{Event as Input, Modifiers, PointerButton, Pos2, Vec2};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tak_core::test_support::TempDir;

const OPEN: OpenTake = OpenTake { whole: (0, 1965), working: (100, 900), rate: 119.88 };

struct Screen { ctx: egui::Context, window: Window, size: Vec2, texts: Vec<(String, Rect, Color32)>, frame: Rect, event: Option<(ActionSource, Event)>, time: f64 }

impl Screen {
    /// A window at `Walk` with two walks, `Day 1`, and `count` files to write.
    fn new(dir: &TempDir, gate: &Arc<Gate>, count: usize, open: Option<OpenTake>) -> Self {
        for folder in ["Walk/Day 1", "Empty"] { std::fs::create_dir_all(dir.join(folder)).unwrap(); }
        for name in ["walk_01.c3d", "walk_02.c3d"] { write(&dir.join("Walk"), name, 10); }
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let start = Start {
            workspace: vec![(dir.to_path_buf(), "Gait".into())], recent: vec![], here: dir.join("Walk"), fallback: None,
            wanted: (1..=count).map(|k| format!("walk_{k:02}.c3d")).collect(),
        };
        let window = Window::new(Browser::new(gate.clone(), ctx.clone(), start), first_options(), open);
        Screen { ctx, window, size: vec2(1600.0, 960.0), texts: vec![], frame: Rect::NOTHING, event: None, time: 0.0 }
    }

    fn ready(dir: &TempDir, count: usize, open: Option<OpenTake>) -> Self {
        let mut screen = Self::new(dir, &Gate::new(true), count, open);
        screen.settle();
        screen
    }

    fn step(&mut self, events: Vec<Input>) {
        self.time += 1.0;
        let area = Rect::from_min_size(Pos2::ZERO, self.size);
        let raw = egui::RawInput { screen_rect: Some(area), focused: true, time: Some(self.time), events, ..Default::default() };
        let (window, mut event, mut frame) = (&mut self.window, None, None);
        let out = self.ctx.run(raw, |ctx| {
            let (got, rect) = show(ctx, area, window, false, true);
            event = event.take().or(got);
            frame = rect;
        });
        fn walk(shape: &egui::Shape, found: &mut Vec<(String, Rect, Color32)>) {
            match shape {
                egui::Shape::Text(t) => {
                    let color = t.galley.job.sections.first().map_or(t.fallback_color, |section| section.format.color);
                    found.push((t.galley.text().to_owned(), Rect::from_min_size(t.pos, t.galley.size()), color));
                }
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, found)),
                _ => {}
            }
        }
        self.texts.clear();
        for shape in &out.shapes { if shape.clip_rect.is_positive() { walk(&shape.shape, &mut self.texts); } }
        self.event = event;
        self.frame = frame.unwrap_or(Rect::NOTHING);
    }

    fn settle(&mut self) { self.until("the folder", |screen| !screen.window.browser.is_waiting()); self.step(vec![]); }

    fn until(&mut self, what: &str, ready: impl Fn(&Self) -> bool) {
        let begin = Instant::now();
        loop {
            self.step(vec![]);
            if ready(self) { return; }
            assert!(begin.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn find(&self, word: &str) -> Option<Rect> { self.texts.iter().find(|(text, ..)| text == word).map(|(_, rect, _)| *rect) }
    fn color(&self, word: &str) -> Color32 { self.texts.iter().find(|(text, ..)| text == word).unwrap_or_else(|| panic!("{word}: {:?}", self.texts)).2 }

    fn press_at(&mut self, at: Pos2, times: usize) {
        let button = |pressed| Input::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        self.step(vec![Input::PointerMoved(at)]);
        self.time -= 0.95;
        for _ in 0..times {
            for pressed in [true, false] { self.step(vec![button(pressed)]); if self.event.is_some() { return; } self.time -= 0.95; }
        }
        self.time += 1.0;
        self.step(vec![]);
    }

    fn press(&mut self, word: &str) { let at = self.find(word).unwrap_or_else(|| panic!("{word}: {:?}", self.texts)).center(); self.press_at(at, 1); }
    /// The arrow after the control that ends at `right`.
    fn press_reset(&mut self, after: &str) { let rect = self.find(after).unwrap(); self.press_at(pos2(rect.right() + 14.0, rect.center().y), 1); }
    fn key(&mut self, key: Key) { self.step(vec![Input::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]); }
}

#[test]
fn only_the_panes_get_shorter_in_a_low_viewer() {
    let dir = TempDir::new("c3d_window_low");
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    let size = screen.frame.size();
    assert!((size - vec2(758.0, 598.0)).length() < 1.0, "760 x 600 with the edge line: {size:?}");
    let lower = |screen: &Screen| ["File name", "Export", "Start Frame", "Frame Rate", "Units", "X · Y · Z Axis"].map(|word| screen.frame.bottom() - screen.find(word).unwrap().center().y);
    let before = lower(&screen);
    let rows = |screen: &Screen| screen.find("File name").unwrap().top() - screen.find("Name").unwrap().bottom();
    let high = rows(&screen);
    for height in [580.0, 540.0, 420.0] {
        screen.size.y = height;
        screen.settle();
        assert!(screen.frame.top() >= 0.0 && screen.frame.bottom() <= height, "{height}: {:?}", screen.frame);
        assert!(lower(&screen).iter().zip(&before).all(|(now, before)| (now - before).abs() < 1.0), "the lower part keeps its size at {height}");
        assert!((high - rows(&screen) - (606.0 - height)).abs() < 1.5, "the panes take it all at {height}");
    }
    assert_eq!((pane_height(5000.0, 48.0), pane_height(100.0, 48.0)), (369.0, LEAST_PANES));
}

#[test]
fn the_window_draws_while_the_disk_is_silent() {
    let dir = TempDir::new("c3d_window_slow");
    let gate = Gate::new(false);
    let mut screen = Screen::new(&dir, &gate, 1, Some(OPEN));
    let begin = Instant::now();
    for _ in 0..30 { screen.step(vec![]); }
    assert!(begin.elapsed() < Duration::from_secs(10));
    assert!(screen.find("Loading…").is_some() && screen.find("Export").is_some());
    assert!(!screen.window.can_export());
    screen.press("Export");
    assert!(screen.event.is_none(), "Export is dim until the folder has answered");
    // The settings and another folder can be used meanwhile.
    screen.press("Gait");
    assert_eq!(screen.window.browser.here(), &*dir);
    gate.open();
    screen.settle();
    assert!(screen.find("Empty").is_some() && screen.window.can_export());
}

#[test]
fn every_error_stands_at_the_same_place_and_turns_export_off() {
    let dir = TempDir::new("c3d_window_errors");
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    let list = |screen: &Screen| { let name = screen.find("Name").unwrap(); Rect::from_min_max(pos2(name.left() - 10.0, name.bottom() + 4.0), pos2(screen.frame.right() - 7.0, screen.find("File name").unwrap().top() - 12.0)) };
    let middle = |screen: &Screen, text: &str| (screen.find(text).unwrap_or_else(|| panic!("{text}: {:?}", screen.texts)).center() - list(screen).center()).length();
    let gone = "이 폴더를 찾을 수 없어요. 다른 폴더를 골라 주세요.";
    screen.window.browser.go(None, dir.join("lost"));
    screen.settle();
    assert!(middle(&screen, gone) < 6.0 && !screen.window.can_export());
    assert_eq!(screen.color(gone), theme::WARN);
    // An empty folder says nothing at all, and Export is on (user).
    screen.window.browser.go(None, dir.join("Empty"));
    screen.settle();
    let words_in_list = |screen: &Screen| screen.texts.iter().filter(|(_, rect, _)| list(screen).contains(rect.center())).count();
    assert_eq!(words_in_list(&screen), 0, "{:?}", screen.texts);
    assert!(screen.window.can_export());
    // A name that cannot be a file.
    screen.window.name = "a?b".into();
    screen.step(vec![]);
    assert!(middle(&screen, "이름에 '?'는 쓸 수 없어요.") < 6.0 && !screen.window.can_export());
    screen.window.name = " ".into();
    screen.step(vec![]);
    assert!(words_in_list(&screen) == 0 && !screen.window.can_export());
}

#[test]
fn the_name_box_holds_the_final_name_and_never_a_taken_one() {
    let dir = TempDir::new("c3d_window_name");
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    assert_eq!(screen.window.name, "walk_01 (1).c3d");
    assert_eq!(screen.window.chosen(), Chosen { folder: dir.join("Walk"), names: vec!["walk_01.c3d".into()], frames: Some((100, 900)) });
    // In a folder without that name the number goes away.
    screen.press("Day 1");
    screen.settle();
    assert_eq!((screen.window.browser.here(), screen.window.name.as_str()), (&*dir.join("Walk/Day 1"), "walk_01.c3d"));
    screen.window.browser.go_back();
    screen.settle();
    // Typed without an ending, and taken.
    let at = screen.find("walk_01 (1).c3d").unwrap().center();
    screen.press_at(at, 1);
    screen.step(vec![Input::Key { key: Key::A, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::COMMAND }]);
    screen.step(vec![Input::Text("walk_02".into())]);
    screen.settle();
    assert_eq!(screen.window.name, "walk_02", "nothing changes under the hands");
    screen.press("File name");
    screen.settle();
    assert_eq!(screen.window.name, "walk_02 (1).c3d");
    assert_eq!(screen.window.chosen().names, ["walk_02.c3d"]);
    // Enter in the box is Export.
    let at = screen.find("walk_02 (1).c3d").unwrap().center();
    screen.press_at(at, 1);
    screen.step(vec![Input::Text("x".into())]);
    screen.key(Key::Enter);
    assert!(matches!(&screen.event, Some((source, Event::Export(chosen))) if *source == ActionSource::user(By::Keyboard, Some(Via::TextField)) && chosen.names[0].contains('x')));
}

#[test]
fn several_files_show_three_names_and_the_rest_on_a_click() {
    let dir = TempDir::new("c3d_window_several");
    let mut screen = Screen::ready(&dir, 12, None);
    assert!(screen.find("12 files").is_some() && screen.find("+9 more").is_some());
    assert_eq!(["walk_01 (1).c3d", "walk_02 (1).c3d", "walk_03.c3d"].map(|name| screen.color(name)), [Color32::WHITE, Color32::WHITE, theme::TEXT]);
    assert!(screen.find("walk_04.c3d").is_none());
    screen.press("+9 more");
    for k in 4..=12 { assert!(screen.find(&format!("walk_{k:02}.c3d")).is_some(), "{k}"); }
    screen.press("+9 more");
    screen.press("Export");
    assert!(matches!(&screen.event, Some((source, Event::Export(chosen))) if *source == ActionSource::user(By::Mouse, Some(Via::Button)) && chosen.names.len() == 12 && chosen.frames.is_none()));
    let few = Screen::ready(&TempDir::new("c3d_window_few"), 2, None);
    assert!(few.find("2 files").is_some() && few.texts.iter().all(|(text, ..)| !text.contains("more")));
}

#[test]
fn a_changed_row_has_an_arrow_back_to_its_first_value() {
    let dir = TempDir::new("c3d_window_rows");
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    assert!(["100", "900", "119.88 Hz", "Meters", "1.00", "Positive X", "Negative Z", "Positive Y"].iter().all(|word| screen.find(word).is_some()));
    screen.press("Start of Working Range");
    screen.press("Take First Frame");
    assert_eq!(screen.window.chosen().frames, Some((0, 900)));
    screen.press_reset("0");
    assert_eq!(screen.window.chosen().frames, Some((100, 900)));
    screen.press("End of Working Range");
    screen.press("Custom");
    assert_eq!((screen.window.range.end, screen.window.chosen().frames), (Edge::Custom(900), Some((100, 900))), "a number starts where the range was");
    screen.press("Meters");
    screen.press("Millimeters");
    assert_eq!(screen.window.options.units, Units::Millimeters);
    screen.press_reset("Millimeters");
    screen.press_at(screen.find("Millimeters").map_or(pos2(0.0, 0.0), |rect| pos2(rect.right() + 29.0, rect.center().y)), 1);
    assert_eq!(screen.window.options.units, Units::Meters);
    // An axis picked twice changes places.
    screen.press("Positive X");
    let list: Vec<Rect> = screen.texts.iter().filter(|(text, ..)| text == "Positive Y").map(|(_, rect, _)| *rect).collect();
    let in_list = list.iter().find(|rect| rect.left() < screen.find("Negative Z").unwrap().left()).unwrap().center();
    screen.press_at(in_list, 1);
    let label = |screen: &Screen| screen.window.options.axes.map(Axis::label);
    assert_eq!(label(&screen), ["Positive Y", "Negative Z", "Positive X"]);
    let last = screen.find("Positive X").unwrap();
    screen.press_at(pos2(last.right() + 29.0, last.center().y), 1);
    assert_eq!(label(&screen), ["Positive X", "Negative Z", "Positive Y"]);
    let zero = screen.find("Zero Based").unwrap();
    screen.press_at(pos2(zero.right() + 24.0, zero.center().y), 1);
    assert!(!screen.window.options.zero_based);
    screen.press_at(pos2(zero.right() + 50.0, zero.center().y), 1);
    assert!(screen.window.options.zero_based);
}

#[test]
fn clicks_sort_the_list_open_folders_and_follow_the_path() {
    let dir = TempDir::new("c3d_window_clicks");
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    let order = |screen: &Screen| { let row = |name: &str| screen.find(name).unwrap().top(); row("walk_01.c3d") < row("walk_02.c3d") };
    assert!(order(&screen));
    screen.press("Name");
    screen.settle();
    assert!(!order(&screen));
    // One click marks a folder of the list, a double click opens it.
    let row = screen.texts.iter().filter(|(text, ..)| text == "Day 1").map(|(_, rect, _)| rect.center()).max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    screen.press_at(row, 1);
    assert_eq!(screen.window.browser.here(), dir.join("Walk"));
    crate::ui::action_queue::start_ui_queue(&screen.ctx);
    screen.press_at(row, 2);
    let events = crate::ui::action_queue::drain_ui_queue(&screen.ctx);
    assert!(events.iter().any(|event| matches!(event,
        crate::ui::action_queue::UiAction::Event("c3d_folder", _, data, source)
        if data["opened"] == true && *source == ActionSource::user(By::Mouse, Some(Via::List)))));
    screen.settle();
    assert_eq!(screen.window.browser.here(), dir.join("Walk/Day 1"));
    let step = screen.texts.iter().find(|(text, rect, _)| text == "Gait" && rect.top() < screen.frame.top() + 70.0).unwrap().1.center();
    screen.press_at(step, 1);
    screen.settle();
    assert_eq!(screen.window.browser.here(), &*dir);
}

#[test]
fn a_new_folder_is_the_first_row_also_in_a_list_scrolled_down() {
    let dir = TempDir::new("c3d_window_scrolled");
    for k in 1..=60 { std::fs::create_dir_all(dir.join("Walk")).unwrap(); write(&dir.join("Walk"), &format!("run_{k:02}.c3d"), 10); }
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    let at = screen.find("run_05.c3d").unwrap().center();
    screen.step(vec![Input::PointerMoved(at)]);
    let down = Input::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -600.0), modifiers: Modifiers::NONE };
    screen.step(vec![down]);
    screen.until("scrolled", |screen| screen.find("run_40.c3d").is_some());
    let header = screen.find("Date modified").unwrap().bottom();
    screen.press("New Folder");
    screen.settle();
    let boxes: Vec<Rect> = screen.texts.iter().filter(|(text, rect, _)| text == "New Folder" && rect.top() > header).map(|(_, rect, _)| *rect).collect();
    let (name, next) = (boxes[0], screen.texts.iter().filter(|(text, rect, _)| text == "Day 1" && rect.top() > header).map(|(_, rect, _)| *rect).max_by(|a, b| a.left().total_cmp(&b.left())).unwrap());
    assert!(name.top() - header < 14.0 && (next.center().y - name.center().y - 20.0).abs() < 2.0, "{name:?} {next:?}");
}

#[test]
fn long_names_keep_their_number_and_a_long_path_its_last_folders() {
    let dir = TempDir::new("c3d_window_long");
    let deep = "Project_2026/Group_A_with_a_long_name/Session_03_second_visit/Overground_self_paced";
    std::fs::create_dir_all(dir.join(deep)).unwrap();
    let mut screen = Screen::ready(&dir, 1, Some(OPEN));
    screen.window.browser.go(None, dir.join(deep));
    screen.settle();
    let top = screen.frame.top() + 70.0;
    let path: Vec<&str> = screen.texts.iter().filter(|(_, rect, _)| rect.top() < top).map(|(text, ..)| text.as_str()).collect();
    assert!(path.contains(&"…") && path.contains(&"Overground_self_paced") && !path.contains(&"Project_2026"), "{path:?}");
    let search = screen.texts.iter().find(|(text, ..)| text.starts_with("Search ")).unwrap().1;
    assert!(screen.texts.iter().filter(|(text, rect, _)| rect.top() < top && text == "Overground_self_paced").all(|(_, rect, _)| rect.right() < search.left()));
    let mut cut = String::new();
    let _ = screen.ctx.run(Default::default(), |ctx| { egui::CentralPanel::default().show(ctx, |ui| cut = cut_middle(ui, "overground_walk_self_paced_speed_trial_01 (1).c3d", 130.0)); });
    assert!(cut.starts_with("over…") && cut.ends_with("(1).c3d") && cut.chars().count() < 30, "{cut}");
}
