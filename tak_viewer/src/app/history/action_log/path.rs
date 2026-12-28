//! Compare drawn values before queueing. A bit marks each changed column.
use super::state::{Node, Screen};
use super::*;

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct Pointer {
    pos: Option<egui::Pos2>,
    shape: egui::CursorIcon,
    buttons: u8,
}

impl ActionLog {
    pub(super) fn record_pointer(&mut self, ctx: &egui::Context) {
        use crate::model::action_source::By;
        use eframe::egui::PointerButton::{Primary, Secondary, Middle, Extra1, Extra2};
        let Some(writer) = &self.writer else { return };
        let shape = ctx.output(|o| o.cursor_icon);
        let drawn = !ctx.will_discard();
        let last = &mut self.pointer;
        ctx.input(|i| {
            let inside = |p: egui::Pos2| i.screen_rect().contains(p)
                .then(|| egui::pos2(p.x.round(), p.y.round()));
            let mut buttons = last.buttons;
            let mut save = |pos: Option<egui::Pos2>, buttons| {
                let next = if pos.is_some() { Pointer { pos, shape, buttons } } else { Pointer::default() };
                if next == *last { return; }
                let mut values = [0.; 16];
                values[0] = pos.map_or(f64::NAN, |p| p.x.into());
                values[1] = pos.map_or(f64::NAN, |p| p.y.into());
                values[2] = egui::CursorIcon::ALL.iter().position(|s| *s == next.shape).unwrap_or(0) as f64;
                values[3] = next.buttons.into();
                if writer.try_sample(ActionSource::user(By::Mouse, None), PathSample {
                    gesture: 0, view: 0, what: "pointer", fields: &["x","y","shape","buttons"],
                    values, changed: 15,
                }) { *last = next; }
            };
            for event in &i.events {
                match *event {
                    egui::Event::PointerButton { pos, button, pressed, .. } => {
                        let bit = 1 << button as u8;
                        if pressed { buttons |= bit; } else { buttons &= !bit; }
                        save(inside(pos), buttons);
                    }
                    egui::Event::PointerGone => save(None, 0),
                    egui::Event::PointerMoved(p) if inside(p).is_none() => save(None, 0),
                    _ => {}
                }
            }
            if drawn {
                let held = [Primary, Secondary, Middle, Extra1, Extra2].into_iter()
                    .fold(0, |mask, b| mask | ((i.pointer.button_down(b) as u8) << b as u8));
                save(i.pointer.hover_pos().and_then(inside), held);
            }
        });
    }
}

fn rect_values(rect: Option<[f32; 4]>) -> [f64; 5] {
    let [l, t, r, b] = rect.unwrap_or([f32::NAN; 4]);
    [0., l.into(), t.into(), r.into(), b.into()]
}

