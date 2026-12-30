use super::{ChannelView, DeviceSampling, DeviceView, ForcePlate, SharedVec, SignalView, Vec3, FZ_CHANNEL};
use crate::biomech::cop::{self, ArrowGeometry, Load};
use std::sync::Arc;

#[derive(Clone, Debug, Default)]
pub struct PlateView {
    pub name: String,
    pub corners: [Vec3; 4],
    /// Per-frame Fz (mean of valid subsamples), NaN = missing. Units unverified.
    pub fz: SharedVec<f32>,
    pub fz_abs_max: f32,
    pub fz_signal: Arc<SignalView>,
    pub number: u32,
    pub arrow_size: f32,
    pub minimum_force: f32,
    /// Share graph means until a partially finite sample requires different arrow means.
    pub vector: Option<(ArrowGeometry, [SharedVec<f32>; 6])>,
}

impl PlateView {
    pub(super) fn prepare(p: &ForcePlate, pi: usize, scale: f32, devices: &[DeviceView],
                          device: Option<usize>, frame_rate: f64, sampling: &[Option<DeviceSampling>],
                          analog: &[super::AnalogDevice], start: i64) -> Self {
        let corners = p.corners.map(|c| Vec3::from_arr(c) * scale);
        let fz_channel = device.and_then(|d| devices.get(d)).and_then(|d| d.channels.get(FZ_CHANNEL));
        let fz = fz_channel.map(|c| c.per_frame.clone()).unwrap_or_default();
        let fz_abs_max = fz.iter().filter(|v| v.is_finite()).fold(0.0f32, |m, v| m.max(v.abs()));
        let fz_signal = fz_channel.map(|c| c.signal.clone()).unwrap_or_default();
        let vector = (|| {
            if !p.can_draw_arrow || p.device != device { return None; }
            let index = device?;
            let sampling = sampling.get(index).copied().flatten()?;
            let channels: &[ChannelView; 6] = devices.get(index)?.channels.as_slice().try_into().ok()?;
            if !frame_rate.is_finite() || frame_rate <= 0.0
                || (sampling.rate_hz - frame_rate * sampling.samples_per_frame as f64).abs() > sampling.rate_hz * 1e-6
                || channels.iter().enumerate().any(|(i, c)| {
                    c.name != format!("AnalogChannel{i}") || c.dim < sampling.samples_per_frame || c.per_frame.is_empty()
                }) { return None; }
            let geometry = ArrowGeometry::new(corners)?;
            let mut means = channels.each_ref().map(|c| c.per_frame.clone());
            let raw = analog.get(index)?.channels.as_slice().try_into().ok()?;
            for (frame, values) in geometry.partial_means(raw, start, means[0].len(), sampling.samples_per_frame) {
                for i in 0..6 { means[i][frame] = values[i]; }
            }
            Some((geometry, means))
        })();
        Self {
            name: p.name.clone(), corners, fz, fz_abs_max, fz_signal,
            number: p.order.unwrap_or(pi as u32 + 1),
            arrow_size: p.arrow_size.unwrap_or(1.0),
            minimum_force: p.minimum_force.unwrap_or(10.0),
            vector,
        }
    }

    /// Index relative to view start. Return pressure center and cone center.
    pub fn arrow(&self, index: usize, size: Option<f32>, minimum: Option<f32>) -> Option<(Vec3, Vec3)> {
        let (geometry, channels) = self.vector.as_ref()?;
        let samples = channels.each_ref().map(|c| c.get(index).copied().unwrap_or(f32::NAN));
        geometry.arrow(samples, size.unwrap_or(self.arrow_size), minimum.unwrap_or(self.minimum_force))
    }

    /// Its force has a known direction and place: it can be added to others and has a center of pressure.
    pub fn measures(&self) -> bool { self.vector.is_some() }
}

