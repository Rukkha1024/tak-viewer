//! Lab Type-2 force plates. Invoke after plate data has been requested on a worker.

use crate::geom::vec3d::{add, cross, dot, scale, stored, sub};
use crate::tak::channels::{channel_dim, decode_analog_channel, iter_channel_inventory};
use crate::tak::{nodes, AnalogChannel, AnalogDevice, DeviceSampling};
use std::collections::HashSet;
use std::sync::Arc;

use super::inputs::{
    BiomechResult, MissingPlateBlocks, PlateSource, Provenance, RateSeries, SampleClock, Series,
    VariableOwner, VariableResult, VariableSeries,
};
use super::registry::{ComputeKey, PlateProduct, PlateScope, VARIABLES};

const POINT_RATE_HZ: f64 = 100.0;
const ANALOG_RATE_HZ: f64 = 1000.0;
const STORAGE_WIDTH: usize = 16;
const THRESHOLD_N: f64 = -10.0;
const MISSING_FRAME_PREVIEW: usize = 5;
pub(crate) const COMPONENTS: [(&str, &str); 6] = [
    ("Fx", "N"),
    ("Fy", "N"),
    ("Fz", "N"),
    ("Mx", "N m"),
    ("My", "N m"),
    ("Mz", "N m"),
];

type Vector = [f64; 3];
const MISSING: Vector = [f64::NAN; 3];

#[derive(Clone, Copy, Debug)]
pub struct PointRange {
    pub rate_hz: f64,
    pub first_frame: i64,
    pub last_frame: i64,
}

/// Raw, structurally matched device data. Use `compute_from_streams` to bind streams by UID.
pub struct PlateInput<'a> {
    pub source: PlateSource,
    pub corners_tak_m: [[f32; 3]; 4],
    pub sampling: DeviceSampling,
    pub trailer_multiple: usize,
    pub use_world_origin: bool,
    pub electrical_origin_m: [f64; 3],
    pub descriptors: [(&'a str, &'a str); 6],
    pub analog: &'a AnalogDevice,
}

/// Horizontal rectangle in C3D LAB coordinates. Coordinates and lengths use metres.
#[derive(Clone, Copy, Debug)]
pub struct FloorFrame {
    pub origin_c3d_m: [f64; 3],
    pub x_c3d: [f64; 3],
    pub y_c3d: [f64; 3],
    pub size_m: [f64; 2],
}

impl FloorFrame {
    pub fn project_c3d(&self, point: [f64; 3]) -> [f64; 2] {
        let offset = sub(point, self.origin_c3d_m);
        [dot(offset, self.x_c3d), dot(offset, self.y_c3d)]
    }
}

#[derive(Clone, Debug)]
pub struct PlateFloor {
    pub owner: VariableOwner,
    pub frame: Result<FloorFrame, String>,
}

#[derive(Clone, Debug)]
pub struct CopResult {
    pub result: BiomechResult,
    pub floors: Vec<PlateFloor>,
}

