use super::super::Device;
use super::*;
use crate::tak::{AnalogChannel, AnalogDevice, DeviceSampling, ForcePlate};

fn orientation(corners: &[u8]) -> Result<[Axis; 3]> {
    let mut span = [0f32; 3];
    let mut sum = [0f64; 3];
    for plate in corners.chunks_exact(48) {
        for (i, s) in span.iter_mut().enumerate() {
            let mut min = f32::INFINITY;
            let mut max = f32::NEG_INFINITY;
            for point in plate.chunks_exact(12) {
                let x = float(&point[i * 4..]);
                if !x.is_finite() {
                    return Err(bad());
                }
                min = min.min(x);
                sum[i] += f64::from(x);
                max = max.max(x);
            }
            *s += max - min;
        }
    }
    Ok(if span[1] < span[0] && span[1] < span[2] {
        [axis(0, false), axis(1, false), axis(2, false)]
    } else if span[0] < span[1] && span[0] < span[2] {
        [axis(1, false), axis(2, false), axis(0, false)]
    } else if span[2] < span[0] && span[2] < span[1] && sum[0] < 0.0 && sum[1] > 0.0 {
        // Lab origin at a plate corner. Sums and the centroid have the same signs.
        crate::c3d::MOTION_BUILDER
    } else {
        VISUAL_3D
    })
}

pub(super) fn decode(
    p: &Params,
    take: &mut Take,
    rows: &[u8],
    stride: usize,
    factor: f32,
) -> Result<(Vec<Device>, [Axis; 3])> {
    let per = word(p.bytes, 4)?;
    let dim = word(p.bytes, 18)?;
    let n = if p.field("ANALOG.USED").is_ok() {
        p.short("ANALOG.USED")?
    } else {
        0
    };
    let plates = if p.field("FORCE_PLATFORM.USED").is_ok() {
        p.short("FORCE_PLATFORM.USED")?
    } else {
        0
    };
    if n * dim != per || n > 0 && dim == 0 || plates * 6 > n {
        return Err(bad());
    }
    if n == 0 {
        return Ok((vec![], VISUAL_3D));
    }
    let rate = p.real("ANALOG.RATE")? as f64;
    let names = p.strings("ANALOG.LABELS")?;
    let units = p.strings("ANALOG.UNITS")?;
    if names.len() != n
        || units.len() != n
        || !rate.is_finite()
        || rate <= 0.
        || (rate - take.frame_rate * dim as f64).abs() > rate * 0.001
    {
        return Err(bad());
    }
    let mut used = vec![false; n];
    let mut groups = vec![];
    let mut axes = VISUAL_3D;
    if plates > 0 {
        let corners = p.data("FORCE_PLATFORM.CORNERS", 4)?;
        let map = p.data("FORCE_PLATFORM.CHANNEL", 2)?;
        let kinds = p.data("FORCE_PLATFORM.TYPE", 2)?;
        if corners.len() != 48 * plates || map.len() != 12 * plates || kinds.len() != 2 * plates {
            return Err(bad());
        }
        axes = orientation(corners)?;
        for i in 0..plates {
            if word(kinds, 2 * i)? != 2 {
                return Err(bad());
            }
            let mut channels = vec![];
            for j in 0..6 {
                let c = word(map, 12 * i + 2 * j)?.checked_sub(1).ok_or_else(bad)?;
                if c >= n || used[c] {
                    return Err(bad());
                }
                used[c] = true;
                channels.push(c);
            }
            let points = std::array::from_fn(|j| position(&corners[48 * i + 12 * j..][..12], axes, factor));
            let name = format!("Force Plate {}", i + 1);
            take.plates.push(ForcePlate {
                name: name.clone(),
                corners: points,
                ..Default::default()
            });
            groups.push((name, channels, Some(points)));
        }
    }
    let other: Vec<_> = (0..n).filter(|&c| !used[c]).collect();
    if !other.is_empty() {
        // ViewData pairs plate i with device i. Export sorts non-plate devices first.
        groups.push(("Analog".into(), other, None))
    }
    let mut devices = vec![];
    for (name, indices, corners) in groups {
        let order = if corners.is_some() {
            devices.iter().filter(|d: &&Device| d.corners.is_some()).count() + 1
        } else {
            1
        } as u32;
        let mut device = Device {
            order,
            rate_hz: rate,
            samples_per_frame: dim,
            corners,
            channels: vec![],
        };
        let mut channels = vec![];
        for (j, c) in indices.into_iter().enumerate() {
            let scale = if corners.is_none() {
                1.
            } else if j < 3 {
                -1.
            } else {
                -factor
            };
            let mut values = Vec::new();
            for row in rows.chunks_exact(stride) {
                for sample in row[stride - per * 4..].chunks_exact(n * 4) {
                    values.push(float(&sample[c * 4..]) / scale)
                }
            }
            let label = names[c].strip_suffix(&order.to_string()).unwrap_or(&names[c]);
            device.channels.push((
                label.into(),
                if corners.is_some() && j >= 3 {
                    "N m".into()
                } else {
                    units[c].clone()
                },
            ));
            channels.push(AnalogChannel {
                name: names[c].clone(),
                kind: "FloatChannel".into(),
                dim,
                frames: (take.start_frame as u32..=take.end_frame as u32)
                    .collect::<Vec<_>>()
                    .into(),
                values: values.into(),
            });
        }
        devices.push(device);
        take.analog.push(AnalogDevice { channels });
        take.device_names.push(Some(name));
        take.device_sampling.push(Some(DeviceSampling {
            rate_hz: rate,
            samples_per_frame: dim,
        }));
    }
    Ok((devices, axes))
}