/// Force and center of pressure of one plate, or of several added up, in every frame of the view.
/// Same frame means, minimum force and pressure center as `PlateView::arrow`. The force comes in the
/// recorded axes of the plate with the lowest floor number, the center of pressure in the scene.
/// `start`: first frame of the view. Second value of a plate: the filtered channels of its device,
/// for its frame means. A frame without a complete recorded sample stays missing under a filter.
/// Empty when a plate does not measure (`PlateView::measures`).
pub fn add_up(plates: &[(&PlateView, Option<&[Arc<SignalView>]>)], start: i64, minimum: Option<f32>) -> Vec<Load> {
    let parts: Option<Vec<_>> = plates.iter().map(|&(plate, filtered)| {
        let (geometry, means) = plate.vector.as_ref()?;
        let filtered = match filtered {
            Some(channels) => Some(channels.first_chunk::<6>()?.each_ref().map(|c| by_frame(c, start, means[0].len()))),
            None => None,
        };
        Some((plate.number, *geometry, means, filtered, minimum.unwrap_or(plate.minimum_force)))
    }).collect();
    let Some(mut parts) = parts else { return Vec::new() };
    parts.sort_by_key(|part| part.0);
    let frames = parts.iter().map(|part| part.2[0].len()).max().unwrap_or(0);
    (0..frames).map(|frame| {
        cop::add_up(parts.iter().map(|(_, geometry, means, filtered, minimum)| {
            let at = |values: &[f32]| values.get(frame).copied().unwrap_or(f32::NAN);
            let recorded = means.each_ref().map(|c| at(c));
            let samples = match filtered {
                Some(filtered) if recorded.iter().all(|v| v.is_finite()) => filtered.each_ref().map(|c| at(c)),
                _ => recorded,
            };
            (*geometry, samples, *minimum)
        }))
    }).collect()
}

/// A place in the scene seen from above, in millimetres: X to the right, Y = scene -Z upward.
pub fn floor_mm([x, _, z]: [f64; 3]) -> [f64; 2] {
    // Not `-z`: it would write -0.0.
    [x * 1000.0, 0.0 - z * 1000.0]
}