/// Strict adapter for the existing TAK `Nodes.dat` and `Channels.dat` streams.
/// Device order comes from the node. Each channel is bound by device UID and channel index.
/// `combine`: orders of the plates to add up. `None` = both plates of a take with exactly two.
pub fn compute_from_streams(
    nodes: &[u8],
    channels: &[u8],
    range: PointRange,
    combine: Option<&[u32]>,
) -> Result<CopResult, String> {
    let clock = Clock::new(range)?;
    let devices = nodes::biomech_device_nodes(nodes).map_err(|err| err.0)?;
    let inventory = iter_channel_inventory(channels).map_err(|err| err.0)?;
    let mut raw = Vec::new();
    for meta in &devices {
        let name = &meta.geometry.name;
        let reason = |why: &str| format!("{name}: {why}");
        let order = meta
            .order
            .ok_or_else(|| reason("Forceplate order is missing or invalid"))?;
        let source = PlateSource {
            uid: meta.uid,
            order,
            name: name.clone(),
        };
        let input = (|| {
            let sampling = meta
                .sampling
                .ok_or("Forceplate sampling metadata is missing or invalid")?;
            let origin = meta
                .electrical_origin
                .ok_or("Forceplate electrical origin is missing or invalid")?;
            let (trailer_multiple, descriptors) =
                meta.descriptors.as_ref().map_err(String::as_str)?;
            let mut found = inventory
                .iter()
                .filter(|record| record.uid == meta.uid && record.name.starts_with("AnalogChannel"))
                .collect::<Vec<_>>();
            found.sort_unstable_by_key(|record| record.name.as_str());
            if found.len() != 6
                || found.iter().enumerate().any(|(index, record)| {
                    record.name != format!("AnalogChannel{index}") || record.dim() != STORAGE_WIDTH
                })
            {
                return Err(String::from(
                    "Expected six uniquely mapped 16-slot forceplate channels",
                ));
            }
            let descriptors = descriptors
                .iter()
                .map(|(label, unit)| (label.as_str(), unit.as_str()))
                .collect::<Vec<_>>()
                .try_into()
                .map_err(|_| "Expected six forceplate channel descriptors")?;
            let channels = found
                .into_iter()
                .map(|record| decode_analog_channel(channels, record))
                .collect::<crate::tak::Result<_>>()
                .map_err(|err| err.0)?;
            Ok((
                sampling,
                origin,
                *trailer_multiple,
                descriptors,
                AnalogDevice { channels },
            ))
        })();
        raw.push((source, meta, input));
    }
    let prepared = raw
        .iter()
        .map(|(source, meta, input)| {
            let plate = input.as_ref().map_err(Clone::clone).and_then(
                |(sampling, electrical_origin_m, trailer_multiple, descriptors, analog)| {
                    prepare(
                        clock,
                        &PlateInput {
                            source: source.clone(),
                            corners_tak_m: meta.geometry.corners,
                            sampling: *sampling,
                            trailer_multiple: *trailer_multiple,
                            use_world_origin: meta.use_world_origin,
                            electrical_origin_m: *electrical_origin_m,
                            descriptors: *descriptors,
                            analog,
                        },
                    )
                },
            );
            (source, plate)
        })
        .collect();
    compute_prepared(clock, prepared, combine)
}

/// Compute from immutable core plate data. Refusals accompany variables, and gaps accompany grids.
/// `combine`: see `compute_from_streams`.
pub fn compute(
    range: PointRange,
    inputs: &[PlateInput<'_>],
    combine: Option<&[u32]>,
) -> Result<CopResult, String> {
    let clock = Clock::new(range)?;
    let prepared = inputs
        .iter()
        .map(|input| (&input.source, prepare(clock, input)))
        .collect();
    compute_prepared(clock, prepared, combine)
}

#[derive(Clone, Copy)]
struct Clock {
    point: SampleClock,
    analog: SampleClock,
    frames: usize,
    first: u32,
}

impl Clock {
    fn new(range: PointRange) -> Result<Self, String> {
        if range.rate_hz != POINT_RATE_HZ {
            return Err("Forceplate calculations are validated for 100 Hz point data".into());
        }
        let first = u32::try_from(range.first_frame).map_err(|_| "Invalid first TAK frame")?;
        let last = u32::try_from(range.last_frame).map_err(|_| "Invalid last TAK frame")?;
        let frames = last
            .checked_sub(first)
            .map(|count| u64::from(count) + 1)
            .and_then(|count| usize::try_from(count).ok())
            .ok_or("Invalid TAK frame range")?;
        let stride = (ANALOG_RATE_HZ / POINT_RATE_HZ) as usize;
        if frames > isize::MAX as usize / stride / 3 / std::mem::size_of::<f32>() {
            return Err("Forceplate sample range is too large".into());
        }
        let point = SampleClock {
            rate_hz: range.rate_hz,
            first_frame: range.first_frame,
            samples_per_point_frame: 1,
        };
        let analog = SampleClock {
            rate_hz: ANALOG_RATE_HZ,
            samples_per_point_frame: stride,
            ..point
        };
        Ok(Self {
            point,
            analog,
            frames,
            first,
        })
    }

    fn series(self, components: usize) -> RateSeries {
        RateSeries {
            analog: Series::with_capacity(
                self.analog,
                components,
                self.frames * self.analog.samples_per_point_frame,
            ),
            point: Series::with_capacity(self.point, components, self.frames),
        }
    }
}

struct PreparedPlate<'a> {
    geometry: Geometry,
    channels: &'a [AnalogChannel; 6],
    next_rows: [usize; 6],
}

