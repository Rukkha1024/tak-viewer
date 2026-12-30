//! Force and center of pressure of chosen force plates, as the GRAPH cells of the viewer show them.
use serde_json::{json, Value};

use crate::biomech::cop::Load;
use crate::cli_args::CommandError;
use crate::view_data::{add_up, floor_mm, PlateView, ViewData};

pub(crate) struct Plates {
    numbers: Vec<u32>,
    first_frame: i64,
    loads: Vec<Load>,
}

/// `numbers`: as they stand on the floor. `minimum`: `None` = the value of each plate in the file.
pub(crate) fn prepare(data: &ViewData, numbers: &[u32], minimum: Option<f32>) -> Result<Plates, CommandError> {
    // Exactly one plate for each number, in the order of the numbers.
    let named = numbers.iter().map(|number| {
        let mut found = data.plates.iter().filter(|plate| plate.number == *number);
        found.next().filter(|_| found.next().is_none())
    });
    let Some(plates) = named.collect::<Option<Vec<_>>>() else {
        let there = data.plates.iter().map(|plate| plate.number.to_string()).collect::<Vec<_>>().join(", ");
        return Err(CommandError::Argument(if there.is_empty() {
            "이 파일에는 힘판이 없어요.".into()
        } else {
            format!("힘판 번호를 확인해 주세요. 이 파일의 힘판은 {there}번이에요.")
        }));
    };
    if let Some(plate) = plates.iter().find(|plate| !plate.measures()) {
        return Err(CommandError::Failure(format!("{}번 힘판은 힘의 방향이나 위치를 알 수 없어 계산할 수 없어요.", plate.number)));
    }
    let plates: Vec<(&PlateView, _)> = plates.into_iter().map(|plate| (plate, None)).collect();
    Ok(Plates { numbers: numbers.to_vec(), first_frame: data.start_frame, loads: add_up(&plates, data.start_frame, minimum) })
}

impl Plates {
    pub(crate) fn write_row(&self, frame: i64, row: &mut Value) {
        let load = usize::try_from(frame - self.first_frame).ok().and_then(|at| self.loads.get(at));
        let (state, force, cop) = match load {
            Some(Load::On { force, cop }) => ("loaded", Some(*force), Some(floor_mm(*cop))),
            Some(Load::Light) => ("no_load", None, None),
            _ => ("missing", None, None),
        };
        row["plates"] = json!(self.numbers);
        row["plate_load"] = json!(state);
        row["plate_force"] = json!(force);
        row["plate_cop_xy_mm"] = json!(cop);
    }
}