/// One value per frame, NaN where the signal has none.
fn by_frame(signal: &SignalView, start: i64, frames: usize) -> Vec<f32> {
    let mut values = vec![f32::NAN; frames];
    for &[frame, value] in signal.runs.iter().flatten() {
        let at = usize::try_from(frame as i64 - start).ok();
        if let Some(slot) = at.and_then(|at| values.get_mut(at)) { *slot = value as f32; }
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::v3;
    use crate::tak::{AnalogChannel, AnalogDevice};
    use crate::view_data::analog_views;

    fn plate() -> ForcePlate {
        ForcePlate {
            corners: [[-0.2, 0.0, 0.3], [-0.2, 0.0, -0.3], [0.2, 0.0, -0.3], [0.2, 0.0, 0.3]],
            order: Some(7), device: Some(0), can_draw_arrow: true, arrow_size: Some(2.0),
            minimum_force: Some(100.0), ..Default::default()
        }
    }

    fn data() -> AnalogDevice {
        let channels = [10.0, 20.0, 100.0, 4.0, -5.0, 1.0].into_iter().enumerate()
            .map(|(i, v)| AnalogChannel {
                name: format!("AnalogChannel{i}"), dim: 2, kind: String::new(),
                frames: vec![20, 22, 23].into(),
                values: vec![v - 1.0, v + 1.0, -v, -v, 0.05 * v, 0.05 * v].into(),
            }).collect();
        AnalogDevice { channels }
    }

    fn views(p: ForcePlate, d: &[AnalogDevice]) -> Vec<PlateView> {
        let sampling = Some(DeviceSampling { rate_hz: 200.0, samples_per_frame: 2 });
        analog_views(d, &[p, ForcePlate::default()], 20, 23, 1.0, None, 100.0, &[sampling], &[]).1
    }

    #[test]
    fn plate_number_and_file_values_need_no_channels() {
        let plates = views(plate(), &[]);
        assert_eq!((plates[0].number, plates[1].number), (7, 2));
        assert_eq!((plates[0].arrow_size, plates[0].minimum_force), (2.0, 100.0));
        assert_eq!((plates[1].arrow_size, plates[1].minimum_force), (1.0, 10.0));
        assert!(plates[0].arrow(0, None, None).is_none());
    }

    #[test]
    fn plate_arrow_turned_frame_means_sign_threshold_size_and_gap() {
        let plates = views(plate(), &[data()]);
        let arrow = |index, size, minimum| plates[0].arrow(index, size, minimum);
        let (start, head) = arrow(0, None, None).unwrap();
        assert!((start - v3(-0.04, 0.0, 0.05)).length() < 1e-6);
        assert!((head - v3(0.06, 0.5, 0.0)).length() < 1e-6);
        assert!(arrow(0, None, Some(101.0)).is_none());
        assert!(arrow(0, Some(0.0), None).is_none());
        assert!(arrow(1, None, None).is_none());
        assert!(arrow(2, None, Some(0.0)).is_none());
        assert!(arrow(3, None, None).is_none());
        assert!(arrow(3, Some(1.0), Some(5.0)).is_some());
    }

    #[test]
    fn plate_arrow_needs_six_simultaneous_samples() {
        let mut d = data();
        d.channels[0].values = vec![f32::NAN, 40.0, 0.0, 0.0, 0.0, 0.0].into();
        d.channels[2].values = vec![100.0, f32::NAN, 0.0, 0.0, 0.0, 0.0].into();
        let p = &views(plate(), &[d.clone()])[0];
        assert_eq!(p.fz[0], 100.0);
        assert!(p.arrow(0, None, None).is_none());

        d.channels[2].values = vec![300.0, 100.0, 0.0, 0.0, 0.0, 0.0].into();
        let p = &views(plate(), &[d])[0];
        assert_eq!(p.fz[0], 200.0);
        let (start, head) = p.arrow(0, None, None).unwrap();
        assert!((head - start - v3(0.105, 0.5, -0.2)).length() < 1e-6);
    }

    #[test]
    fn plate_arrow_threshold_uses_world_up() {
        let corners = plate().corners.map(|[x, _, z]| v3(x * 0.8660254, x * 0.5, z));
        let geometry = ArrowGeometry::new(corners).unwrap();
        let mut values = [0.0, 0.0, 100.0, 0.0, 0.0, 0.0];
        assert!(geometry.arrow(values, 1.0, 90.0).is_none());
        assert!(geometry.arrow(values, 1.0, 86.0).is_some());
        values[1] = 60.0;
        assert!(geometry.arrow(values, 1.0, 110.0).is_some());
    }

    fn device(rows: &[(u32, [f32; 6])]) -> AnalogDevice {
        let channels = (0..6).map(|i| AnalogChannel {
            name: format!("AnalogChannel{i}"), dim: 2, kind: String::new(),
            frames: rows.iter().map(|row| row.0).collect(),
            values: rows.iter().flat_map(|row| [row.1[i] - 1.0, row.1[i] + 1.0]).collect(),
        }).collect();
        AnalogDevice { channels }
    }

    /// `plate()` and one turned by 90° a metre beside it.
    fn pair(numbers: [u32; 2], a: &[(u32, [f32; 6])], b: &[(u32, [f32; 6])]) -> Vec<PlateView> {
        let turned = plate().corners.map(|[x, y, z]| [z + 1.0, y, -x]);
        let plates = [
            ForcePlate { order: Some(numbers[0]), ..plate() },
            ForcePlate { order: Some(numbers[1]), corners: turned, device: Some(1), minimum_force: Some(40.0), ..plate() },
        ];
        let sampling = Some(DeviceSampling { rate_hz: 200.0, samples_per_frame: 2 });
        analog_views(&[device(a), device(b)], &plates, 20, 23, 1.0, None, 100.0, &[sampling; 2], &[]).1
    }

    const A: [f32; 6] = [10.0, 20.0, 100.0, 4.0, -5.0, 1.0];
    const B: [f32; 6] = [5.0, 7.0, 300.0, 30.0, -60.0, 2.0];

    fn sum(plates: &[PlateView], minimum: Option<f32>) -> Vec<Load> {
        add_up(&plates.iter().map(|p| (p, None)).collect::<Vec<_>>(), 20, minimum)
    }

    fn assert_load(load: Load, force: [f64; 3], cop: [f64; 3]) {
        let Load::On { force: f, cop: c } = load else { panic!("{load:?}") };
        for (got, want) in f.into_iter().zip(force).chain(c.into_iter().zip(cop)) {
            assert!((got - want).abs() < 1e-5 * want.abs().max(1.0), "{load:?}, expected {force:?} {cop:?}");
        }
    }

    #[test]
    fn plates_are_added_in_the_axes_of_the_lowest_number() {
        // Recorded X, Y, Z of the first plate point to scene +Z, -X, -Y, of the turned one to +X, +Z, -Y.
        // So 5, 7, 300 of the turned plate reads 7, -5, 300 on the first.
        let cop = [(100.0 * -0.04 + 300.0 * 1.2) / 400.0, 0.0, (100.0 * 0.05 + 300.0 * 0.1) / 400.0];
        let plates = pair([1, 2], &[(20, A)], &[(20, B)]);
        assert_load(sum(&plates, None)[0], [17.0, 15.0, 400.0], cop);
        // The other one has the lower number: 10, 20, 100 of the first plate reads -20, 10, 100 there.
        let plates = pair([5, 2], &[(20, A)], &[(20, B)]);
        assert_load(sum(&plates, None)[0], [-15.0, 17.0, 400.0], cop);
    }

    #[test]
    fn one_plate_keeps_its_own_values_and_the_arrow_start() {
        let plates = pair([1, 2], &[(20, A)], &[(20, B)]);
        for (plate, values) in plates.iter().zip([A, B]) {
            let start = plate.arrow(0, None, None).unwrap().0;
            assert_load(add_up(&[(plate, None)], 20, None)[0], [values[0], values[1], values[2]].map(f64::from),
                [start.x, start.y, start.z].map(f64::from));
        }
    }

    #[test]
    fn a_plate_counts_from_its_minimum_force_on() {
        // Minimum 100 and 40 in the file.
        let light = [0.0, 0.0, 39.0, 0.0, 0.0, 0.0];
        let plates = pair([1, 2], &[(20, A), (21, A), (22, light)], &[(20, light), (21, B), (22, light)]);
        let loads = sum(&plates, None);
        assert_load(loads[0], [10.0, 20.0, 100.0], [-0.04, 0.0, 0.05]);
        assert_load(loads[1], [17.0, 15.0, 400.0], [0.89, 0.0, 0.0875]);
        assert_eq!(loads[2], Load::Light);
        // One value for all plates from the settings. Exactly that much force counts.
        assert_load(sum(&plates, Some(100.0))[1], [17.0, 15.0, 400.0], [0.89, 0.0, 0.0875]);
        assert_load(sum(&plates, Some(100.5))[1], [7.0, -5.0, 300.0], [1.2, 0.0, 0.1]);
        assert_eq!(sum(&plates, Some(300.5))[1], Load::Light);
        assert!(matches!(sum(&plates, Some(39.0))[2], Load::On { .. }));
    }

    #[test]
    fn a_frame_without_a_whole_sample_of_every_plate_is_missing() {
        let plates = pair([1, 2], &[(20, A), (21, A), (23, A)], &[(20, B), (22, B), (23, B)]);
        let loads = sum(&plates, None);
        assert!(matches!(loads[..], [Load::On { .. }, Load::Missing, Load::Missing, Load::On { .. }]), "{loads:?}");
        // Also when the plate without a sample would have been too light.
        let plates = pair([1, 2], &[(20, A)], &[(21, B)]);
        assert!(sum(&plates, None).iter().all(|load| *load == Load::Missing));
        let mut plates = pair([1, 2], &[(20, A)], &[(20, B)]);
        plates[1].vector = None;
        assert!(sum(&plates, None).is_empty(), "no known direction: no result at all");
    }

    #[test]
    fn filtered_channels_replace_the_means_but_not_the_gaps() {
        let plates = pair([1, 2], &[(20, A), (22, A)], &[(20, B), (21, B), (22, B)]);
        // Twice the force, and a filter that also gives a value in the gap of the first plate.
        let twice = |values: [f32; 6]| values.map(|v| Arc::new(SignalView::prepare(&[2.0 * v; 4], 20, 23)));
        let (a, b) = (twice(A), twice(B));
        let loads = add_up(&[(&plates[0], Some(&a)), (&plates[1], Some(&b))], 20, None);
        assert_load(loads[0], [34.0, 30.0, 800.0], [0.89, 0.0, 0.0875]);
        assert_eq!(loads[1], Load::Missing);
        assert_eq!(loads[2], loads[0]);
        assert!(add_up(&[(&plates[0], Some(&a[..5]))], 20, None).is_empty());
        // The minimum looks at the filtered force.
        let loads = add_up(&[(&plates[0], Some(&a))], 20, Some(150.0));
        assert!(matches!(loads[0], Load::On { .. }));
        assert_eq!(add_up(&[(&plates[0], None)], 20, Some(150.0))[0], Load::Light);
    }

    #[test]
    fn plate_arrow_rejects_crossing_edges_even_on_narrow_plate() {
        let mut p = plate();
        p.corners = [[0.002, 0.0, 0.0], [0.001, 0.0, 0.0], [0.001, 0.0, 0.5], [0.0, 0.0, 0.5]];
        assert!(views(p, &[data()])[0].arrow(0, None, None).is_none());
    }

    #[test]
    fn plate_arrow_needs_geometry_mapping_and_six_channels() {
        let mut d = data();
        let mut p = plate();
        p.device = None;
        assert!(views(p, &[d.clone()])[0].vector.is_none());
        let mut p = plate();
        p.corners[0] = p.corners[2];
        assert!(views(p, &[d.clone()])[0].vector.is_none());
        d.channels.pop();
        assert!(views(plate(), &[d])[0].vector.is_none());
    }
}