pub(crate) const KNOWN_POLARITY: [&str; 3] = ["AMTI 12361R", "AMTI 10820M", "Bertec 0"];

fn known_polarity(name: &str) -> bool {
    KNOWN_POLARITY.contains(&name)
}

pub(crate) fn display_profile(meta: &nodes::PlateDeviceMetadata) -> bool {
    let Ok((slots, channels)) = &meta.descriptors else { return false };
    known_polarity(&meta.geometry.name)
        && meta.use_world_origin && meta.electrical_origin == Some([0.0; 3])
        && meta.sampling.is_some_and(|s| s.samples_per_frame == *slots)
        && channels.iter().map(|(label, unit)| (label.as_str(), unit.as_str())).eq(COMPONENTS)
}

fn prepare<'a>(clock: Clock, input: &PlateInput<'a>) -> Result<PreparedPlate<'a>, String> {
    if !known_polarity(&input.source.name) {
        return Err("Forceplate model is outside the validated polarity profile".into());
    }
    if input.descriptors != COMPONENTS {
        return Err("Forceplate channel labels or units differ from the validated profile".into());
    }
    let stride = clock.analog.samples_per_point_frame;
    if input.sampling.rate_hz != clock.analog.rate_hz
        || input.sampling.samples_per_frame != stride
        || input.trailer_multiple != stride
    {
        return Err("Forceplate needs 1000 Hz analog data and two matching declarations of the point-to-analog ratio".into());
    }
    if !input.use_world_origin || input.electrical_origin_m != [0.0; 3] {
        return Err("Forceplate needs UseWorldOrigin and zero electrical origin offset".into());
    }
    let corners = input
        .corners_tak_m
        .map(|[x, y, z]| [f64::from(x), -f64::from(z), f64::from(y)]);
    let geometry = Geometry::new(corners, input.electrical_origin_m)?;
    let Ok(channels) = <&[AnalogChannel; 6]>::try_from(input.analog.channels.as_slice()) else {
        return Err("Forceplate needs six raw channels".into());
    };
    for (index, raw) in channels.iter().enumerate() {
        let (label, _) = COMPONENTS[index];
        if raw.name != format!("AnalogChannel{index}")
            || raw.dim != STORAGE_WIDTH
            || channel_dim(&raw.kind) != Some(STORAGE_WIDTH)
            || raw.frames.len().checked_mul(STORAGE_WIDTH) != Some(raw.values.len())
            || raw.frames.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(format!("Forceplate {label} channel layout is invalid"));
        }
    }
    Ok(PreparedPlate::new(geometry, channels, i64::from(clock.first)))
}

impl<'a> PreparedPlate<'a> {
    fn new(geometry: Geometry, channels: &'a [AnalogChannel; 6], first: i64) -> Self {
        let next_rows = channels.each_ref().map(|c| c.frames.partition_point(|&f| i64::from(f) < first));
        Self { geometry, channels, next_rows }
    }

    fn take_blocks(&mut self, frame: u32) -> Option<[&'a [f32]; 6]> {
        let mut blocks = [&[][..]; 6];
        let mut complete = true;
        // Advance every channel with a row at this frame, even if another channel has a gap.
        for ((channel, next), block) in self
            .channels
            .iter()
            .zip(&mut self.next_rows)
            .zip(&mut blocks)
        {
            if channel.frames.get(*next) == Some(&frame) {
                let offset = *next * channel.dim;
                *block = &channel.values[offset..offset + channel.dim];
                *next += 1;
            } else {
                complete = false;
            }
        }
        complete.then_some(blocks)
    }

    fn sample(&self, blocks: [&[f32]; 6], subframe: usize) -> Products {
        self.geometry.reaction(blocks.map(|block| block[subframe]), THRESHOLD_N)
    }
}

