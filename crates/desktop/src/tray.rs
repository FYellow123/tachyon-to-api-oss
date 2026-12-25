//! The tray icon's picture.

use tauri::image::Image;

/// The app icon `icon` (a PNG) with a status dot of `color` in its lower right corner.
pub fn dotted(icon: &[u8], color: [u8; 3]) -> Image<'static> {
    let base = Image::from_bytes(icon).expect("the bundled icon is a PNG");
    let (width, height) = (base.width(), base.height());
    let mut rgba = base.rgba().to_vec();
    let radius = width as f32 * 0.24;
    let (cx, cy) = (width as f32 - radius - 0.5, height as f32 - radius - 0.5);
    for y in 0..height {
        for x in 0..width {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            let pixel = &mut rgba[((y * width + x) * 4) as usize..][..4];
            // A light ring keeps the dot visible on any icon colour, then the dot itself.
            over(pixel, [255, 255, 255], (radius + 1.5 - d).clamp(0.0, 1.0));
            over(pixel, color, (radius - d).clamp(0.0, 1.0));
        }
    }
    Image::new_owned(rgba, width, height)
}

/// Paint `color` with opacity `alpha` over a straight-alpha RGBA pixel.
fn over(pixel: &mut [u8], color: [u8; 3], alpha: f32) {
    if alpha <= 0.0 {
        return;
    }
    let below = pixel[3] as f32 / 255.0;
    let out = alpha + below * (1.0 - alpha);
    for (channel, value) in pixel.iter_mut().zip(color).take(3) {
        *channel = ((value as f32 * alpha + *channel as f32 * below * (1.0 - alpha)) / out).round() as u8;
    }
    pixel[3] = (out * 255.0).round() as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn over_blends_onto_transparent_and_opaque_pixels() {
        let mut clear = [10, 20, 30, 0];
        over(&mut clear, [200, 100, 0], 0.5);
        assert_eq!(clear, [200, 100, 0, 128]);
        let mut white = [255, 255, 255, 255];
        over(&mut white, [0, 0, 0], 0.5);
        assert_eq!(white, [128, 128, 128, 255]);
    }
}
