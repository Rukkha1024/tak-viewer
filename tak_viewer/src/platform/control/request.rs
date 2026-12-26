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
    pub select: Option<String>,
    pub range: Option<[i64; 2]>,
    #[serde(default)]
    pub clear_range: bool,
    pub tab: Option<usize>,
    pub view: Option<usize>,
    pub if_tab: Option<u64>,
    pub if_window: Option<String>,
}

impl Request {
    pub fn kind(&self) -> Kind {
        if self.is_state() {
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
        self.frame.is_none()
            && self.select.is_none()
            && self.range.is_none()
            && !self.clear_range
            && self.tab.is_none()
            && self.tab_id.is_none()
            && self.view.is_none()
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.id.as_ref().is_some_and(|s| s.trim().is_empty() || s.len() > 128) {
            return Err("요청 번호는 1~128바이트로 적어 주세요.".into());
        }
        if self.lookup && (self.id.is_none() || !self.is_state()) {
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