fn compute_prepared(
    clock: Clock,
    mut plates: Vec<(&PlateSource, Result<PreparedPlate<'_>, String>)>,
    combine: Option<&[u32]>,
) -> Result<CopResult, String> {
    if plates.len() > 42 {
        return Err("The validated forceplate profile supports at most 42 plates".into());
    }
    plates.sort_unstable_by_key(|(source, _)| source.order);
    let (mut orders, mut uids) = (HashSet::new(), HashSet::new());
    for (source, _) in &plates {
        if source.order == 0
            || !orders.insert(source.order)
            || source.uid == [0; 16]
            || !uids.insert(source.uid)
        {
            return Err("Forceplate orders and device UIDs must be nonzero and unique".into());
        }
    }

    let listed = || {
        plates
            .iter()
            .map(|(source, _)| format!("#{} {}", source.order, source.name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // Places of the plates to add up, in plate order.
    let picked = match (combine, plates.len()) {
        (None, 2) => Ok(vec![0, 1]),
        (None, 3..) => Err(format!(
            "Combined products require exactly two forceplates. Detected {}.",
            listed()
        )),
        (None, _) => Err("Combined products require exactly two forceplates".to_owned()),
        (Some(orders), _) => {
            let known = |order: &u32| plates.iter().any(|(source, _)| source.order == *order);
            if orders.len() < 2 || !orders.iter().all(known) {
                return Err(format!(
                    "Choose two or more of the detected forceplates. Detected {}.",
                    listed()
                ));
            }
            Ok((0..plates.len())
                .filter(|&at| orders.contains(&plates[at].0.order))
                .collect::<Vec<_>>())
        }
    };
    let combined = picked.as_ref().map_err(Clone::clone).and_then(|picked| {
        let geometries = picked
            .iter()
            .map(|&at| plates[at].1.as_ref().ok().map(|plate| plate.geometry))
            .collect::<Option<Vec<_>>>()
            .ok_or(match combine {
                None => "Combined products require usable data from both forceplates",
                Some(_) => "Combined products require usable data from every chosen forceplate",
            })?;
        let [first, .., last] = geometries.as_slice() else {
            return Err("Combined products require two different forceplates".to_owned());
        };
        let heights = geometries[1..].iter().map(|plate| plate.center[2]);
        let height = heights.fold(first.center[2], |sum, z| sum + z) / geometries.len() as f64;
        let direction = sub(last.center, first.center);
        let corners = geometries.iter().flat_map(|plate| plate.corners);
        FloorFrame::enclosing(corners, direction, height).and_then(|floor| {
            SurfaceFrame::rectangle(
                floor.origin_c3d_m,
                [floor.x_c3d, floor.y_c3d],
                floor.size_m,
            )
            .map(|surface| (floor, surface))
        })
    });
    let combined_owner = VariableOwner::CombinedPlates;
    // Without a choice every plate is named, also when they cannot be added up.
    let combined_sources = plates
        .iter()
        .filter(|(source, _)| combine.is_none_or(|orders| orders.contains(&source.order)))
        .map(|(source, _)| (*source).clone())
        .collect::<Arc<_>>();
    let mut combined_output = Output::new(
        clock,
        combined_owner,
        combined_sources,
        combined.as_ref().map(|_| ()),
        combined
            .as_ref()
            .map(|(floor, _)| *floor)
            .map_err(Clone::clone),
    );
    let mut outputs = plates
        .iter()
        .map(|(source, plate)| {
            let floor = plate
                .as_ref()
                .map_err(|why| format!("{}: {why}", source.name))
                .and_then(|p| p.geometry.floor());
            Output::new(
                clock,
                VariableOwner::Plate(source.order),
                Arc::from([(*source).clone()]),
                plate.as_ref().map(|_| ()),
                floor,
            )
        })
        .collect::<Vec<_>>();
    let picked = picked.unwrap_or_default();
    let ready = plates
        .iter_mut()
        .zip(&mut outputs)
        .enumerate()
        .filter_map(|(at, ((_, plate), output))| {
            let part = picked.iter().position(|&picked| picked == at);
            plate.as_mut().ok().map(|plate| (plate, output, part))
        })
        .collect::<Vec<_>>();
    fill_series(
        clock,
        ready,
        combined
            .as_ref()
            .ok()
            .map(|(_, surface)| (surface, &mut combined_output)),
    );

    let mut result = BiomechResult::default();
    for ((source, _), output) in plates.iter().zip(&mut outputs) {
        if output.missing_frame_count > 0 {
            result.missing_plate_blocks.push(MissingPlateBlocks {
                plate_order: source.order,
                plate_name: source.name.clone(),
                missing_frame_count: output.missing_frame_count,
                first_missing_frames: std::mem::take(&mut output.first_missing_frames),
            });
        }
    }
    let mut floors = Vec::new();
    if plates.is_empty() {
        let reason = "No forceplates were found".to_owned();
        outputs.push(Output::new(
            clock,
            VariableOwner::Trial,
            Arc::from([]),
            Err(&reason),
            Err(reason.clone()),
        ));
    }
    for output in outputs.into_iter().chain([combined_output]) {
        result.variables.extend(output.variables);
        floors.push(PlateFloor {
            owner: output.owner,
            frame: output.floor,
        });
    }
    Ok(CopResult { result, floors })
}

/// The last value of a plate is its place among those added up.
fn fill_series(
    clock: Clock,
    mut plates: Vec<(&mut PreparedPlate<'_>, &mut Output, Option<usize>)>,
    mut combined: Option<(&SurfaceFrame, &mut Output)>,
) {
    if plates.is_empty() {
        return;
    }
    let stride = clock.analog.samples_per_point_frame;
    let parts = plates.iter().filter(|(_, _, part)| part.is_some()).count();
    let mut contributors = vec![vec![Products::unloaded(); parts]; stride];
    for offset in 0..clock.frames {
        let frame = clock.first + offset as u32;
        for (plate, output, part) in &mut plates {
            let blocks = plate.take_blocks(frame);
            if blocks.is_none() {
                output.record_missing_frame(frame);
            }
            for (subframe, row) in contributors.iter_mut().enumerate() {
                let products =
                    blocks.map_or_else(Products::missing, |blocks| plate.sample(blocks, subframe));
                if let (true, Some(part)) = (combined.is_some(), *part) {
                    row[part] = products;
                }
                output.push(products, subframe == 0);
            }
        }
        if let Some((surface, output)) = &mut combined {
            for (subframe, row) in contributors.iter().enumerate() {
                output.push(
                    surface.combine(row.iter().copied().map(Products::for_combination)),
                    subframe == 0,
                );
            }
        }
    }
}

struct Output {
    owner: VariableOwner,
    floor: Result<FloorFrame, String>,
    variables: Vec<VariableResult>,
    missing_frame_count: usize,
    first_missing_frames: Vec<u32>,
}

impl Output {
    fn new(
        clock: Clock,
        owner: VariableOwner,
        plates: Arc<[PlateSource]>,
        ready: Result<(), &String>,
        floor: Result<FloorFrame, String>,
    ) -> Self {
        let (scope, method) = match owner {
            VariableOwner::CombinedPlates => {
                (PlateScope::Combined, "lab-type-2/combined-floor-wrench/v1")
            }
            _ => (PlateScope::PerPlate, "lab-type-2/v1"),
        };
        let variables = VARIABLES
            .iter()
            .filter_map(|spec| {
                let ComputeKey::Plate(spec_scope, product) = spec.compute else {
                    return None;
                };
                if spec_scope != scope {
                    return None;
                }
                let is_floor = product == PlateProduct::CopFloor;
                let series = ready
                    .map_err(|reason| match plates.as_ref() {
                        [source] => format!("{}: {reason}", source.name),
                        _ => reason.clone(),
                    })
                    .and_then(|()| {
                        if is_floor {
                            floor.as_ref().map_err(Clone::clone)?;
                        }
                        Ok(VariableSeries {
                            reference: clock.series(spec.components.len()),
                            tak: (!is_floor).then(|| clock.series(spec.components.len())),
                        })
                    });
                Some(VariableResult {
                    spec,
                    owner,
                    provenance: Provenance {
                        method,
                        plates: Arc::clone(&plates),
                    },
                    series,
                })
            })
            .collect();
        Self {
            owner,
            floor,
            variables,
            missing_frame_count: 0,
            first_missing_frames: Vec::new(),
        }
    }

    fn record_missing_frame(&mut self, frame: u32) {
        self.missing_frame_count += 1;
        if self.first_missing_frames.len() < MISSING_FRAME_PREVIEW {
            self.first_missing_frames.push(frame);
        }
    }

    fn push(&mut self, products: Products, point_sample: bool) {
        for variable in &mut self.variables {
            let Ok(series) = &mut variable.series else {
                continue;
            };
            let ComputeKey::Plate(_, product) = variable.spec.compute else {
                unreachable!("COP output stores only plate products");
            };
            let xyz = match product {
                PlateProduct::CopLab => products.cop,
                PlateProduct::Force => products.force,
                PlateProduct::FreeMoment => products.free_moment,
                PlateProduct::CopFloor => {
                    if let Ok(floor) = &self.floor {
                        push_rates(
                            &mut series.reference,
                            floor.project_c3d(products.cop).map(|v| v as f32),
                            point_sample,
                        );
                    }
                    continue;
                }
            }
            .map(|v| v as f32);
            push_rates(&mut series.reference, xyz, point_sample);
            if let Some(tak) = &mut series.tak {
                let [x, y, z] = xyz;
                push_rates(tak, [x, z, -y], point_sample);
            }
        }
    }
}

fn push_rates<const N: usize>(series: &mut RateSeries, values: [f32; N], point_sample: bool) {
    series.analog.push(&values);
    if point_sample {
        series.point.push(&values);
    }
}

#[derive(Clone, Copy, Debug)]
struct Geometry {
    corners: [Vector; 4],
    center: Vector,
    rotation: [Vector; 3],
    local_origin: Vector,
    lab_origin: Vector,
}

impl Geometry {
    fn new(corners: [Vector; 4], mut origin: Vector) -> Result<Self, String> {
        let [c1, c2, c3, c4] = corners;
        let area = cross(sub(c2, c1), sub(c4, c1));
        if !corners.iter().flatten().all(|v| v.is_finite()) || dot(area, area) < 1e-8 {
            return Err("Forceplate corners are nonfinite or degenerate".into());
        }
        let x = unit(sub(c4, c3)).ok_or("Forceplate X edge is degenerate")?;
        let edge_y = unit(sub(c2, c3)).ok_or("Forceplate Y edge is degenerate")?;
        let z = cross(x, edge_y);
        if dot(z, z) == 0.0 {
            return Err("Forceplate axes are collinear".into());
        }
        let y = cross(z, x);
        let rotation = [x, y, z];
        let center = scale(corners.into_iter().fold([0.0; 3], add), 0.25);
        if origin[2] > 0.0 {
            origin = scale(origin, -1.0);
        }
        let lab_origin = sub(center, transform(rotation, origin));
        Ok(Self {
            corners,
            center,
            rotation,
            local_origin: origin,
            lab_origin,
        })
    }

    fn floor(self) -> Result<FloorFrame, String> {
        FloorFrame::enclosing(self.corners, self.rotation[0], self.center[2])
    }

    fn reaction(self, samples: [f32; 6], threshold: f64) -> Products {
        let [fx, fy, fz, mx, my, mz] = samples.map(|v| -f64::from(v));
        let force = [fx, fy, fz];
        self.type2(force, [mx, my, mz], transform(self.rotation, force), threshold)
    }

    fn type2(self, force: Vector, moment: Vector, lab_force: Vector, threshold: f64) -> Products {
        let [fx, fy, fz] = force;
        if !lab_force.iter().chain(&moment).all(|v| v.is_finite()) {
            return Products::missing();
        }
        if fz > threshold {
            return Products::unloaded();
        }
        let [mx, my, mz] = moment;
        let depth = self.local_origin[2];
        let x = (depth * fx - my) / fz;
        let y = (mx + depth * fy) / fz;
        let tz = mz - (x * fy - y * fx);
        Products {
            force: lab_force,
            cop: add(self.lab_origin, transform(self.rotation, [x, y, depth])),
            free_moment: scale(self.rotation[2], f64::from(tz as f32)),
        }
    }
}

/// Scene coordinates. Same Type-2 calculation, separate display threshold.
#[derive(Clone, Copy, Debug)]
pub struct ArrowGeometry(Geometry);

impl ArrowGeometry {
    pub(crate) fn new(corners: [crate::geom::Vec3; 4]) -> Option<Self> {
        let corners = corners.map(|c| [c.x, c.y, c.z].map(f64::from));
        let geometry = Geometry::new(corners, [0.0; 3]).ok()?;
        let [a, b, c, d] = corners;
        let mismatch = sub(add(a, c), add(b, d));
        let normal = geometry.rotation[2];
        // Reject crossed or badly distorted quadrilaterals and reversed normals.
        if dot(mismatch, mismatch) > 0.0001 || dot(normal, normal) < 0.99 || normal[1] >= 0.0 {
            return None;
        }
        // Every turn must follow the same winding, even for very narrow plates.
        let edges = [sub(b, a), sub(c, b), sub(d, c), sub(a, d)];
        if (0..4).any(|i| dot(cross(edges[i], edges[(i + 1) % 4]), normal) <= 0.0) {
            return None;
        }
        Some(Self(geometry))
    }

    /// Only partially finite rows need new means. Missing rows already have a NaN.
    pub(crate) fn partial_means<'a>(self, channels: &'a [AnalogChannel; 6], first: i64, frames: usize, width: usize)
        -> impl Iterator<Item = (usize, [f32; 6])> + 'a
    {
        let mut plate = PreparedPlate::new(self.0, channels, first);
        (0..frames).filter_map(move |i| {
            let rows = plate.take_blocks(u32::try_from(first + i as i64).ok()?)?;
            if rows.iter().all(|row| row[..width].iter().all(|v| v.is_finite())) { return None; }
            let mut sum = [0.0; 6];
            let mut n = 0;
            for k in 0..width {
                let sample = rows.map(|row| row[k]);
                if sample.iter().all(|v| v.is_finite()) {
                    for j in 0..6 { sum[j] += sample[j]; }
                    n += 1;
                }
            }
            Some((i, if n == 0 { [f32::NAN; 6] } else { sum.map(|v| v / n as f32) }))
        })
    }

    /// What this plate carries in one frame. `minimum`: least force straight up.
    fn load(self, samples: [f32; 6], minimum: f32) -> Load {
        // Guard division by the plate normal component, then gate on world up only.
        let result = self.0.reaction(samples, -1e-6);
        if !result.force.iter().all(|v| v.is_finite()) { return Load::Missing; }
        if !minimum.is_finite() || minimum < 0.0
            || result.force[1] <= 0.0 || result.force[1] < f64::from(minimum) { return Load::Light; }
        Load::On { force: result.force, cop: result.cop }
    }

    pub(crate) fn arrow(self, samples: [f32; 6], size: f32, minimum: f32)
        -> Option<(crate::geom::Vec3, crate::geom::Vec3)>
    {
        if !size.is_finite() || size <= 0.0 { return None; }
        let Load::On { force, cop } = self.load(samples, minimum) else { return None };
        let scene = |p: Vector| crate::geom::Vec3::from_arr(p.map(|v| v as f32));
        let start = scene(cop);
        let head = scene(add(cop, scale(force, 0.0025 * f64::from(size))));
        (start.is_finite() && head.is_finite()).then_some((start, head))
    }

    /// A reaction force in the scene, as this plate would have recorded it.
    fn recorded(self, force: Vector) -> Vector {
        // The axes are at right angles, but only the first has length 1 on a skewed plate.
        self.0.rotation.map(|axis| -dot(axis, force) / dot(axis, axis))
    }
}

/// What one plate, or several added up, carries in one frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    /// A plate without all six values in this frame.
    Missing,
    /// No plate reaches its minimum force.
    Light,
    On { force: Vector, cop: Vector },
}

/// Plates added up in one frame: geometry, frame means and minimum force of each. The force comes in
/// the recorded axes of the first plate, the center of pressure in the scene: the plates' own ones,
/// weighted by the force straight up. A plate under its minimum adds nothing, one without its values
/// leaves the whole frame without a result.
pub(crate) fn add_up(plates: impl IntoIterator<Item = (ArrowGeometry, [f32; 6], f32)>) -> Load {
    let (mut first, mut on, mut missing) = (None, false, false);
    let (mut total, mut weighted) = ([0.0; 3], [0.0; 3]);
    for (plate, samples, minimum) in plates {
        first.get_or_insert(plate);
        match plate.load(samples, minimum) {
            Load::Missing => missing = true,
            Load::Light => {}
            Load::On { force, cop } => {
                on = true;
                total = add(total, force);
                weighted = add(weighted, scale(cop, force[1]));
            }
        }
    }
    match first {
        _ if missing => Load::Missing,
        Some(first) if on => Load::On { force: first.recorded(total), cop: weighted.map(|v| v / total[1]) },
        _ => Load::Light,
    }
}

#[derive(Clone, Copy)]
struct Products {
    force: Vector,
    cop: Vector,
    free_moment: Vector,
}

impl Products {
    fn unloaded() -> Self {
        Self {
            force: [0.0; 3],
            cop: MISSING,
            free_moment: [0.0; 3],
        }
    }
    fn missing() -> Self {
        Self {
            force: MISSING,
            cop: MISSING,
            free_moment: MISSING,
        }
    }

    fn for_combination(self) -> Self {
        // The reference stores plate COP and free moment at f32 precision before combining.
        Self {
            cop: stored(self.cop),
            free_moment: stored(self.free_moment),
            ..self
        }
    }
}

struct SurfaceFrame {
    center: Vector,
    axes: [Vector; 3],
    half_size: [f64; 2],
    tolerance: f64,
}

impl SurfaceFrame {
    // FloorFrame supplies perpendicular unit axes and positive side lengths.
    fn rectangle(
        origin: Vector,
        [x, y]: [Vector; 2],
        [width, height]: [f64; 2],
    ) -> Result<Self, String> {
        let half_size = [width * 0.5, height * 0.5];
        let radius = half_size[0].hypot(half_size[1]);
        let tolerance = 1e-9_f64.max(radius * 1e-7);
        if width <= tolerance || width * height <= tolerance * tolerance {
            return Err("Combined floor rectangle is degenerate".into());
        }
        Ok(Self {
            center: add(origin, add(scale(x, half_size[0]), scale(y, half_size[1]))),
            axes: [x, y, cross(x, y)],
            half_size,
            tolerance,
        })
    }

    fn combine(&self, products: impl IntoIterator<Item = Products>) -> Products {
        let (mut total_force, mut total_moment) = ([0.0; 3], [0.0; 3]);
        for Products {
            force,
            cop,
            free_moment,
        } in products
        {
            if !force.iter().all(|value| value.is_finite()) {
                return Products::missing();
            }
            if force == [0.0; 3] {
                continue;
            }
            if !cop.iter().chain(&free_moment).all(|value| value.is_finite()) {
                return Products::missing();
            }
            total_force = add(total_force, force);
            total_moment = add(total_moment, add(free_moment, cross(sub(cop, self.center), force)));
        }

        let local_force = self.axes.map(|axis| dot(total_force, axis));
        let normal = local_force[2];
        let force_norm = dot(total_force, total_force).sqrt();
        if normal.abs() <= 1e-12 * force_norm.max(1.0) {
            return Products::unloaded();
        }
        let local_moment = self.axes.map(|axis| dot(total_moment, axis));
        let cop = [-local_moment[1] / normal, local_moment[0] / normal, 0.0];
        // The reference's signed edge-distance test reduces to two bounds for a rectangle.
        if !cop[..2]
            .iter()
            .zip(self.half_size)
            .all(|(coord, half)| coord.abs() <= half + self.tolerance)
        {
            return Products::unloaded();
        }
        let torsion = local_moment[2] - cross(cop, local_force)[2];
        Products {
            force: total_force,
            cop: add(self.center, transform(self.axes, cop)),
            free_moment: scale(self.axes[2], torsion),
        }
    }
}

impl FloorFrame {
    fn enclosing(
        points: impl IntoIterator<Item = Vector>,
        direction: Vector,
        height: f64,
    ) -> Result<Self, String> {
        let x = unit([direction[0], direction[1], 0.0])
            .ok_or("Floor frame needs a nonzero horizontal axis")?;
        let y = [-x[1], x[0], 0.0];
        let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for point in points {
            for (i, axis) in [x, y].into_iter().enumerate() {
                let pos = dot(point, axis);
                low[i] = low[i].min(pos);
                high[i] = high[i].max(pos);
            }
        }
        let size_m = [high[0] - low[0], high[1] - low[1]];
        if size_m.into_iter().any(|v| !v.is_finite() || v <= 0.0) {
            return Err("Floor rectangle has no enclosed area".into());
        }
        Ok(Self {
            origin_c3d_m: add(add(scale(x, low[0]), scale(y, low[1])), [0.0, 0.0, height]),
            x_c3d: x,
            y_c3d: y,
            size_m,
        })
    }
}

fn unit(v: Vector) -> Option<Vector> {
    let length = crate::geom::vec3d::norm(v);
    (length.is_finite() && length > 0.0).then(|| v.map(|component| component / length))
}

fn transform([x, y, z]: [Vector; 3], [a, b, c]: Vector) -> Vector {
    add(add(scale(x, a), scale(y, b)), scale(z, c))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) use tests::{
    command_test_take, command_test_take_two_plates, command_test_take_with_missing_block,
};
