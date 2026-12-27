//! The words of an edit that was refused, in plain Korean. The one place for them: a file on
//! this computer, a file on a server and the commands show the same sentence.
use super::EditError;
use std::fmt;

/// Also true before any edit, when only opening again helps.
pub const SOURCE_CHANGED: &str = "파일을 연 뒤 원본이 바뀌었거나 옮겨졌어요. File → Save As…로 새 이름에 저장하면 편집한 내용을 모두 남길 수 있어요. 편집한 것이 없으면 다시 열어 주세요.";

/// The short reasons that the calculations give, and what a person reads.
const REASONS: [(&str, &str); 24] = [
    ("non-finite input", "점 좌표에 쓸 수 없는 값이 있어요."),
    ("non-finite result", "계산한 좌표를 쓸 수 없어요."),
    ("non-finite filtering result", "계산한 좌표를 쓸 수 없어요."),
    ("result exceeds float32 range", "계산한 좌표가 너무 커요."),
    ("gap not wholly inside selection", "빈 구간 전체가 선택 범위에 들어와야 해요."),
    ("gap exceeds Max. Gap Size", "빈 구간이 Max. Gap Size보다 길어요."),
    ("boundary gap has no two-sided anchors", "빈 구간 앞과 뒤에 점이 있어야 해요."),
    ("marker layout is not verified for editing", "이 마커 기록의 형식은 편집할 수 없어요."),
    ("missing spline anchors", "빈 구간 앞과 뒤에 점이 있어야 해요."),
    ("no measured marker relation for some frames", "다른 마커로 위치를 계산할 수 없는 프레임이 있어요."),
    ("fewer than three contiguous samples", "이어진 점이 세 개 이상 있어야 해요."),
    ("Selected marker is not in the active document", "선택한 마커가 이 파일에 없어요."),
    ("Select at least one marker", "마커를 하나 이상 선택해 주세요."),
    ("Target is not in the active document", "바꿀 마커가 이 파일에 없어요."),
    ("Fill Selected requires a range", "채울 프레임 범위를 선택해 주세요."),
    ("Pattern Based requires a valid frame rate", "파일의 프레임 속도를 확인할 수 없어요."),
    ("Pattern Based could not allocate observations", "기록이 커서 채우기에 필요한 메모리를 확보할 수 없어요."),
    ("Pattern Fill Everything is disabled", "Pattern Based에서는 Fill Everything을 쓸 수 없어요."),
    ("Max. Gap Size must be positive", "Max. Gap Size에 1 이상의 정수를 써 주세요."),
    ("No marker tracks selected", "마커 줄을 선택해 주세요."),
    ("Smoothing this scope requires a range", "프레임 범위를 선택해 주세요."),
    ("Require finite 0 < cutoff < sampling rate / 2", "Max. Freq는 0보다 크고 프레임 속도의 절반보다 작아야 해요."),
    ("Save cancelled", "저장을 취소했어요."),
    ("TAKM Comment journal exceeds the byte limit", "Comment가 너무 많아 저장할 수 없어요."),
];

