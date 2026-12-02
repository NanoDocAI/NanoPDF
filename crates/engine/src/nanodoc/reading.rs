//! Raster counterpart of the viewer's exact-angle page transform.
use nanopdf_geom::ViewRotation;
use nanopdf_render::{RenderedPage, RequestKind};

const MAX_PIXELS: usize = 64 * 1024 * 1024;

pub(super) fn rotate(mut rendered: RenderedPage, angle: f32) -> Result<RenderedPage, String> {
    if angle == 0.0 || rendered.error.is_some() {
        return Ok(rendered);
    }
    if rendered.request.tile.is_some() || rendered.request.kind != RequestKind::Pixels {
        return Err("NanoDoc upright rendering requires a whole-page pixel render".into());
    }
    let (width, height) = (rendered.width as usize, rendered.height as usize);
    let count = width
        .checked_mul(height)
        .filter(|count| *count > 0 && *count <= MAX_PIXELS)
        .ok_or("NanoDoc upright render exceeds the 64 megapixel limit")?;
    let words = rendered.rgba.into_words();
    if words.len() != count {
        return Err("NanoDoc upright render has inconsistent pixel dimensions".into());
    }
    let rotation = ViewRotation::new(angle);
    let size = [width as f32, height as f32];
    // Paper orientation follows the nearest quarter turn. Deskew rotates only
    // content within that fixed sheet, with white paper in uncovered corners.
    let paper = rotation.paper_size(size);
    let (out_width, out_height) = if paper == [size[1], size[0]] { (height, width) } else { (width, height) };
    let out_count = out_width
        .checked_mul(out_height)
        .filter(|count| *count > 0 && *count <= MAX_PIXELS)
        .ok_or("NanoDoc rotated page exceeds the 64 megapixel limit")?;
    let mut turned = Vec::new();
    turned.try_reserve_exact(out_count).map_err(|_| "not enough memory to turn the NanoDoc page")?;
    for y in 0..out_height {
        for x in 0..out_width {
            // Preserve exact quarter turns without interpolation or alpha changes.
            let exact = match angle {
                90.0 => Some((y, height - 1 - x)),
                180.0 => Some((width - 1 - x, height - 1 - y)),
                270.0 => Some((width - 1 - y, x)),
                _ => None,
            };
            let pixel = if let Some((sx, sy)) = exact {
                // Products are bounded by the checked pixel count above.
                *words.get(sy * width + sx).ok_or("invalid NanoDoc rotated pixel position")?
            } else {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                sample(&words, width, height, rotation.inverse_on_paper(p, size))
            };
            turned.push(pixel);
        }
    }
    // Each dimension is nonzero and at most MAX_PIXELS, which fits u32.
    rendered.width = out_width as u32;
    rendered.height = out_height as u32;
    rendered.rgba = turned.into();
    Ok(rendered)
}

/// Bilinear interpolation of premultiplied RGBA, with white paper outside the
/// source image. Interpolating the premultiplied channels avoids dark fringes.
fn sample(words: &[u32], width: usize, height: usize, [x, y]: [f32; 2]) -> u32 {
    let (x, y) = (x - 0.5, y - 0.5);
    if !x.is_finite() || !y.is_finite() || x < -1.0 || y < -1.0 || x >= width as f32 || y >= height as f32 {
        return u32::from_ne_bytes([255; 4]);
    }
    let (ix, iy) = (x.floor() as i64, y.floor() as i64);
    let (fx, fy) = (x - ix as f32, y - iy as f32);
    let mut rgba = [0.0_f32; 4];
    for (dx, dy, weight) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
        let pixel = usize::try_from(ix + dx)
            .ok()
            .zip(usize::try_from(iy + dy).ok())
            .filter(|(sx, sy)| *sx < width && *sy < height)
            // width * height was checked before sampling.
            .and_then(|(sx, sy)| words.get(sy * width + sx))
            .copied()
            .unwrap_or_else(|| u32::from_ne_bytes([255; 4]));
        for (channel, value) in rgba.iter_mut().zip(pixel.to_ne_bytes()) {
            *channel += f32::from(value) * weight;
        }
    }
    u32::from_ne_bytes(rgba.map(|channel| channel.round().clamp(0.0, 255.0) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use nanopdf_render::{RenderRequest, RenderWarning};

    #[test]
    fn fractional_rotation_keeps_rectangular_paper_and_fills_uncovered_corners_white() {
        for (angle, size) in [(3.0, (8, 4)), (13.25, (8, 4)), (-27.5, (8, 4)), (45.0, (4, 8)), (90.4, (4, 8)), (267.0, (4, 8))] {
            let rendered = RenderedPage {
                request: RenderRequest { page: 0, kind: RequestKind::Pixels, tile: None, scale: 1.0, tag: 0, preview: false },
                width: 8,
                height: 4,
                rgba: vec![u32::from_ne_bytes([0, 0, 0, 255]); 32].into(),
                error: None,
                text: None,
                warnings: vec![RenderWarning::ContentTruncated],
                millis: 0,
            };
            let rotated = rotate(rendered, angle).unwrap();
            assert_eq!((rotated.width, rotated.height), size, "paper orientation at {angle} degrees");
            assert_eq!(rotated.warnings, vec![RenderWarning::ContentTruncated]);
            let center = (rotated.height / 2 * rotated.width + rotated.width / 2) as usize;
            let pixels = rotated.rgba.into_words();
            assert_eq!(pixels[center].to_ne_bytes(), [0, 0, 0, 255]);
            assert!(pixels.iter().all(|p| p.to_ne_bytes()[3] == 255), "uncovered paper stays opaque");
            if angle == 45.0 {
                assert_eq!(pixels[3].to_ne_bytes(), [255; 4], "uncovered corners are white paper");
                assert!(
                    pixels.iter().any(|p| {
                        let red = p.to_ne_bytes()[0];
                        red > 0 && red < 255
                    }),
                    "bilinear edges blend with the paper"
                );
            }
        }
    }

    #[test]
    fn malformed_and_oversized_rasters_return_errors() {
        for (width, height, pixels) in [(0, 1, vec![]), (3, 3, vec![0]), (u32::MAX, u32::MAX, vec![])] {
            let rendered = RenderedPage {
                request: RenderRequest { page: 0, kind: RequestKind::Pixels, tile: None, scale: 1.0, tag: 0, preview: false },
                width,
                height,
                rgba: pixels.into(),
                error: None,
                text: None,
                warnings: vec![],
                millis: 0,
            };
            assert!(rotate(rendered, 13.25).is_err());
        }
    }
}
