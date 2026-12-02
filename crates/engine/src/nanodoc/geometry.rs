use super::SelectionFailure;
use nanopdf_render::PageInfo;

/// NanoDoc deskews the crop to an upright page. Undo that correction around its centre.
#[derive(Clone, Copy)]
pub(super) struct PageTransform {
    source: [f32; 2],
    target: [f32; 2],
    scale: f32,
    sin: f32,
    cos: f32,
}

impl PageTransform {
    pub(super) fn new(info: &PageInfo, correction: f32) -> Result<Self, SelectionFailure> {
        if !correction.is_finite() {
            return Err(SelectionFailure::Data("invalid page rotation"));
        }
        if ![info.width, info.height].iter().all(|v| v.is_finite() && *v > 0.0 && *v <= 1_000_000.0) {
            return Err(SelectionFailure::PageGeometry("invalid page dimensions"));
        }
        let [x0, y0, x1, y1] = info.crop;
        let crop = [x1 - x0, y1 - y0];
        if !crop.iter().all(|v| v.is_finite() && *v > 0.0 && *v <= 1_000_000.0) {
            return Err(SelectionFailure::PageGeometry("invalid CropBox dimensions"));
        }
        let unscaled = if info.rotation % 180 == 90 { [crop[1], crop[0]] } else { crop };
        let scale = info.width / unscaled[0];
        let scale_y = info.height / unscaled[1];
        if !scale.is_finite() || scale <= 0.0 || !scale_y.is_finite() || (scale - scale_y).abs() > scale * 0.001 {
            return Err(SelectionFailure::PageGeometry("inconsistent page scale"));
        }
        let angle = correction.rem_euclid(360.0);
        let quarter = (angle / 90.0).round() as u16 % 4;
        let target = [info.width, info.height];
        // Service boxes are unscaled PDF user-space points, even with /UserUnit.
        let source = if quarter % 2 == 1 { [unscaled[1], unscaled[0]] } else { unscaled };
        let (sin, cos) = angle.to_radians().sin_cos();
        Ok(Self { source, target, scale, sin, cos })
    }

    pub(super) fn point(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let [x, y] = [x - self.source[0] / 2.0, y - self.source[1] / 2.0];
        [(self.cos * x - self.sin * y) * self.scale + self.target[0] / 2.0, (self.sin * x + self.cos * y) * self.scale + self.target[1] / 2.0]
    }

    pub(super) fn glyph(self, [x0, y0, x1, y1]: [f32; 4]) -> Option<([f32; 4], [[f32; 2]; 4])> {
        if ![x0, y0, x1, y1].iter().all(|v| v.is_finite() && v.abs() <= 1_000_000.0) || x1 <= x0 || y1 <= y0 {
            return None;
        }
        let quad = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(|p| self.point(p));
        if !quad.iter().flatten().all(|v| v.is_finite() && v.abs() <= 1_000_000_000.0) {
            return None;
        }
        let rect = quad.iter().fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |r, p| {
            [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])]
        });
        // Off-page service geometry cannot make selectable invisible text outside the crop.
        (rect[2] > 0.0 && rect[3] > 0.0 && rect[0] < self.target[0] && rect[1] < self.target[1]).then_some((rect, quad))
    }
}
