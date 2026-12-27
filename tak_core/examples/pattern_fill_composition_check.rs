//! Replay one composition recipe against neutral fixtures. Header is one JSON
//! line followed by the PFC1 observation packet and any recipe input arrays.
#[path = "pattern_fill_check.rs"]
#[allow(dead_code)]
mod packet_wire;

use std::io::{self, BufRead, Read, Write};
use tak_core::edit::pattern::{
    composition::{
        replay_archived_viewer, replay_bilateral, replay_choice, replay_composition,
        replay_direction, replay_edges, replay_guard, replay_k01_bank, replay_prepared_composition,
        replay_substitution, Metadata, RECIPES,
    },
    Point,
};

#[derive(serde::Deserialize)]
struct Header {
    recipe: String,
    uids: Vec<String>,
    names: Vec<String>,
    segments: Vec<Option<String>>,
    links: Vec<[String; 2]>,
    frame_range: [usize; 2],
    declaration: Option<String>,
    set_marker_names: Vec<Option<String>>,
    #[serde(default)]
    bank: bool,
}

fn points(input: &mut impl Read, count: usize) -> io::Result<Vec<Point>> {
    let mut bytes = vec![0; count * 12];
    input.read_exact(&mut bytes)?;
    Ok(bytes
        .chunks_exact(12)
        .map(|row| {
            std::array::from_fn(|i| {
                f64::from(f32::from_le_bytes(
                    row[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            })
        })
        .collect())
}

fn main() -> io::Result<()> {
    let mut input = io::BufReader::new(io::stdin().lock());
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut line = String::new();
    input.read_line(&mut line)?;
    let header: Header = serde_json::from_str(&line)?;
    let packet = packet_wire::read_packet(&mut input)?.ok_or(io::ErrorKind::UnexpectedEof)?;
    if [
        header.uids.len(),
        header.names.len(),
        header.segments.len(),
        header.set_marker_names.len(),
    ]
    .into_iter()
    .any(|count| count != packet.kinds.len())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "wrong metadata column count",
        ));
    }
    let metadata = Metadata {
        uids: &header.uids,
        names: &header.names,
        segments: &header.segments,
        links: &header.links,
        range: header.frame_range[0]..header.frame_range[1],
        declaration: header.declaration.as_deref(),
        set_names: &header.set_marker_names,
    };
    let rows = packet.gaps.iter().map(|g| g.stop - g.first).sum();
    let result = match header.recipe.as_str() {
        "viewer" => {
            let result = replay_archived_viewer(&packet, &metadata);
            serde_json::to_writer(&mut output, &result.references)?;
            result.xyz
        }
        "n11" => {
            let routed = points(&mut input, rows)?;
            let viewer = points(&mut input, rows)?;
            output.write_all(b"null")?;
            replay_substitution(&packet, &metadata, &routed, &viewer)
        }
        "n06" => {
            let base = points(&mut input, rows)?;
            let proposed = points(&mut input, rows)?;
            let mut flags = vec![0; rows];
            input.read_exact(&mut flags)?;
            let enabled: Vec<_> = flags.into_iter().map(|flag| flag != 0).collect();
            let result = replay_direction(&packet, &metadata, &base, &proposed, &enabled);
            serde_json::to_writer(
                &mut output,
                &serde_json::json!({
                    "reason": result.reason, "prefix": result.prefix,
                }),
            )?;
            result.xyz
        }
        "n12" => {
            let guarded = points(&mut input, rows)?;
            let bilateral = points(&mut input, rows)?;
            let result = replay_edges(&packet, &metadata, &guarded, &bilateral);
            serde_json::to_writer(&mut output, &result.risk_mm)?;
            [
                result.xyz,
                result.rigid,
                result.ridge,
                result.lookup,
                result.joined,
                result.opposite,
            ]
            .concat()
        }
        "n14" => {
            let proposal = points(&mut input, rows)?;
            let guarded = points(&mut input, rows)?;
            let routed = points(&mut input, rows)?;
            let current = points(&mut input, rows)?;
            let viewer = points(&mut input, rows)?;
            let mut risk = vec![0; rows * 8];
            input.read_exact(&mut risk)?;
            let risk: Vec<_> = risk
                .chunks_exact(8)
                .map(|value| f64::from_le_bytes(value.try_into().unwrap()))
                .collect();
            let result = replay_guard(
                &packet,
                &metadata,
                &proposal,
                [&guarded, &routed, &current, &viewer],
                &risk,
            );
            serde_json::to_writer(
                &mut output,
                &[
                    &result.bound_broken,
                    &result.motion_broken,
                    &result.hard_to_trust,
                ],
            )?;
            result.xyz
        }
        "n16" => {
            let bank = RECIPES
                .iter()
                .map(|_| points(&mut input, rows))
                .collect::<io::Result<Vec<_>>>()?;
            let choice = replay_choice(&packet, &metadata, &bank);
            serde_json::to_writer(
                &mut output,
                &serde_json::json!({
                    "eligible": choice.eligible,
                    "recipe": choice.recipe,
                    "position": choice.position_mm,
                    "envelope": choice.envelope_mm,
                    "shape": choice.shape_mm,
                    "flank": choice.flank_mm,
                    "direction": choice.direction_mm,
                    "legal": choice.legal,
                }),
            )?;
            let selected = RECIPES
                .iter()
                .position(|&name| name == choice.recipe)
                .unwrap();
            bank.into_iter().nth(selected).unwrap()
        }
        "n02" => {
            let result = replay_bilateral(&packet, &metadata, header.bank);
            output.write_all(b"null")?;
            [
                result.k01,
                result.best,
                result.astra,
                result.sol,
                result.triangle,
                result.first_triangle,
            ]
            .concat()
        }
        "k01-bank" => {
            let r = replay_k01_bank(&packet, &metadata);
            output.write_all(b"null")?;
            [
                r.geometry,
                r.e1,
                r.e1_rigid,
                r.e1_global,
                r.e1_local,
                r.e1_motion,
                r.c1,
                r.pose_kernel,
            ]
            .concat()
        }
        "composition" | "composition-prepared" => {
            let r = if header.recipe == "composition" {
                replay_composition(&packet, &metadata, 2)
            } else {
                replay_prepared_composition(&packet, &metadata, 2)
            };
            let stages_ms: std::collections::BTreeMap<_, _> = r
                .stages
                .iter()
                .map(|(&name, duration)| (name, duration.as_secs_f64() * 1000.0))
                .collect();
            serde_json::to_writer(
                &mut output,
                &serde_json::json!({
                    "choice": r.selected_recipe, "flags": r.hard_to_trust,
                    "stages_ms": stages_ms, "has_bank": r.bank.is_some(),
                    "retained_bytes": r.retained_bytes,
                }),
            )?;
            let mut points = r.final_xyz;
            if let Some(bank) = r.bank {
                points.extend(bank.into_iter().flatten());
            }
            points
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unknown recipe",
            ))
        }
    };
    output.write_all(b"\n")?;
    for value in result.into_iter().flatten() {
        output.write_all(&(value as f32).to_le_bytes())?;
    }
    output.flush()
}
