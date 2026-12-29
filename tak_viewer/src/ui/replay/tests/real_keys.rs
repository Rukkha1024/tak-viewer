//! Every key of the table as Windows sends it: key messages to a real window, then winit and egui-winit
//! themselves. Plain, with an input method that takes the key first, and with Hangul letters.
use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse as kb;
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CHAR, WM_KEYDOWN, WM_KEYUP};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::{pump_events::EventLoopExtPumpEvents, windows::EventLoopBuilderExtWindows};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Window, WindowId};

#[derive(Clone, Copy, Debug)]
enum How {
    Plain,
    /// An input method has it and passes on 0xE5.
    Taken,
    /// This character comes instead of the Latin one.
    Letter(char),
}
/// The Korean keyboard while Hangul is on.
fn hangul(key: Key) -> Option<char> {
    let at = "QWERTYUIOPASDFGHJKLZXCVBNM".find(key.name()).filter(|_| key.name().len() == 1);
    at.and_then(|i| "ㅂㅈㄷㄱㅅㅛㅕㅑㅐㅔㅁㄴㅇㄹㅎㅗㅓㅏㅣㅋㅌㅊㅍㅠㅜㅡ".chars().nth(i)).or((key == Key::Backslash).then_some('₩'))
}

struct App { ctx: egui::Context, open: Option<(Window, egui_winit::State)>, seen: Vec<String> }
impl ApplicationHandler for App {
    fn resumed(&mut self, main: &ActiveEventLoop) {
        let window = main.create_window(Window::default_attributes().with_visible(false)).unwrap();
        let state = egui_winit::State::new(self.ctx.clone(), egui::ViewportId::ROOT, main, None, None, None);
        self.open = Some((window, state));
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some((window, state)) = &mut self.open else { return };
        if let WindowEvent::KeyboardInput { event, .. } = &event {
            if event.state.is_pressed() { self.seen.push(format!("{:?} {:?}", event.logical_key, event.physical_key)); }
        }
        let _ = state.on_window_event(window, &event);
    }
}
struct Board { main: EventLoop<()>, app: App, layout: isize }
impl Board {
    fn hwnd(&self) -> isize {
        let RawWindowHandle::Win32(h) = self.app.open.as_ref().unwrap().0.window_handle().unwrap().as_raw() else { panic!() };
        h.hwnd.get()
    }
    fn pump(&mut self) {
        for _ in 0..3 { let _ = self.main.pump_app_events(Some(std::time::Duration::ZERO), &mut self.app); }
    }
    /// What egui gets for one stroke.
    fn stroke(&mut self, key: Key, mods: u8, how: How) -> (Vec<Event>, Modifiers) {
        let vk = virtual_key(key);
        // SAFETY: plain calls on this thread, whose own window gets the messages.
        unsafe {
            let mut state = [0u8; 256];
            for (bit, keys) in [(1, [kb::VK_SHIFT, kb::VK_LSHIFT]), (2, [kb::VK_CONTROL, kb::VK_LCONTROL])] {
                if mods & bit != 0 { for k in keys { state[k as usize] = 0x80; } }
            }
            kb::SetKeyboardState(state.as_ptr());
            let scan = kb::MapVirtualKeyExW(vk.into(), kb::MAPVK_VK_TO_VSC_EX, self.layout);
            let extended = scan & 0xff00 == 0xe000 || matches!(vk, kb::VK_LEFT | kb::VK_RIGHT | kb::VK_UP | kb::VK_DOWN | kb::VK_HOME | kb::VK_END | kb::VK_DELETE);
            let l = 1 | ((scan & 0xff) as isize) << 16 | (extended as isize) << 24;
            match how {
                How::Plain => PostMessageW(self.hwnd(), WM_KEYDOWN, vk.into(), l),
                How::Taken => PostMessageW(self.hwnd(), WM_KEYDOWN, kb::VK_PROCESSKEY.into(), l),
                // Bit 31 keeps Windows from adding the Latin character.
                How::Letter(c) => {
                    PostMessageW(self.hwnd(), WM_KEYDOWN, vk.into(), l | 1 << 31);
                    PostMessageW(self.hwnd(), WM_CHAR, c as usize, l)
                }
            };
            self.pump();
            PostMessageW(self.hwnd(), WM_KEYUP, vk as usize, l | 0b11 << 30);
        }
        let (window, state) = self.app.open.as_mut().unwrap();
        let mut raw = state.take_egui_input(window);
        self.pump();
        let (window, state) = self.app.open.as_mut().unwrap();
        raw.events.extend(state.take_egui_input(window).events);
        (raw.events, raw.modifiers)
    }
}
fn virtual_key(key: Key) -> u16 {
    match key {
        Key::Quote => kb::VK_OEM_7,
        Key::Backslash => kb::VK_OEM_5,
        Key::Equals => kb::VK_OEM_PLUS,
        Key::Minus => kb::VK_OEM_MINUS,
        Key::Delete => kb::VK_DELETE,
        Key::Backspace => kb::VK_BACK,
        Key::Space => kb::VK_SPACE,
        Key::ArrowLeft => kb::VK_LEFT,
        Key::ArrowRight => kb::VK_RIGHT,
        Key::ArrowUp => kb::VK_UP,
        Key::ArrowDown => kb::VK_DOWN,
        Key::Home => kb::VK_HOME,
        Key::End => kb::VK_END,
        k => {
            let name = k.name().as_bytes();
            assert!(name.len() == 1 && name[0].is_ascii_uppercase(), "{k:?}");
            name[0].into()
        }
    }
}
/// Two starts, so that every key changes something in one of them.
fn begin(second: bool) -> Test {
    let mut a = Test::new();
    a.s.cut(3000.);
    a.s.cut(9000.);
    a.s.cut(12_000.);
    a.s.undo();
    a.ed.marks = [Some(2000.), Some(4000.)];
    a.ed.selected = Some(if second { 2 } else { 0 });
    a.ed.tool = if second { Tool::Razor } else { Tool::Select };
    a.rate = if second { 1. } else { 0. };
    // Room for both directions of the scale.
    a.key(Key::Equals, Modifiers::NONE);
    a.sent.clear();
    a.frame(vec![]);
    a
}
fn outcome(a: &Test) -> String {
    let e = &a.ed;
    format!("{:?} {} {} {:?} {:?} {:?} {} {} {} {} {:?}", a.parts(), a.t, a.rate, e.tool, e.marks, e.selected, e.snap_off, e.scale, e.from,
        e.dialog.is_some(), a.sent)
}

