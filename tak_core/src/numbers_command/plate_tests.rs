use super::{export, parse};
use crate::cli_args::CommandError;
use crate::test_support::{args, TempDir};
use crate::view_data::ViewData;
use serde_json::{json, Value};

/// Frame 10 of a take with 200 N on plate 1 and nothing on plate 2.
fn row(words: &[&str]) -> Result<Value, CommandError> {
    let dir = TempDir::new("numbers_plates");
    let path = dir.join("plates.tak");
    std::fs::write(&path, crate::sample_tak::reversed_plate_take(false)).unwrap();
    let data = ViewData::build(crate::tak::read_take(&path).unwrap());
    let input = args(&[&["plates.tak", "--frames", "10"], words].concat());
    let (_, options) = parse(&input).unwrap();
    let plates = crate::numbers_plates::prepare(&data, options.combine.as_ref().unwrap(), options.minimum_force)?;
    let mut out = Vec::new();
    export(&data.take, &options, Some(&plates), &mut out)?;
    Ok(serde_json::from_slice(&out).unwrap())
}

#[test]
fn chosen_plates_print_what_their_cells_show() {
    for (words, plates) in [(&["--combine", "2,1"][..], json!([1, 2])), (&["--combine", "1"][..], json!([1]))] {
        let row = row(words).unwrap();
        assert_eq!((&row["plates"], &row["plate_load"]), (&plates, &json!("loaded")));
        let near = |key: &str, want: &[f64]| {
            let got: Vec<f64> = row[key].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            assert!(got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3) && got.len() == want.len(), "{row}");
        };
        near("plate_force", &[0.0, 0.0, 200.0]);
        near("plate_cop_xy_mm", &[-400.0, 0.0]);
    }
    for words in [&["--combine", "2"][..], &["--combine", "1,2", "--minimum-force", "200.5"][..]] {
        let row = row(words).unwrap();
        assert_eq!(row["plate_load"], "no_load");
        assert!(row["plate_force"].is_null() && row["plate_cop_xy_mm"].is_null());
    }
    assert_eq!(row(&["--combine", "1", "--minimum-force", "200"]).unwrap()["plate_load"], "loaded");
}

#[test]
fn an_unknown_plate_names_the_ones_there_are() {
    let Err(CommandError::Argument(why)) = row(&["--combine", "1,7"]) else { panic!("no plate 7") };
    assert!(why.contains("1, 2번"), "{why}");
}

#[test]
fn a_number_on_two_plates_is_refused() {
    let dir = TempDir::new("numbers_plates_twice");
    let path = dir.join("plates.tak");
    std::fs::write(&path, crate::sample_tak::reversed_plate_take(false)).unwrap();
    let mut data = ViewData::build(crate::tak::read_take(&path).unwrap());
    for plate in &mut data.plates { plate.number = 1; }
    for numbers in [&[1][..], &[1, 2]] {
        assert!(matches!(crate::numbers_plates::prepare(&data, numbers, None), Err(CommandError::Argument(_))), "{numbers:?}");
    }
}
