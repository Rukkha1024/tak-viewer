//! Resolve each endpoint against each input, independent of saved window state.
use super::{tak::{Take, TakError}, Options};

#[derive(Debug, Default)]
pub(super) struct Bounds {
    edges: Option<[Edge; 2]>,
    working: Option<(i64, i64)>,
}

#[derive(Debug, Clone, Copy)]
enum Edge { Take, Working, Number(i64) }

impl Bounds {
    pub fn frames(&mut self, text: &str) -> Result<(), String> {
        let bad = || format!("시작:끝을 확인해 주세요. ({text})");
        if let Some((a, b)) = crate::frame_ranges::parse_colon(text) {
            self.edges = Some([Edge::Number(a), Edge::Number(b)]);
            return Ok(());
        }
        let edge = |s: &str| match s {
            "take" => Ok(Edge::Take),
            "working" => Ok(Edge::Working),
            _ => s.parse().map(Edge::Number).map_err(|_| bad()),
        };
        let (a,b) = text.split_once(':').ok_or_else(bad)?;
        let edges = [edge(a)?, edge(b)?];
        if matches!(edges, [Edge::Number(_), Edge::Number(_)]) { return Err(bad()); }
        self.edges = Some(edges);
        Ok(())
    }

    pub fn working(&mut self, text: &str) -> Result<(), String> {
        let bad = || format!("작업 구간을 확인해 주세요. ({text})");
        if self.working.is_some() { return Err(bad()); }
        self.working = Some(crate::frame_ranges::parse_dashed(text).ok_or_else(bad)?);
        Ok(())
    }

    pub fn numeric(&self) -> Result<Option<(i64,i64)>, String> {
        use Edge::*;
        let Some([a,b]) = self.edges else { return Ok(self.working); };
        let get = |edge, end: bool| match edge {
            Take => Ok(None),
            Working => self.working.map(|(x,y)| Some(if end { y } else { x }))
                .ok_or_else(|| "--working-range A-B를 써 주세요.".to_string()),
            Number(n) => Ok(Some(n)),
        };
        let pair = get(a,false)?.zip(get(b,true)?);
        if let Some((x,y)) = pair {
            if x > y { return Err(format!("프레임 순서를 확인해 주세요. ({x}:{y})")); }
        }
        Ok(pair)
    }

    pub fn resolve(&self, options: &Options, take: &Take) -> Result<Options, TakError> {
        let mut result = options.clone();
        let (first,last) = (take.start_frame, take.end_frame);
        if let Some((a,b)) = self.working {
            if a > b || a < first || b > last { return Err(TakError(format!("작업 구간을 확인해 주세요. ({a}-{b}) 허용 범위는 {first}~{last}예요."))); }
        }
        if let Some([a,b]) = self.edges {
            let (x,y) = self.working.unwrap_or((first,last));
            let pick = |e, whole, work| match e {
                Edge::Take => whole, Edge::Working => work, Edge::Number(n) => n,
            };
            result.frames = Some((pick(a,first,x),pick(b,last,y)));
            if let Some((start,end)) = result.frames {
                if start < first || end > last || start > end {
                    return Err(TakError(format!("프레임 범위가 파일을 벗어났어요. ({start}:{end}) 허용 범위는 {first}~{last}예요.")));
                }
            }
        }
        Ok(result)
    }
}

#[test]
fn last_valid_range_wins_in_both_modes() {
    for batch in [false, true] {
        let mut args = ["out.c3d", "--frames", "1:2", "--frames", "3:4", "a.takm"].map(String::from);
        assert_eq!(super::parse_inputs(&args, batch).unwrap().options.frames, Some((3, 4)));
        args[2] = "2:1".into();
        assert!(super::parse_inputs(&args, batch).is_err());
    }
}

#[test]
fn window_labels_and_working_bounds_in_both_modes() {
    for batch in [false,true] {
        for syntax in super::NameSyntax::IN_WINDOW {
            let args = ["out.c3d","--names",syntax.label(),"--frames","working:8",
                "--working-range","2-9","a.takm"].map(String::from);
            let input = super::parse_inputs(&args, batch).unwrap();
            assert_eq!(input.options.names, syntax);
            assert_eq!(input.options.frames, Some((2,8)));
        }
    }
    let mut b = Bounds::default();
    b.frames("take:working").unwrap();
    assert!(b.numeric().is_err());
}
