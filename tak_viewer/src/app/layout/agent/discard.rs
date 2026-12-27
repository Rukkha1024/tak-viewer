//! Consent to discard exactly the work visible in a window-state receipt.
use crate::app::{TakViewerApp, View};
use crate::platform::control::Request;
use sha2::{Digest, Sha256};
use serde_json::{json, Value};

#[cfg(test)]
mod tests;

#[test]
fn review_d7c_dirty_overlay_lists_surviving_view_and_last_reference() {
    use crate::app::{dock, egui, views};
    use tak_core::edit::{batch, label::CreationStreams};
    let ctx = egui::Context::default();
    let mut app = TakViewerApp::build(&ctx, None, vec![], None, None);
    app.dock = dock::default_layout_for(&[0, 1]);
    for (slot, path) in ["A.takm", "B.takm"].into_iter().enumerate() {
        let (_, rx) = std::sync::mpsc::channel();
        app.views[slot].show(views::sample_data(path, &["M"]), rx, slot + 1, 1., 0.);
    }
    let input = views::sample_document(&app.views[1].data.as_ref().unwrap().take);
    {
        let mut doc = app.views[1].edit_document.as_ref().unwrap().lock().unwrap();
        let revision = doc.revision();
        doc.install_input(revision, input).unwrap();
        let streams = CreationStreams::from_streams(vec![], vec![]);
        let (patch, _) = batch::prepare_rows(&doc,
            br#"[{"op":"delete","tracks":["M"],"range":[1,2]}]"#, &streams, 1., Default::default()).unwrap();
        doc.apply(&patch.unwrap(), true).unwrap();
    }
    let shared = app.views[1].shared_file().unwrap();
    app.views[0].overlays[0] = Some(views::Overlay::from_shared(shared).unwrap());
    app.active = 0;
    let before = app.live_view(&Request::default(), 0., &ctx).unwrap();
    assert_eq!(before["unsaved"][0]["file"], "B.takm");
    assert_eq!(before["unsaved"][0]["held_elsewhere"], true);
    app.close_view(1);
    assert!(app.dirty_prompt.is_none());
    let after = app.live_view(&Request::default(), 0., &ctx).unwrap();
    assert_eq!(after["unsaved"][0]["file"], "B.takm");
    assert_eq!(after["unsaved"][0]["held_elsewhere"], false);
    assert_eq!(after["unsaved"][0]["markers"], true);
    assert_eq!(after["unsaved"][0]["overlay"], 1);
    assert_eq!(after["tabs"][0]["views"][0]["unsaved"], after["unsaved"]);
    assert_ne!(before["discard_token"], after["discard_token"]);
    let shared = app.views[0].overlays[0].as_mut().unwrap().shared_file().unwrap();
    app.new_layout_tab();
    app.dock = dock::default_layout_for(&[0]);
    app.views[0].show_shared_file(shared, 77, 1., 0.);
    let hidden = app.live_view(&Request::default(), 0., &ctx).unwrap();
    assert_eq!(hidden["unsaved"][0]["held_elsewhere"], true);
    let item = &hidden["tabs"][0]["views"][0]["unsaved"][0];
    assert_eq!(item["file"], "B.takm");
    assert_eq!(item["held_elsewhere"], true);
}

#[derive(Default)]
struct Unsaved {
    hash: Sha256,
    markers: bool,
    comments: bool,
    items: Vec<Value>,
}

impl Unsaved {
    fn token(self) -> Option<String> {
        (self.markers || self.comments).then(|| format!("{:x}", self.hash.finalize())[..24].to_owned())
    }

    fn verify(self, request: &Request) -> Result<(), String> {
        let kind = match (self.markers, self.comments) {
            (true, true) => "마커 편집과 Comment가",
            (true, false) => "마커 편집이",
            (false, true) => "Comment가",
            (false, false) => return if request.discard.is_none() { Ok(()) } else {
                Err("버릴 작업이 없거나 작업이 바뀌었어요. 창 상태를 다시 확인해 주세요.".into())
            },
        };
        let token = self.token().expect("unsaved work");
        if request.discard.as_deref() == Some(token.as_str()) { return Ok(()); }
        Err(format!("{kind} 저장되지 않았어요. 버릴 내용을 확인한 뒤 --discard {token}을 써 주세요."))
    }

    fn add(&mut self, app: &TakViewerApp, tab: Option<u64>, slot: usize, host: &View,
        removal: Removal) -> Result<(), String> {
        self.hash.update(format!("tab={tab:?};slot={slot};"));
        let overlays = host.overlays.iter().enumerate().filter_map(|(i, o)| {
            o.as_ref().map(|o| (Some(i + 1), o.owner()))
        });
        for (overlay, view) in std::iter::once((None, host)).chain(overlays) {
            if !removal.removes(host, overlay) { continue; }
            let tag = view.file_id;
            self.hash.update(format!("file={tag};target={:?};", view.target()));
            let mut markers = false;
            let mut file = None;
            if let Some(session) = &view.edit_document {
                let doc = session.try_lock().map_err(|_| "편집 문서를 사용 중이에요.")?;
                markers = doc.is_dirty();
                file = doc.save_path().map(|p| p.to_owned());
                self.hash.update(format!("{:?}:{:?}:{:?}:{:?};",
                    doc.id(), doc.revision(), doc.saved_revision(), doc.save_path()));
            }
            let status = view.comment_write_state();
            let mut pending = status.0 != 0 || status.2.is_some();
            self.hash.update(format!("comments={status:?};"));
            for event in app.comments.failed.iter().filter(|e| e.0 == tag) {
                pending = true;
                self.hash.update(format!("failed={event:?};"));
            }
            for waiting in app.comments.waiting.iter().filter(|e| e.0 == tag) {
                pending = true;
                self.hash.update(format!("waiting={waiting:?};"));
            }
            for batch in app.comments.batches.iter().filter(|batch| batch.tag == tag) {
                pending = true;
                self.hash.update(format!("batch={:?};", batch.tokens));
            }
            if !markers && !pending { continue; }
            self.markers |= markers;
            self.comments |= pending;
            let surviving = removal.survivors(app, view);
            let path = view.remote.as_ref().map(|r| format!("{}:{}", r.host, r.path))
                .or_else(|| file.as_deref().or_else(|| view.path()).map(|p| p.to_string_lossy().into_owned()));
            self.hash.update(format!("overlay={overlay:?};surviving={surviving};"));
            self.items.push(json!({"file":path, "overlay":overlay, "markers":markers,
                "comments":pending, "held_elsewhere":surviving > 0, "surviving_holders":surviving}));
        }
        Ok(())
    }
}

/// Borrowed identities are used only for membership during one synchronous snapshot.
/// Never hash process addresses. One owner can occur several times inside a removal.
#[derive(Clone, Copy)]
enum Removal<'a> {
    View(&'a View),
    Tab(&'a [View]),
    Overlay(&'a View, Option<usize>),
    Others(&'a View),
    All,
}

impl Removal<'_> {
    fn removes(self, host: &View, overlay: Option<usize>) -> bool {
        match self {
            Self::View(v) => std::ptr::eq(v, host),
            Self::Tab(views) => views.iter().any(|v| std::ptr::eq(v, host)),
            Self::Overlay(v, target) => std::ptr::eq(v, host) && overlay.is_some()
                && (target.is_none() || target == overlay),
            Self::Others(v) => !std::ptr::eq(v, host),
            Self::All => true,
        }
    }

    fn survivors(self, app: &TakViewerApp, view: &View) -> usize {
        if matches!(self, Self::All) { return 0; }
        app.live_views().map(|host| {
            let primary = usize::from(!self.removes(host, None) && view.shares_document(host));
            primary + host.overlays.iter().enumerate().filter(|(i, o)| {
                !self.removes(host, Some(*i + 1))
                    && o.as_ref().is_some_and(|o| view.shares_document(o.owner()))
            }).count()
        }).sum()
    }
}

impl TakViewerApp {
    fn discard_scope(&self, view: Option<(Option<u64>, usize, &View)>) -> Result<Unsaved, String> {
        let mut work = Unsaved::default();
        work.hash.update(self.window.control.as_ref().map(|inbox| inbox.window()).unwrap_or_default());
        if let Some((tab, slot, host)) = view {
            work.hash.update(b"view");
            work.add(self, tab, slot, host, Removal::View(host))?;
        } else {
            work.hash.update(b"exit");
            for (place, host) in self.live_places() {
                work.add(self, place.tab, place.slot, host, Removal::All)?;
            }
        }
        Ok(work)
    }

    pub(in crate::app::layout) fn view_discard_state(
        &self, tab: Option<u64>, slot: usize, view: &View,
    ) -> (Option<String>, Vec<Value>) {
        let Ok(mut work) = self.discard_scope(Some((tab, slot, view))) else { return Default::default() };
        let items = std::mem::take(&mut work.items);
        (work.token(), items)
    }

    pub(in crate::app::layout) fn exit_discard_token(&self) -> Option<String> {
        self.discard_scope(None).ok()?.token()
    }

    fn active_tab_scope(&self) -> Result<Unsaved, String> {
        let mut work = Unsaved::default();
        work.hash.update(b"close-tab");
        work.hash.update(self.window.control.as_ref().map(|inbox| inbox.window()).unwrap_or_default());
        for (slot, host) in self.views.iter().enumerate() {
            work.add(self, self.layout_tabs.active_id(), slot, host, Removal::Tab(&self.views))?;
        }
        Ok(work)
    }

    pub(in crate::app::layout) fn tab_discard_token(&self) -> Option<String> {
        self.active_tab_scope().ok()?.token()
    }

    pub(super) fn check_tab_removal(&self, request: &Request) -> Result<(), String> {
        self.active_tab_scope()?.verify(request)
    }

    pub(super) fn check_live_removal(&self, request: &Request) -> Result<(), String> {
        if let Some(which) = request.set.as_deref().and_then(|s| s.strip_prefix("overlay=")) {
            return self.overlay_scope(which)?.verify(request);
        }
        let scope = (!request.exit).then_some((self.layout_tabs.active_id(), self.active, self.view()));
        self.discard_scope(scope)?.verify(request)
    }

    fn overlay_scope(&self, which: &str) -> Result<Unsaved, String> {
        let target = match which {
            "2" => Some(1), "3" => Some(2), "all" => None,
            _ => return Err(format!("겹쳐 본 파일 번호를 확인해 주세요. {which}")),
        };
        let mut work = Unsaved::default();
        work.hash.update(self.window.control.as_ref().map(|i| i.window()).unwrap_or_default());
        work.hash.update(format!("overlay={which};"));
        work.add(self, self.layout_tabs.active_id(), self.active, self.view(), Removal::Overlay(self.view(), target))?;
        Ok(work)
    }

    pub(in crate::app::layout) fn overlay_tokens(&self) -> Value {
        let token = |which| self.overlay_scope(which).ok()?.token();
        json!({"all":token("all"), "2":token("2"), "3":token("3")})
    }

    fn editor_scope(&self, which: &str) -> Result<Unsaved, String> {
        let mut work = Unsaved::default();
        let removal = match which {
            "all" => Removal::All,
            "others" => Removal::Others(self.view()),
            "saved" => return Ok(work),
            _ => return Err(format!("닫을 범위를 확인해 주세요. {which}")),
        };
        work.hash.update(self.window.control.as_ref().map(|i| i.window()).unwrap_or_default());
        work.hash.update(format!("editors={which};"));
        for (place, host) in self.live_places() {
            if place.tab.is_some() && host.target().is_some() && removal.removes(host, None) {
                work.add(self, place.tab, place.slot, host, removal)?;
            }
        }
        Ok(work)
    }

    pub(in crate::app::layout) fn close_tokens(&self) -> Value {
        let token = |which| self.editor_scope(which).ok()?.token();
        json!({"all":token("all"), "others":token("others"), "saved":null})
    }

    pub(super) fn live_editor_close(&mut self, which: &str, request: &Request,
        ctx: &eframe::egui::Context) -> Result<(), String> {
        let tab = self.layout_tabs.active_id().ok_or("열린 탭이 없어요.")?;
        self.editor_scope(which)?.verify(request)?;
        let before = self.editor_rows();
        if which == "others" && !before.iter().any(|r| (r.tab_id, r.slot) == (tab, self.active)) {
            return Err("남길 파일을 먼저 골라 주세요.".into());
        }
        request.check_deadline()?;
        match which {
            "others" => self.close_other_editors(ctx, tab, self.active),
            "all" => self.close_all_editors(ctx),
            "saved" => {
                let mut rows = self.saved_editor_rows();
                for (id, slot) in rows.iter().map(|r| (r.tab_id, r.slot)).collect::<std::collections::BTreeSet<_>>() {
                    let views = if id == tab { &self.views } else {
                        &self.layout_tabs.tab(id).and_then(|t| t.layout.as_ref()).ok_or("열린 탭이 바뀌었어요.")?.views
                    };
                    if self.discard_scope(Some((Some(id), slot, &views[slot])))?.token().is_some() {
                        rows.retain(|r| (r.tab_id, r.slot) != (id, slot));
                    }
                }
                request.check_deadline()?;
                self.begin_editor_batch(ctx, rows);
            }
            _ => unreachable!(),
        }
        self.finish_live_discard(request, None, ctx)?;
        if self.editor_rows().len() >= before.len() { return Err("닫을 파일이 없어요.".into()); }
        Ok(())
    }
}
