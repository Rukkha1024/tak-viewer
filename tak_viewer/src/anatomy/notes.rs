//! Checks of the marker names, for commands. The user wants no lines about them in the window.
pub(crate) struct Notes<'a> {
    pub head_beyond_neck_m: f64,
    pub low_pelvis: bool,
    pub wrong_order: &'a [(&'static str, &'static str)],
}

impl Notes<'_> {
    pub fn labels(&self) -> impl Iterator<Item = String> + '_ {
        [
            (self.head_beyond_neck_m > 0.030).then_some("머리 앞뒤 마커 이름을 확인하세요"),
            self.low_pelvis.then_some("골반 마커가 낮게 붙은 것 같습니다"),
        ].into_iter().flatten().map(str::to_owned).chain(self.wrong_order.iter().map(|(first, second)| {
            format!("static의 마커 이름을 확인하세요 ({first}, {second})")
        }))
    }
}

#[test]
fn anatomy_notes_follow_the_threshold_and_include_each_static_pair() {
    let mut notes = Notes { head_beyond_neck_m: 0.030, low_pelvis: false, wrong_order: &[] };
    assert_eq!(notes.labels().count(), 0);
    notes.head_beyond_neck_m = 0.031;
    notes.low_pelvis = true;
    notes.wrong_order = &[("C7", "T10"), ("LASI", "LPSI")];
    assert_eq!(notes.labels().collect::<Vec<_>>(), [
        "머리 앞뒤 마커 이름을 확인하세요",
        "골반 마커가 낮게 붙은 것 같습니다",
        "static의 마커 이름을 확인하세요 (C7, T10)",
        "static의 마커 이름을 확인하세요 (LASI, LPSI)",
    ]);
}