/// What a person reads for a reason of a calculation. Other text is for people already.
pub fn edit_reason(reason: &str) -> &str {
    REASONS.iter().find(|(short, _)| *short == reason).map_or(reason, |(_, words)| words)
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnverifiedMarkers(count) => return write!(f, "마커 기록 {count}개를 확인할 수 없어 바꿀 수 없어요."),
            Self::Other(reason) => edit_reason(reason),
            Self::FileChangedOnDisk => SOURCE_CHANGED,
            Self::NotLoaded => "파일을 먼저 열어 주세요.",
            Self::AlreadyLoaded => "이 파일은 이미 열려 있어요.",
            Self::StaleRevision | Self::BeforeMismatch => "파일이나 편집 내용이 바뀌었어요. 다시 시도해 주세요.",
            Self::WrongDocument => "이 파일에 적용할 수 없어요.",
            Self::DuplicateUid => "마커 번호가 겹쳐요.",
            Self::DuplicateLabel | Self::AmbiguousLabel => "같은 라벨이 여러 개 있어요.",
            Self::MissingDeclaration => "붙일 라벨을 찾을 수 없어요.",
            Self::InvalidRange | Self::InvalidFrameOrder => "선택한 프레임 범위를 확인해 주세요.",
            Self::UnsupportedLayout => "이 마커 기록의 형식은 편집할 수 없어요.",
            Self::NoChange => "바꿀 내용이 없어요.",
        })
    }
}
impl std::error::Error for EditError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_words_for_a_person() {
        for error in [EditError::NotLoaded, EditError::AlreadyLoaded, EditError::StaleRevision, EditError::WrongDocument,
            EditError::DuplicateUid, EditError::DuplicateLabel, EditError::MissingDeclaration, EditError::AmbiguousLabel,
            EditError::InvalidFrameOrder, EditError::InvalidRange, EditError::BeforeMismatch, EditError::UnsupportedLayout,
            EditError::UnverifiedMarkers(3), EditError::NoChange, EditError::FileChangedOnDisk] {
            let words = error.to_string();
            assert!(words.ends_with("요.") && !words.contains(&format!("{error:?}")), "{error:?}: {words}");
        }
        for (reason, words) in REASONS {
            assert_eq!(EditError::Other(reason.into()).to_string(), words);
            assert_eq!(edit_reason(words), words, "wrapped once more it stays");
        }
        assert_eq!(EditError::Other("디스크가 가득 찼어요.".into()).to_string(), "디스크가 가득 찼어요.");
    }

    /// Reasons in the code of the edits, without its tests: `Other("…"`, `Err("…"`, `Some("…"`,
    /// `reason: "…"` and so on, English and more than one word.
    fn reasons_in_code() -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        for file in ["edit/fill.rs", "edit/fill/document_fill.rs", "edit/smooth.rs", "edit/label.rs", "edit/delete.rs", "edit/document.rs",
            "edit/document/definitions.rs", "edit/load.rs", "edit/source.rs", "edit/rescue.rs", "edit/save.rs", "edit/save/streaming.rs", "signal.rs"] {
            let text = std::fs::read_to_string(root.join(file)).unwrap_or_else(|error| panic!("{file}: {error}")).replace("\r\n", "\n");
            let (mut code, mut rest) = (String::new(), text.as_str());
            while let Some(at) = rest.find("#[cfg(test)]\nmod ") {
                code += &rest[..at];
                let tests = &rest[at..];
                let end = if tests.lines().nth(1).unwrap().ends_with(';') { ";\n" } else { "\n}\n" };
                rest = tests.find(end).map_or("", |at| &tests[at + end.len()..]);
            }
            code += rest;
            // The device graphs use the rest of this file and have words of their own.
            let code = if file == "signal.rs" {
                let from = &code[code.find("pub fn lowpass_full_mirror(").unwrap()..];
                &from[..from.find("\n}\n").unwrap()]
            } else { &code };
            for start in ["Other(", "error(", "Err(", "Some(", "ok_or(", "reason: "] {
                for (at, _) in code.match_indices(start) {
                    let Some(rest) = code[at + start.len()..].trim_start().strip_prefix('"') else { continue };
                    let reason = &rest[..rest.find('"').unwrap()];
                    if reason.is_ascii() && reason.contains(' ') { found.push(reason.to_owned()); }
                }
            }
        }
        found
    }

    /// A reason changed or added in the calculations would reach the person in English.
    #[test]
    fn the_reasons_of_the_calculations_and_their_words_stay_together() {
        let code = reasons_in_code();
        for (reason, _) in REASONS { assert!(code.iter().any(|text| text == reason), "no code gives this reason any more: {reason}"); }
        let bare: Vec<_> = code.iter().filter(|text| edit_reason(text) == text.as_str()).collect();
        assert_eq!(bare, Vec::<&String>::new());
    }
}
