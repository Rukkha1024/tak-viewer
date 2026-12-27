//! Coordinate-only replay for the named branch. PFL1 embeds one PFC1 packet
//! preceded by a variant byte and JSON metadata (declaration, set names and source UIDs).
//! The reply sends the same XYZ stream as PFC1, with five u64 phase times in ns.
#[path = "pattern_fill_check.rs"]
#[allow(dead_code)]
mod incumbent;

use std::io::{self, Read, Write};
use tak_core::edit::pattern::{long::Variant, replay_press, Prediction, Profile};

#[derive(serde::Deserialize)]
struct Metadata {
    declaration: Option<String>,
    names: Vec<Option<String>>,
    signature_verified: Option<bool>,
    #[serde(default)]
    uids: Vec<String>,
}

fn write_result(out: &mut impl Write, result: &[Prediction]) -> io::Result<()> {
    let count = result.iter().map(|p| p.xyz.len()).sum::<usize>();
    out.write_all(
        &u32::try_from(count)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
            .to_le_bytes(),
    )?;
    for point in result.iter().flat_map(|p| &p.xyz) {
        for value in point {
            out.write_all(&value.to_le_bytes())?;
        }
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    let width = args.next().map_or(1, |arg| arg.parse::<usize>().expect("worker count"));
    assert!((1..=8).contains(&width), "worker count must be 1–8");
    let prepared = args.next().is_some_and(|arg| {
        assert_eq!(arg, "--prepared");
        true
    });
    assert!(args.next().is_none(), "unexpected argument");
    let mut input = io::BufReader::new(io::stdin().lock());
    let mut output = io::BufWriter::new(io::stdout().lock());
    let diagnostics = std::env::var_os("TAK_PATTERN_DIAGNOSTICS").is_some();
    loop {
        let mut header = [0; 9];
        if input.read(&mut header[..1])? == 0 {
            return Ok(());
        }
        input.read_exact(&mut header[1..])?;
        if &header[..4] != b"PFL1" || header[4] > 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unknown named replay header",
            ));
        }
        let variant = if header[4] == 0 {
            Variant::Best
        } else {
            Variant::Conservative
        };
        let size = u32::from_le_bytes(header[5..].try_into().unwrap()) as usize;
        if size > 1_048_576 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "excessive named replay metadata",
            ));
        }
        let mut metadata = vec![0; size];
        input.read_exact(&mut metadata)?;
        let data: Metadata = serde_json::from_slice(&metadata)?;
        let names: Vec<_> = data.names.iter().map(Option::as_deref).collect();
        let packet = incumbent::read_packet(&mut input)?.ok_or(io::ErrorKind::UnexpectedEof)?;
        if data.uids.len() != packet.kinds.len() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "missing source UIDs"));
        }
        let mut profile = Profile::default();
        let declaration = data.declaration.as_deref().filter(|_| data.signature_verified != Some(false));
        let result = replay_press(
            &packet,
            declaration,
            &names,
            &data.uids,
            variant,
            prepared,
            width,
            &mut profile,
        );
        if diagnostics {
            eprintln!(
                "pattern-geometry {} {} {}",
                profile.long.sol_rank_deficient_frames,
                profile.long.astra_collinear_pose_rows,
                profile.long.astra_tied_frames,
            );
        }
        for phase in [
            profile.incumbent,
            profile.long.sol,
            profile.long.astra,
            profile.long.triangles,
            profile.long.envelope_and_join,
        ] {
            output.write_all(&(phase.as_nanos() as u64).to_le_bytes())?;
        }
        write_result(&mut output, &result)?;
        output.flush()?;
    }
}