#[test]
fn every_key_through_winit() {
    let main = EventLoop::builder().with_any_thread(true).build().unwrap();
    let mut b = Board { main, app: App { ctx: Default::default(), open: None, seen: vec![] }, layout: 0 };
    b.pump();
    assert!(b.app.open.is_some(), "no window");
    // SAFETY: the layout of this thread. On a computer with a Korean keyboard this test runs with that one.
    b.layout = unsafe { kb::GetKeyboardLayout(0) };
    println!("KEYS layout {:x}", b.layout);
    let mut tried = [0; 3];
    for (n, (mods, key, _, text)) in (0..3).flat_map(|n| KEYS.map(|k| (n, k))) {
        // Shift and = is the stroke of +. The number pad has its own.
        let pressed = if key == Key::Plus { Key::Equals } else { key };
        if key == Key::Plus && mods == 0 { continue; }
        let how = match (n, hangul(key)) {
            (0, _) => How::Plain,
            (1, _) => How::Taken,
            (_, Some(c)) => How::Letter(c),
            _ => continue,
        };
        b.app.seen.clear();
        let (events, modifiers) = b.stroke(pressed, mods, how);
        let note = format!("{text} {how:?}: {:?} -> {events:?}", b.app.seen);
        println!("KEYS {note}");
        assert!(!events.is_empty(), "{note}");
        // With Ctrl winit asks the layout, not the character.
        if let How::Letter(c) = how { assert!(mods & 2 != 0 || b.app.seen[0].contains(c), "{note}"); }
        let mut changed = false;
        for second in [false, true] {
            let (mut real, mut plain) = (begin(second), begin(second));
            let start = outcome(&real);
            real.held = modifiers;
            real.frame(events.clone());
            plain.key(key, held(mods));
            // The view follows the playhead in the frame after a key.
            for a in [&mut real, &mut plain] { a.frame(vec![]); }
            assert_eq!(outcome(&real), outcome(&plain), "{note}");
            changed |= outcome(&plain) != start;
        }
        assert!(changed, "{text} does nothing in this test");
        tried[n] += 1;
    }
    assert_eq!(tried, [KEYS.len() - 1, KEYS.len() - 1, KEYS.iter().filter(|k| hangul(k.1).is_some()).count()]);
}
