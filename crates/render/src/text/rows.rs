//! Visual baseline bands shared by prose, forms and tables.
use super::order::Seg;

fn same_band(center: f64, height: f64, baseline: f64, band_height: f64) -> bool {
    (center - baseline).abs() < height.min(band_height) * 0.6
}

/// Source-line indexes in visual row order, paired with their new row numbers.
/// Keeps each supplied line intact, including logical script order and repeated text.
/// Invalid rectangles are left at the end in source order.
pub fn visual_line_order(rects: &[[f32; 4]]) -> Vec<(usize, u32)> {
    let valid = |r: &[f32; 4]| r.iter().all(|v| v.is_finite()) && r[2] >= r[0] && r[3] > r[1];
    let center = |r: &[f32; 4]| (f64::from(r[1]) + f64::from(r[3])) * 0.5;
    let mut lines: Vec<_> = rects.iter().enumerate().filter(|(_, r)| valid(r)).collect();
    lines.sort_by(|(a, ar), (b, br)| center(ar).total_cmp(&center(br)).then(ar[0].total_cmp(&br[0])).then(a.cmp(b)));
    let mut out = Vec::with_capacity(rects.len());
    let mut band = Vec::new();
    let (mut baseline, mut height, mut row) = (0.0, 0.0, 0u32);
    let emit = |band: &mut Vec<(usize, &[f32; 4])>, out: &mut Vec<(usize, u32)>, row: u32| {
        band.sort_by(|(a, ar), (b, br)| ar[0].total_cmp(&br[0]).then(a.cmp(b)));
        out.extend(band.drain(..).map(|(index, _)| (index, row)));
    };
    for (index, rect) in lines {
        let h = f64::from(rect[3]) - f64::from(rect[1]);
        if !band.is_empty() && !same_band(center(rect), h, baseline, height) {
            emit(&mut band, &mut out, row);
            row = row.saturating_add(1);
        }
        if band.is_empty() {
            baseline = center(rect);
            height = h;
        }
        band.push((index, rect));
    }
    emit(&mut band, &mut out, row);
    for (index, _) in rects.iter().enumerate().filter(|(_, r)| !valid(r)) {
        row = row.saturating_add(1);
        out.push((index, row));
    }
    out
}

/// Join same-line segments across arbitrary cell/column gaps. A fixed baseline
/// band prevents small successive offsets from chaining separate lines together.
/// Sorting bands and their members costs O(segments log segments).
pub(super) fn merge_lines(segments: &mut Vec<Seg>) {
    segments.sort_by(|a, b| a.cy().total_cmp(&b.cy()).then(a.bbox[0].total_cmp(&b.bbox[0])));
    let mut rows = Vec::with_capacity(segments.len());
    let mut band = Vec::new();
    let mut baseline = 0.0;
    let mut height = 0.0f32;
    for segment in segments.drain(..) {
        if !band.is_empty() && !same_band(f64::from(segment.cy()), f64::from(segment.h), f64::from(baseline), f64::from(height)) {
            emit_band(&mut band, &mut rows);
        }
        if band.is_empty() {
            baseline = segment.cy();
            height = segment.h;
        }
        band.push(segment);
    }
    emit_band(&mut band, &mut rows);
    *segments = rows;
}

fn emit_band(band: &mut Vec<Seg>, rows: &mut Vec<Seg>) {
    band.sort_by(|a, b| a.bbox[0].total_cmp(&b.bbox[0]));
    let mut current: Option<Seg> = None;
    for segment in band.drain(..) {
        if let Some(row) = current.as_mut()
            && segment.bbox[0] >= row.bbox[2]
        {
            row.merge(segment);
        } else {
            // Distinct text overprinted by a form appearance stays in whole runs;
            // merging its glyphs by x would interleave unrelated words.
            if let Some(row) = current.replace(segment) {
                rows.push(row);
            }
        }
    }
    if let Some(row) = current {
        rows.push(row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_lines_use_fixed_visual_bands_and_keep_every_index() {
        let rects = [
            [10., 40., 50., 50.],
            [210., 10., 250., 20.],
            [10., 10., 50., 20.],
            [10., 10., 50., 20.],
            [110., 15., 150., 25.],
            [210., 20., 250., 30.],
            [0., f32::NAN, 10., 20.],
        ];
        assert_eq!(visual_line_order(&rects), [(2, 0), (3, 0), (4, 0), (1, 0), (5, 1), (0, 2), (6, 3)]);
        assert!(visual_line_order(&[]).is_empty());
    }
}
