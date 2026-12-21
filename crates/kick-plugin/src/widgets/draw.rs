//! Drawing helpers shared by the waveform views.

use nih_plug_vizia::vizia::prelude::BoundingBox;
use nih_plug_vizia::vizia::vg;

/// One vertical min/max line per pixel column, centred in `b`. `fill` is the share of the
/// half-height that full scale reaches.
pub fn min_max_path(samples: &[f32], b: BoundingBox, fill: f32) -> vg::Path {
    let mut path = vg::Path::new();
    if samples.is_empty() {
        return path;
    }
    let columns = (b.w.max(1.0) as usize).max(1);
    let mid = b.y + b.h / 2.0;
    let half = b.h / 2.0 * fill;
    for col in 0..columns {
        let i0 = col * samples.len() / columns;
        let i1 = ((col + 1) * samples.len() / columns)
            .max(i0 + 1)
            .min(samples.len());
        if i0 >= samples.len() {
            break;
        }
        let (lo, hi) = samples[i0..i1]
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        if lo == 0.0 && hi == 0.0 {
            continue;
        }
        let x = b.x + col as f32 + 0.5;
        path.move_to(x, mid - hi.clamp(-1.0, 1.0) * half);
        path.line_to(x, mid - lo.clamp(-1.0, 1.0) * half + 0.5);
    }
    path
}