impl ActionLog {
    fn sample<const N: usize>(
        &self,
        slot: usize,
        kind: Option<MotionKind>,
        what: &'static str,
        fields: &'static [&'static str; N],
        previous: [f64; N],
        numbers: [f64; N],
    ) {
        self.sample_from(slot, kind, None, what, fields, previous, numbers);
    }

    fn sample_from<const N: usize>(
        &self,
        slot: usize,
        kind: Option<MotionKind>,
        delayed: Option<ActionSource>,
        what: &'static str,
        fields: &'static [&'static str; N],
        previous: [f64; N],
        numbers: [f64; N],
    ) {
        self.path(|| {
            let (gesture, source) = kind
                .and_then(|k| {
                    if let Some(source) = delayed { return Some((0, source)); }
                    let key = (slot, k);
                    if let Some(&source) = self.motion_sources.get(&key) {
                        if source.without_cause() == ActionSource::agent() && k != MotionKind::Playback {
                            return Some((0, source));
                        }
                    }
                    self.gesture_source(key)
                        .map(|(id, src)| (id, src.clone()))
                        .or_else(|| self.ended.get(&key).copied()
                            .filter(|(_, old)| !self.motion_sources.get(&key).is_some_and(|src| src.changes_origin(*old))))
                        .or_else(|| self.motion_sources.get(&key).map(|&source| (0, source)))
                        .or_else(|| (k == MotionKind::Camera).then_some((0, ActionSource::program())))
                })
                .unwrap_or_else(|| {
                    if what == "scroll" && fields.first() == Some(&"tabs") {
                        use crate::model::action_source::{By, Via};
                        let source = if self.tab_wheel { ActionSource::user(By::Mouse, Some(Via::Panel)) }
                            else { ActionSource::program() };
                        (0, source)
                    } else {
                        if what == "splitter" && fields.last() == Some(&"fraction") {
                            if let Some((s, n, source)) = self.separator {
                                if numbers[0] == s as f64 && numbers[1] == n as f64 {
                                    return (0, source);
                                }
                            }
                        }
                        (0, unknown_source())
                    }
                });
            let mut values = [0.; 16];
            values[..N].copy_from_slice(&numbers);
            let mut changed = 0u16;
            for i in 0..N {
                if previous[i].to_bits() != numbers[i].to_bits()
                    || matches!(fields[i], "cell" | "plate" | "surface" | "node")
                {
                    changed |= 1 << i;
                }
            }
            (
                source,
                PathSample {
                    gesture,
                    view: if matches!(fields[0], "surface" | "label_split" | "tabs" | "labeling" | "anatomy") { 0 } else { slot + 1 },
                    what,
                    fields,
                    values,
                    changed,
                },
            )
        });
    }

    pub(super) fn paths(&self, old: &Screen, new: &Screen) {
        use MotionKind::*;
        for (slot, (before, after)) in old.views.iter().zip(&new.views).enumerate() {
            let d = after.drawn;
            if (scene::Drawn {
                frame: d.frame,
                ..before.drawn
            }) != d
            {
                let camera = |d: scene::Drawn| {
                    let c = d.camera;
                    let (p, t, r) = (c.pivot, d.center, d.rect);
                    [
                        c.yaw,
                        c.pitch,
                        c.distance,
                        c.fov_y,
                        p.x,
                        p.y,
                        p.z,
                        t.x,
                        t.y,
                        t.z,
                        r.left(),
                        r.top(),
                        r.right(),
                        r.bottom(),
                        d.scale,
                        (c.preset as u8 + 8 * c.follow as u8) as f32,
                    ]
                    .map(f64::from)
                };
                // Match the camera actually drawn, even if a second command already ran.
                // Screen resets on file or tab changes, so the source only crosses one draw.
                let delayed = before.pending_camera.filter(|_| before.motion.camera == d.camera);
                self.sample_from(
                    slot,
                    Some(Camera),
                    delayed,
                    "camera",
                    &[
                        "yaw", "pitch", "distance", "fov_y", "px", "py", "pz", "cx", "cy", "cz", "left",
                        "top", "right", "bottom", "scale", "mode",
                    ],
                    camera(before.drawn),
                    camera(d),
                );
            }
            let (a, b) = (&before.motion, &after.motion);
            if a.frame != b.frame || before.drawn.frame != d.frame {
                let step = self
                    .tracked
                    .iter()
                    .chain(self.gestures.keys())
                    .chain(self.ended.keys())
                    .find_map(|&(s, k)| (s == slot && matches!(k, Step(_))).then_some(k));
                let command_seek = self.motion_sources.get(&(slot, Scrub))
                    .is_some_and(|s| s.without_cause() == ActionSource::agent());
                let (kind, what) = if command_seek {
                    (Scrub, "scrub")
                } else if let Some(k) = step {
                    (k, "step")
                } else if self.tracks(slot, Scrub) || self.gestures.contains_key(&(slot, Scrub)) {
                    (Scrub, "scrub")
                } else if self.tick_frames[slot].is_some() || self.gestures.contains_key(&(slot, Playback)) {
                    (Playback, "playback")
                } else {
                    (Scrub, "scrub")
                };
                self.sample(
                    slot,
                    Some(kind),
                    what,
                    &["frame", "cursor"],
                    [before.drawn.frame as f64, a.frame as f64],
                    [d.frame as f64, b.frame as f64],
                );
            }
            for (kind, what, from, to) in [
                (Range, "range", a.range, b.range),
                (WorkingRange, "working_range", Some(a.working), Some(b.working)),
            ] {
                if from != to {
                    let (x, y) = to.unwrap_or_default();
                    let (u, v) = from.unwrap_or_default();
                    self.sample(
                        slot,
                        Some(kind),
                        what,
                        &["present", "first", "last"],
                        if from.is_none() {
                            [0., f64::NAN, f64::NAN]
                        } else if to.is_none() {
                            [1., 0., 0.]
                        } else {
                            [1., u as f64, v as f64]
                        },
                        [to.is_some() as u8 as f64, x as f64, y as f64],
                    );
                }
            }
            if a.graph_time != b.graph_time {
                let times = |pairs: &[Option<(f64, f64)>; 4]| {
                    let mut values = [f64::NAN; 8];
                    for (i, pair) in pairs.iter().enumerate() {
                        if let Some((x, y)) = pair {
                            values[2 * i] = *x;
                            values[2 * i + 1] = *y;
                        }
                    }
                    values
                };
                self.sample(
                    slot,
                    Some(GraphTime),
                    "graph_time",
                    &["x0", "y0", "x1", "y1", "x2", "y2", "x3", "y3"],
                    times(&a.graph_time),
                    times(&b.graph_time),
                );
            }
            for (cell, (prev, scales)) in a.graph_value.iter().zip(&b.graph_value).enumerate() {
                if prev != scales {
                    let mut values = [cell as f64; 7];
                    let mut old = values;
                    old[1..].copy_from_slice(prev);
                    values[1..].copy_from_slice(scales);
                    self.sample(
                        slot,
                        Some(GraphValue),
                        "graph_value",
                        &["cell", "a", "b", "c", "d", "e", "f"],
                        old,
                        values,
                    );
                }
            }
            if a.graph_scroll.0 != b.graph_scroll.0 {
                self.sample(
                    slot,
                    Some(GraphScroll),
                    "graph_scroll",
                    &["offset"],
                    [a.graph_scroll.0 as f64],
                    [b.graph_scroll.0 as f64],
                );
            }
            let (a, b) = (before, after);
            if before.list_scroll != after.list_scroll {
                self.sample(
                    slot,
                    None,
                    "scroll",
                    &["graph_list"],
                    [before.list_scroll as f64],
                    [after.list_scroll as f64],
                );
            }
            for (plate, from, to) in [
                (false, a.graph_rect, b.graph_rect),
                (true, a.plate_rect, b.plate_rect),
            ] {
                if from != to {
                    if let Some([x, y, r, d]) = to {
                        self.sample(
                            slot,
                            None,
                            "splitter",
                            &["plate", "left", "top", "right", "bottom"],
                            rect_values(from),
                            [plate as u8 as f64, x.into(), y.into(), r.into(), d.into()],
                        );
                    }
                }
            }
        }
        let (a, b) = (&old.window, &new.window);
        if a.strip.2 != b.strip.2 {
            self.sample(
                0,
                None,
                "scroll",
                &["tabs"],
                [a.strip.2 as f64],
                [b.strip.2 as f64],
            );
        }
        let ([from @ .., list_from], [to @ .., list_to]) = (old.scroll, new.scroll);
        if list_from != list_to {
            self.sample(0, None, "scroll", &["anatomy"], [list_from.into()], [list_to.into()]);
        }
        if from != to {
            self.sample(
                0,
                None,
                "scroll",
                &[
                    "labeling",
                    "named",
                    "unlabeled",
                    "comments",
                    "explorer",
                    "editors",
                    "hosts",
                ],
                from.map(f64::from),
                to.map(f64::from),
            );
        }
        if a.label_split != b.label_split {
            self.sample(
                0,
                None,
                "splitter",
                &["label_split"],
                [a.label_split as f64],
                [b.label_split as f64],
            );
        }
        for (s, (prev, surface)) in a.dock.iter().zip(&b.dock).enumerate() {
            if prev.window != surface.window {
                if let Some([x, y, r, d]) = surface.window {
                    self.sample(
                        0,
                        None,
                        "splitter",
                        &["surface", "left", "top", "right", "bottom"],
                        rect_values(prev.window),
                        [s as f64, x.into(), y.into(), r.into(), d.into()],
                    );
                }
            }
            for (n, (from, to)) in prev.nodes.iter().zip(&surface.nodes).enumerate() {
                if from == to {
                    continue;
                }
                if let (Node::Leaf { rect: Some(p), .. }, Node::Leaf { rect: Some(q), .. }) = (from, to) {
                    if p != q {
                        self.sample(0, None, "splitter", &["surface", "node", "left", "top", "right", "bottom"],
                            [0., 0., p[0].into(), p[1].into(), p[2].into(), p[3].into()],
                            [s as f64, n as f64, q[0].into(), q[1].into(), q[2].into(), q[3].into()]);
                    }
                }
                if let Node::Horizontal(f) | Node::Vertical(f) = to {
                    self.sample(
                        0,
                        None,
                        "splitter",
                        &["surface", "node", "fraction"],
                        [f64::NAN; 3],
                        [s as f64, n as f64, *f as f64],
                    );
                }
            }
        }
    }
}

