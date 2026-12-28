//! Shared by command parsing and window-side validation.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Read,
    View,
    Edit,
    Save,
    Export,
    Open,
    Close,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: Option<String>,
    pub kind: Option<Kind>,
    pub deadline_ms: Option<u64>,
    #[serde(default)]
    pub lookup: bool,
    pub tab_id: Option<u64>,
    pub if_target: Option<u64>,
    pub if_file: Option<usize>,
    pub frame: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub set: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub list_settings: bool,
    pub select: Option<String>,
    pub range: Option<[i64; 2]>,
    #[serde(default)]
    pub clear_range: bool,
    pub tab: Option<usize>,
    pub view: Option<usize>,
    pub if_tab: Option<u64>,
    pub if_window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "edit_rows")]
    pub edit: Option<Box<serde_json::value::RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub save_as: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture: Option<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture_view: Option<std::path::PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_c3d: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_c3d_batch: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub save: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undo: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restore_recording: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub next: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub previous: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub close: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "discard_token")]
    pub discard: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dry_run: bool,
}

// Legacy booleans have no authority. Ask the window for a description of the work at risk.
fn discard_token<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    match serde_json::Value::deserialize(input)? {
        serde_json::Value::Bool(_) => Ok(Some(String::new())),
        serde_json::Value::String(token) => Ok(Some(token)),
        _ => Err(serde::de::Error::custom("버릴 작업의 확인 번호를 적어 주세요.")),
    }
}

// Preserve duplicate keys for the shared row reader. Explicit null is invalid.
fn edit_rows<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Box<serde_json::value::RawValue>>, D::Error> {
    let rows = Box::<serde_json::value::RawValue>::deserialize(input)?;
    if !rows.get().starts_with('[') {
        return Err(serde::de::Error::custom("편집 목록은 배열로 보내 주세요."));
    }
    Ok(Some(rows))
}

impl Request {
    pub fn kind(&self) -> Kind {
        if self.edit.is_some() || self.undo || self.redo || self.record.is_some() || self.restore_recording.is_some() {
            Kind::Edit
        } else if self.picture_path().is_some() || self.export_c3d.is_some() || self.export_c3d_batch.is_some() {
            Kind::Export
        } else if self.save || self.save_as.is_some() {
            Kind::Save
        } else if self.open.is_some() || self.next || self.previous {
            Kind::Open
        } else if self.close || self.exit {
            Kind::Close
        } else if !self.changes_view() && self.set.is_none() {
            Kind::Read
        } else {
            Kind::View
        }
    }

    pub fn prepare(&mut self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.id.get_or_insert_with(|| {
            format!(
                "{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
        });
        self.kind = Some(self.kind());
        self.deadline_ms.get_or_insert_with(|| now_ms() + 4000);
    }

    pub fn check_deadline(&self) -> Result<(), String> {
        if self.deadline_ms.is_some_and(|end| now_ms() >= end) {
            return Err("뷰어 창의 응답 시간이 지났어요.".into());
        }
        Ok(())
    }

    pub fn is_state(&self) -> bool {
        self.kind() == Kind::Read
    }

    fn changes_view(&self) -> bool {
        !(self.frame.is_none()
            && self.select.is_none()
            && self.range.is_none()
            && !self.clear_range
            && self.tab.is_none()
            && self.tab_id.is_none()
            && self.view.is_none())
    }

    pub fn picture_path(&self) -> Option<&std::path::Path> {
        self.picture.as_deref().or(self.picture_view.as_deref())
    }

    pub fn validate(&self) -> Result<(), String> {
        if let Some(path) = self.picture_path() {
            if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("png")) {
                return Err(format!("새 PNG 파일 이름을 적어 주세요. {}", path.display()));
            }
        }
        if self.restore_recording == Some(0) { return Err("녹화 번호는 1부터예요.".into()); }
        let actions = [self.changes_view(), self.edit.is_some(), self.undo, self.redo,
            self.record.is_some(), self.restore_recording.is_some(),
            self.open.is_some(), self.next, self.previous, self.close, self.exit,
            self.picture.is_some(), self.picture_view.is_some(),
            self.export_c3d.is_some(), self.export_c3d_batch.is_some(),
            self.save, self.save_as.is_some(), self.set.is_some(), self.list_settings];
        if actions.into_iter().filter(|v| *v).count() > 1 {
            return Err("파일이나 편집 명령은 한 번에 하나씩 보내 주세요.".into());
        }
        if self.discard.is_some() && !matches!(self.kind(), Kind::Open | Kind::Close)
            && !matches!(self.set.as_deref(), Some("tab=close" | "overlay=all" | "overlay=2" | "overlay=3"
                | "close=others" | "close=saved" | "close=all")) {
            return Err("--discard는 파일을 바꾸거나 닫을 때만 쓸 수 있어요.".into());
        }
        if self.dry_run && self.edit.is_none() && !matches!(self.kind(), Kind::Save | Kind::Export) {
            return Err("--dry-run은 편집, 저장, 내보내기에만 쓸 수 있어요.".into());
        }
        if self.open.as_ref().is_some_and(|p| p.as_os_str().is_empty())
            || self.save_as.as_ref().is_some_and(|p| p.trim().is_empty()) {
            return Err("파일 경로를 적어 주세요.".into());
        }
        if self.id.as_ref().is_some_and(|s| s.trim().is_empty() || s.len() > 128) {
            return Err("요청 번호는 1~128바이트로 적어 주세요.".into());
        }
        if self.list_settings && (self.if_window.is_some() || self.if_tab.is_some()
            || self.if_target.is_some() || self.if_file.is_some()) {
            return Err("설정 목록은 창에 연결하지 않아요. 창이나 파일 확인 옵션을 빼 주세요.".into());
        }
        if self.lookup && (self.id.is_none() || !self.is_state() || self.list_settings) {
            return Err("결과를 조회할 때는 요청 번호를 쓰고 변경 명령은 빼 주세요.".into());
        }
        if self.kind.is_some_and(|k| k != self.kind()) {
            return Err(format!("요청 종류가 맞지 않거나 지원하지 않아요. {:?}", self.kind));
        }
        if self.tab.is_some() && self.tab_id.is_some() {
            return Err("탭 순서와 고유 번호 중 하나만 써 주세요.".into());
        }
        if self.range.is_some() && self.clear_range {
            return Err("--range와 --clear-range 중 하나만 써 주세요.".into());
        }
        if self.tab == Some(0) || self.view == Some(0) {
            return Err("탭과 화면 번호는 0 대신 1부터 써 주세요.".into());
        }
        if let Some(names) = &self.select {
            if !names.is_empty() && names.split(',').any(|s| s.trim().is_empty()) {
                return Err(format!("--select 값에 빈 마커 이름이 있어요. {names}"));
            }
        }
        Ok(())
    }
}
