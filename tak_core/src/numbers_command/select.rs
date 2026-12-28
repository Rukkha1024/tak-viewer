//! Resolve marker filters in file order and measurement operands in caller order.
use crate::cli_args::{CommandError, CommandError::Argument};
use crate::tak::{uid_hex, Take};

pub(super) fn indices(
    take: &Take,
    text: Option<&str>,
    count: Option<usize>,
) -> Result<Vec<usize>, CommandError> {
    let tracks = &take.trajectories;
    let Some(text) = text else {
        return Ok(if count.is_some() { Vec::new() } else { (0..tracks.len()).collect() });
    };
    let literal = |s: &str| tracks.iter().any(|t| t.name == s);
    // A filter can be one complete name containing commas. Measurements always
    // have multiple operands; use the UID for any operand containing a comma.
    let tokens = if count.is_none() && literal(text) {
        vec![text]
    } else {
        text.split(',').collect::<Vec<_>>()
    };
    if let Some(n) = count {
        if tokens.len() != n {
            return Err(Argument(format!("마커를 {n}개 지정해 주세요. ({text})")));
        }
    }
    let mut result = Vec::new();
    for token in tokens {
        let name = if literal(token) { token } else { token.trim() };
        if name.is_empty() {
            return Err(Argument(format!("마커 이름이 비어 있어요. ({text})")));
        }
        let uid = name.strip_prefix("uid:").filter(|_| !literal(name));
        let start = result.len();
        result.extend(tracks.iter().enumerate().filter_map(|(i, track)| {
            let matched = match uid {
                Some(hex) => uid_hex(&track.uid).eq_ignore_ascii_case(hex),
                None => track.name == name,
            };
            matched.then_some(i)
        }));
        if result.len() == start {
            return Err(Argument(format!("마커가 없어요. ({name}) --dump FILE OUT.json에서 trajectories[].name을 확인해 주세요.")));
        }
        if result.len() > start + 1 && (count.is_some() || uid.is_some()) {
            return Err(Argument(format!("마커가 여러 개예요. 하나만 지정해 주세요. ({name})")));
        }
    }
    if count.is_none() {
        result.sort_unstable();
        result.dedup();
    }
    Ok(result)
}