impl TakViewerApp {
    /// egui_dock allocates separator IDs internally. Match the changed divider
    /// against the hit rectangle it drew before applying the drag or arrow.
    pub(in crate::app) fn record_separator(&mut self, ctx: &egui::Context) {
        use crate::model::action_source::{By, Via};
        use egui_dock::Node as DockNode;
        self.action_log.separator = None;
        if !self.action_log.on() { return; }
        let Some(previous) = self.action_log.screen.as_ref() else { return };
        let focused = ctx.memory(|m| m.focused());
        let input = [ctx.dragged_id(), ctx.interaction_snapshot(|i| i.clicked), focused];
        for id in input.into_iter().flatten() {
            let Some(r) = ctx.read_response(id) else { continue };
            let source = if r.dragged() || r.double_clicked() {
                crate::ui::action_queue::widget_source(&r, Via::Panel)
            } else if Some(id) == focused && ctx.input(|i| (i.modifiers.command || i.modifiers.shift)
                && [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight].into_iter().any(|k| i.key_pressed(k))) {
                ActionSource::user(By::Keyboard, Some(Via::Panel))
            } else { continue };
            for (s, (surface, old)) in self.dock.iter_surfaces().zip(&previous.window.dock).enumerate() {
                let Some(tree) = surface.node_tree() else { continue };
                for (n, (node, before)) in tree.iter().zip(&old.nodes).enumerate() {
                    let matches = match (node, before) {
                        (DockNode::Horizontal { rect, fraction }, Node::Horizontal(f)) if f != fraction =>
                            (r.rect.height() - rect.height()).abs() < 1. && (r.rect.center().x - rect.left() - rect.width() * *f).abs() < 1.,
                        (DockNode::Vertical { rect, fraction }, Node::Vertical(f)) if f != fraction =>
                            (r.rect.width() - rect.width()).abs() < 1. && (r.rect.center().y - rect.top() - rect.height() * *f).abs() < 1.,
                        _ => false,
                    };
                    if matches {
                        self.action_log.separator = Some((s, n, source));
                        return;
                    }
                }
            }
        }
    }
}
