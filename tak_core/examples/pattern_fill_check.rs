//! Reads erased benchmark actions and writes Pattern Based predictions in gap order.
//! Wire format (little endian): PFC1, u32 frames/tracks/gaps/selected, f64 fps,
//! u8 kind per track, u32 selected track indices, u32 track/first/stop per gap,
//! f32 XYZ in frame-major order. Reply: u32 row count and f64 XYZ in gap order.

use std::io::{self, Read, Write};
use tak_core::edit::fill::pattern::{fill, fill_prepared_packet, Gap, Kind, Packet};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn read_u32(input: &mut impl Read) -> io::Result<usize> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes) as usize)
}

pub(crate) fn read_packet(input: &mut impl Read) -> io::Result<Option<Packet>> {
    let mut magic = [0; 4];
    if input.read(&mut magic[..1])? == 0 {
        return Ok(None);
    }
    input.read_exact(&mut magic[1..])?;
    if &magic != b"PFC1" {
        return Err(invalid("unknown pattern check packet"));
    }
    let frames = read_u32(input)?;
    let tracks = read_u32(input)?;
    let gaps_count = read_u32(input)?;
    let selection_count = read_u32(input)?;
    let mut fps = [0; 8];
    input.read_exact(&mut fps)?;
    let fps = f64::from_le_bytes(fps);
    if frames == 0 || tracks == 0 || !fps.is_finite() || fps <= 0.0 {
        return Err(invalid("invalid dimensions or frame rate"));
    }

    let mut kind_bytes = vec![0; tracks];
    input.read_exact(&mut kind_bytes)?;
    let kinds = kind_bytes
        .into_iter()
        .map(|code| match code {
            0 => Ok(Kind::Set),
            1 => Ok(Kind::Additional),
            2 => Ok(Kind::Unlabeled),
            _ => Err(invalid("unknown structural marker kind")),
        })
        .collect::<io::Result<Vec<_>>>()?;
    let selected = (0..selection_count)
        .map(|_| read_u32(input))
        .collect::<io::Result<Vec<_>>>()?;
    if selected.iter().any(|&track| track >= tracks) {
        return Err(invalid("selected marker outside the take"));
    }
    let mut gaps = Vec::with_capacity(gaps_count);
    for _ in 0..gaps_count {
        let track = read_u32(input)?;
        let first = read_u32(input)?;
        let stop = read_u32(input)?;
        if !selected.contains(&track) || first >= stop || stop > frames {
            return Err(invalid("gap outside the selected markers or take"));
        }
        gaps.push(Gap { track, first, stop });
    }

    let size = frames
        .checked_mul(tracks)
        .and_then(|cells| cells.checked_mul(12))
        .ok_or_else(|| invalid("XYZ byte count overflow"))?;
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes)?;
    let points: Vec<_> = bytes
        .chunks_exact(12)
        .map(|point| {
            std::array::from_fn(|axis| {
                let start = axis * 4;
                f64::from(f32::from_le_bytes(
                    point[start..start + 4].try_into().unwrap(),
                ))
            })
        })
        .collect();
    for gap in &gaps {
        if (gap.first..gap.stop).any(|frame| {
            points[frame * tracks + gap.track]
                .iter()
                .any(|value| !value.is_nan())
        }) {
            return Err(invalid("selected gap contains an unerased coordinate"));
        }
    }
    Ok(Some(Packet {
        points: points.into(),
        frames,
        kinds,
        fps,
        gaps,
        selected,
    }))
}

fn main() -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::BufWriter::new(io::stdout().lock());
    while let Some(packet) = read_packet(&mut input)? {
        let prediction = fill(&packet);
        let prepared = fill_prepared_packet(&packet);
        if prepared.len() != prediction.len()
            || prediction.iter().zip(&prepared).any(|(cold, warm)| {
                cold.error.map(f64::to_bits) != warm.error.map(f64::to_bits)
                    || cold.xyz.len() != warm.xyz.len()
                    || cold.xyz.iter().zip(&warm.xyz).any(|(a, b)| a.map(f64::to_bits) != b.map(f64::to_bits))
            })
        {
            return Err(invalid("prepared and unprepared estimates differ by bits"));
        }
        if prediction.len() != packet.gaps.len()
            || prediction
                .iter()
                .zip(&packet.gaps)
                .any(|(result, gap)| result.xyz.len() != gap.stop - gap.first)
        {
            return Err(invalid("prediction does not have one XYZ per gap frame"));
        }
        let count = prediction
            .iter()
            .map(|result| result.xyz.len())
            .sum::<usize>();
        let count = u32::try_from(count).map_err(|_| invalid("too many prediction rows"))?;
        output.write_all(&count.to_le_bytes())?;
        for coords in prediction.iter().flat_map(|result| &result.xyz) {
            for value in coords {
                output.write_all(&value.to_le_bytes())?;
            }
        }
        output.flush()?;
    }
    Ok(())
}
