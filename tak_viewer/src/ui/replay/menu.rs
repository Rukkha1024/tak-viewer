//! Menus of the timeline.
use super::*;
use Request as R;

impl Editor {
    pub(super) fn popup(&self, c: &mut Canvas, r: Rect, m: Menu, pos: Pos2, f: &Frame<'_>) {
        let s = &*f.studio;
        // Text, right text, what it does, enabled.
        let mut items: Vec<(String, String, Hit, bool)> = vec![];
        let act = |a: Act| (a.name().to_owned(), a.key().to_owned(), Hit::Do(a), self.can(a, f));
        match m {
            Menu::Tab => items.extend([Act::MarkClip, Act::ClearMarks, Act::AddEdit, Act::Undo, Act::Redo].map(act)),
            Menu::View => {
                for (i, name) in ["Shortcuts", "Mouse", "Agent"].into_iter().enumerate() {
                    // A recording without agent actions has no such row.
                    if i != 2 || !s.lane(2).is_empty() {
                        items.push((name.into(), if self.hidden[i] { "" } else { "✓" }.into(), Hit::Row(i), true));
                    }
                }
            }
            Menu::Clip(_) => items.extend([Act::Speed, Act::Delete].map(act)),
            Menu::Cut(i) => match s.joint(i) {
                Joint::Removed(_) => items.push(("Restore Removed Part".into(), clock(s.restored_time(i)), Hit::Run(R::Restore(i)), true)),
                _ => items.push(("Join Through Edits".into(), String::new(), Hit::Run(R::Join(i)), true)),
            },
            Menu::Event(i) => {
                let h = s.hidden(i);
                let verb = if h { "Show" } else { "Hide" };
                items.push((format!("{verb} this shortcut"), String::new(), Hit::Run(R::Hide(i, false, !h)), true));
                items.push((format!("{verb} every {}", s.actions()[i].keys), String::new(), Hit::Run(R::Hide(i, true, !h)), true));
            }
        }
        let text = items.iter().map(|v| width(&c.p, &v.0, 16.) + width(&c.p, &v.1, 16.)).fold(0., f32::max);
        let wide = if items.iter().all(|v| v.1.chars().count() < 2) { 200f32 } else { 300. }.max(text + 60.);
        let size = vec2(wide, 10. + 36. * items.len() as f32);
        let at = pos.min(r.max - size - vec2(8., 8.)).max(r.min);
        boxed(&c.p, Rect::from_min_size(at, size), 9., POP, 1., POP_LINE);
        for (i, (text, key, h, ok)) in items.into_iter().enumerate() {
            let a = rect(at.x + 5., at.y + 5. + 36. * i as f32, size.x - 10., 36.);
            if ok {
                c.face(a, 7., None);
                c.hit(a, h);
            }
            let p = c.p.with_clip_rect(a);
            label(&p, a.left_center() + vec2(12., 0.), Align2::LEFT_CENTER, text, 16., if ok { INK } else { OFF });
            label(&p, a.right_center() - vec2(12., 0.), Align2::RIGHT_CENTER, key, 16., if ok { DIM } else { OFF });
        }
    }
}
