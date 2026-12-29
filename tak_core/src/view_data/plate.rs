use super::{ChannelView, DeviceSampling, DeviceView, ForcePlate, SharedVec, SignalView, Vec3, FZ_CHANNEL};
use crate::biomech::cop::ArrowGeometry;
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
