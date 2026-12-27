//! Bytes of a picture: colors to RGBA, a rectangle cut out, the picture egui hands back.
use eframe::egui::{ColorImage, Event};
use std::sync::Arc;

/// Red, green, blue and alpha of every pixel, row after row, as painted: alpha stays multiplied in.
/// (`anatomy/probe.rs` divides it out for its own files.)
pub fn rgba_bytes(image: &ColorImage) -> Vec<u8> {
    image.pixels.iter().flat_map(|p| p.to_array()).collect()
}

/// Cut `[x, y, w, h]` out of RGBA rows `stride` pixels long, every pixel `scale` times as wide and
/// high. The rectangle lies inside: callers cut it to the picture or refuse it.
pub fn crop(rgba: &[u8], stride: usize, [x, y, w, h]: [usize; 4], scale: usize) -> Vec<u8> {
    let width = w * scale * 4;
    let mut result = Vec::with_capacity(width * h * scale);
    for row in y..y + h {
        let start = (row * stride + x) * 4;
        let pixels = &rgba[start..start + w * 4];
        let dest = result.len();
        if scale == 1 {
            result.extend_from_slice(pixels);
        } else {
            for pixel in pixels.chunks_exact(4) {
                for _ in 0..scale {
                    result.extend_from_slice(pixel);
                }
            }
            for _ in 1..scale {
                result.extend_from_within(dest..dest + width);
            }
        }
    }
    result
}

/// The first picture among the events of a frame.
pub fn first_screenshot(events: &[Event]) -> Option<Arc<ColorImage>> {
    events.iter().find_map(|event| match event {
        Event::Screenshot { image, .. } => Some(image.clone()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, ViewportId};

    #[test]
    fn half_transparent_colors_stay_multiplied() {
        let mut image = ColorImage::new([2, 1], Color32::WHITE);
        image.pixels[0] = Color32::from_rgba_premultiplied(128, 0, 0, 128);
        assert_eq!(rgba_bytes(&image), [128, 0, 0, 128, 255, 255, 255, 255]);
    }

    #[test]
    fn the_first_picture_wins_and_other_events_are_no_picture() {
        let picture = |gray| Event::Screenshot { viewport_id: ViewportId::ROOT, image: Arc::new(ColorImage::new([1, 1], Color32::from_gray(gray))) };
        assert!(first_screenshot(&[Event::PointerGone]).is_none());
        let first = first_screenshot(&[Event::PointerGone, picture(1), picture(2)]).unwrap();
        assert_eq!(first.pixels, [Color32::from_gray(1)]);
    }
}
