//! Agent-only numerical bridge: JSON input/output on stdin/stdout. Never used by the viewer.
//! A case holds one filter or, in `steps`, a whole chain. Gaps are null in both directions.
use std::io::{self, Read};
use tak_core::signal::{self, Step};

fn number(case: &serde_json::Value, key: &str) -> f64 {
    case[key].as_f64().unwrap()
}

fn step(case: &serde_json::Value) -> Step {
    let order = case["order"].as_u64().unwrap_or(4) as usize;
    let zero_phase = case["zero_phase"].as_bool().unwrap_or(true);
    match case["kind"].as_str().unwrap() {
        "lp" => Step::LowPass {
            cutoff_hz: number(case, "low"),
            order,
            zero_phase,
        },
        "hp" => Step::HighPass {
            cutoff_hz: number(case, "low"),
            order,
            zero_phase,
        },
        "bp" => Step::BandPass {
            low_hz: number(case, "low"),
            high_hz: number(case, "high"),
            order,
            zero_phase,
        },
        "bs" => Step::BandStop {
            low_hz: number(case, "low"),
            high_hz: number(case, "high"),
            order,
            zero_phase,
        },
        "demean" => Step::Demean,
        "rect" => Step::Rectify,
        "rms" => Step::MovingRms {
            window_ms: number(case, "window"),
        },
        other => panic!("unknown step {other}"),
    }
}

fn main() {
    let mut text = String::new();
    io::stdin().read_to_string(&mut text).unwrap();
    let input: serde_json::Value = serde_json::from_str(&text).unwrap();
    let cases = input["cases"].as_array().unwrap();
    let mut output = Vec::new();
    for case in cases {
        let fs = case["fs"].as_f64().unwrap();
        let x: Vec<f64> = case["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap_or(f64::NAN))
            .collect();
        let mut skipped_runs = 0;
        let y = if case["kind"] == "notch" {
            let f = signal::notch(number(case, "low"), number(case, "q"), fs).unwrap();
            let zero_phase = case["zero_phase"].as_bool().unwrap_or(true);
            signal::apply_filter(&x, &f, zero_phase).unwrap().unwrap()
        } else {
            let steps: Vec<Step> = match case["steps"].as_array() {
                Some(steps) => steps.iter().map(step).collect(),
                None => vec![step(case)],
            };
            let done = signal::process(&x, fs, &steps).unwrap();
            skipped_runs = done.skipped_runs;
            done.values
        };
        output.push(serde_json::json!({"id":case["id"],"output":y,"skipped_runs":skipped_runs}));
    }
    println!("{}", serde_json::json!({"cases":output}));
}
