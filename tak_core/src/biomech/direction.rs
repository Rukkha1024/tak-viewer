//! Names for the directions of the COM graph: AP front-back, ML side to side, UD up-down.
//!
//! The rule reads the pelvis: the horizontal line across LASI and RASI, turned 90 degrees, is the
//! person's front-back line. It names a file axis only when the take keeps to that axis. Otherwise
//! the graph keeps the file's X, Y, Z. Checked on 187 labelled takes:
//! `experiments/biomech_viewer_20261127/m9_axis_rule/`.

use serde::{Deserialize, Serialize};

/// A horizontal axis of the file. Its up axis is Y.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Horizontal {
    X,
    Z,
}

/// Fewer frames with both markers say nothing about a take. The rule was checked from here on.
const MIN_FRAMES: usize = 50;

/// The file axis the person's front-back line follows. The line is averaged over the take, not
/// its arrow, so walking back counts the same. `None`: the line is more than 20 degrees off both
/// axes, or under 60 percent of the frames lie within 30 degrees of the nearer one.
pub fn front_back(lasi: &[[f64; 3]], rasi: &[[f64; 3]]) -> Option<Horizontal> {
    // Doubled angles: opposite arrows are one line.
    let mut line = [0.0; 2];
    let mut near = [0; 2];
    let mut seen = 0;
    for (left, right) in lasi.iter().zip(rasi) {
        // Left to right, turned 90 degrees.
        let [x, z] = [right[2] - left[2], left[0] - right[0]];
        let square = x * x + z * z;
        if !square.is_finite() || square == 0.0 {
            continue;
        }
        seen += 1;
        line[0] += (x * x - z * z) / square;
        line[1] += 2.0 * x * z / square;
        // Within 30 degrees of the axis: the square of its cosine is at least 3/4.
        near[0] += usize::from(x * x >= 0.75 * square);
        near[1] += usize::from(z * z >= 0.75 * square);
    }
    // 0 on file X, 180 on file Z.
    let doubled = line[1].atan2(line[0]).to_degrees().abs();
    let (axis, near) = match doubled {
        ..=40.0 => (Horizontal::X, near[0]),
        140.0.. => (Horizontal::Z, near[1]),
        _ => return None,
    };
    (seen >= MIN_FRAMES && near * 5 >= seen * 3).then_some(axis)
}

/// Where the person faces in one frame, along the named front-back axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Facing {
    /// The plus direction of the lab's C3D files: +X, or minus file Z.
    Along,
    Back,
    /// Over 45 degrees off the axis, or LASI or RASI is missing.
    Turning,
}

/// A shorter stretch between two turns is part of the turn.
const MIN_PASS: usize = 30;

/// The arrow of the pelvis in each frame, against the axis `front_back` found.
pub fn facing(lasi: &[[f64; 3]], rasi: &[[f64; 3]], front_back: Horizontal) -> Vec<Facing> {
    let mut all: Vec<_> = lasi
        .iter()
        .zip(rasi)
        .map(|(left, right)| {
            // Left to right, turned 90 degrees: forward. C3D Y is minus file Z.
            let [x, z] = [right[2] - left[2], left[0] - right[0]];
            let (along, across) = match front_back {
                Horizontal::X => (x, z),
                Horizontal::Z => (-z, x),
            };
            if along != 0.0 && along >= across.abs() {
                Facing::Along
            } else if along != 0.0 && -along >= across.abs() {
                Facing::Back
            } else {
                Facing::Turning
            }
        })
        .collect();
    for stretch in all.chunk_by_mut(|a, b| a == b).filter(|stretch| stretch.len() < MIN_PASS) {
        stretch.fill(Facing::Turning);
    }
    all
}

/// One lane of the COM graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComLane {
    pub name: &'static str,
    /// File axis it shows, 0 = X.
    pub axis: usize,
    /// It shows the file axis with the opposite sign.
    pub minus: bool,
    /// Which axis that is. Empty for a file axis under its own name.
    pub about: &'static str,
}

impl ComLane {
    pub fn value(&self, xyz: [f32; 3]) -> f32 {
        if self.minus {
            -xyz[self.axis]
        } else {
            xyz[self.axis]
        }
    }
}

/// Lanes top to bottom. Named ones have the plus and minus directions of the lab's C3D files:
/// C3D X = file X, C3D Y = minus file Z, C3D Z = file Y. They never depend on where the person
/// faces. Without names: the file's own axes and signs, as in a marker graph.
pub fn com_lanes(front_back: Option<Horizontal>) -> [ComLane; 3] {
    let lane = |name, axis, minus, about| ComLane { name, axis, minus, about };
    let up = lane("UD", 1, false, "UD · C3D Z (file Y)");
    match front_back {
        Some(Horizontal::X) => [
            lane("AP", 0, false, "AP · C3D X"),
            lane("ML", 2, true, "ML · C3D Y (−file Z)"),
            up,
        ],
        Some(Horizontal::Z) => [
            lane("AP", 2, true, "AP · C3D Y (−file Z)"),
            lane("ML", 0, false, "ML · C3D X"),
            up,
        ],
        None => [
            lane("X", 0, false, ""),
            lane("Y", 1, false, ""),
            lane("Z", 2, false, ""),
        ],
    }
}

#[cfg(test)]
mod tests;
