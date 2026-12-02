/// Clockwise content rotation within axis-aligned paper.
/// Coordinates use points with y down. Unlike PDF `/Rotate`, the angle may be fractional.
#[derive(Clone, Copy, Debug)]
pub struct ViewRotation {
    sin: f32,
    cos: f32,
    quarter: u16,
}

impl ViewRotation {
    /// Non-finite angles fall back to the original orientation. Input adapters
    /// should reject them before constructing a display transform.
    pub fn new(degrees: f32) -> Self {
        let angle = if degrees.is_finite() { degrees.rem_euclid(360.0) } else { 0.0 };
        // Exact quarter turns keep page sizes and pixel permutations exact.
        let (sin, cos) = match angle {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            _ => angle.to_radians().sin_cos(),
        };
        Self { sin, cos, quarter: (angle / 90.0).round() as u16 % 4 }
    }

    /// The paper changes orientation by quarter turns; fractional deskew turns
    /// content around its centre without enlarging or tilting the paper itself.
    pub fn paper_size(self, [width, height]: [f32; 2]) -> [f32; 2] {
        if self.quarter % 2 == 1 { [height, width] } else { [width, height] }
    }

    pub fn point_on_paper(self, [x, y]: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let [width, height] = self.paper_size(size);
        let (x, y) = (x - size[0] / 2.0, y - size[1] / 2.0);
        [self.cos * x - self.sin * y + width / 2.0, self.sin * x + self.cos * y + height / 2.0]
    }

    pub fn inverse_on_paper(self, [x, y]: [f32; 2], size: [f32; 2]) -> [f32; 2] {
        let [width, height] = self.paper_size(size);
        let (x, y) = (x - width / 2.0, y - height / 2.0);
        [self.cos * x + self.sin * y + size[0] / 2.0, -self.sin * x + self.cos * y + size[1] / 2.0]
    }

    /// All four corners are required: opposite corners alone can collapse a
    /// rectangle at 45 degrees or omit the extrema of a rotated non-square page.
    pub fn rect(self, [x0, y0, x1, y1]: [f32; 4], size: [f32; 2]) -> [f32; 4] {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
            .map(|p| self.point_on_paper(p, size))
            .into_iter()
            .fold([f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY], |r, p| {
                [r[0].min(p[0]), r[1].min(p[1]), r[2].max(p[0]), r[3].max(p[1])]
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_includes_all_four_rotated_corners() {
        let bounds = ViewRotation::new(45.0).rect([100.0, 50.0, 300.0, 250.0], [400.0, 300.0]);
        let half = 100.0 * 2.0_f32.sqrt();
        for (actual, expected) in bounds.into_iter().zip([150.0 - half, 200.0 - half, 150.0 + half, 200.0 + half]) {
            assert!((actual - expected).abs() < 0.0001);
        }
    }

    #[test]
    fn paper_orientation_is_separate_from_fractional_content_rotation() {
        for (angle, paper) in [
            (3.0, [400.0, 300.0]),
            (-3.0, [400.0, 300.0]),
            (90.4, [300.0, 400.0]),
            (270.0, [300.0, 400.0]),
            (180.0, [400.0, 300.0]),
            (f32::NAN, [400.0, 300.0]),
        ] {
            let rotation = ViewRotation::new(angle);
            let size = [400.0, 300.0];
            assert_eq!(rotation.paper_size(size), paper);
            assert_eq!(rotation.point_on_paper([200.0, 150.0], size), [paper[0] / 2.0, paper[1] / 2.0]);
            for point in [[0.0, 0.0], [83.5, 217.25], [400.0, 300.0]] {
                let restored = rotation.inverse_on_paper(rotation.point_on_paper(point, size), size);
                assert!((restored[0] - point[0]).abs() < 0.0001 && (restored[1] - point[1]).abs() < 0.0001);
            }
        }
    }
}
