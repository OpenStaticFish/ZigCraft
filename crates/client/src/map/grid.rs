//! Map annotations in logical screen points. World ticks stay anchored at
//! multiples of a power of two while the terrain pans under the cursor.
use egui::{Align2, Color32, FontId, Painter, Rect, Stroke, pos2, vec2};
use zc_world::MapView;

fn spacing(per_point: f64, target: f64) -> i64 {
    ((per_point * target).ceil() as u64)
        .max(1)
        .next_power_of_two() as i64
}

// Integer iteration matters near the world limits, where adding one step
// to a large f32 may round back to the same coordinate.
fn ticks(center: f32, span: f64, side: f32) -> impl Iterator<Item = (i64, f32)> {
    let per_point = span / f64::from(side);
    let step = spacing(per_point, 112.);
    let left = f64::from(center) - span * 0.5;
    let first = (left / step as f64).ceil() as i64;
    let last = ((left + span) / step as f64).floor() as i64;
    (first..=last).map(move |index| {
        let world = index * step;
        (world, ((world as f64 - left) / per_point) as f32)
    })
}

pub(super) fn draw(map: &Painter, square: Rect, view: MapView) {
    let side = square.width();
    if side < 1. {
        return;
    }
    let span = f64::from(view.scale) * f64::from(view.width);
    let stroke = Stroke::new(1_f32, Color32::from_white_alpha(84));
    let font = FontId::monospace(12.);
    let ink = Color32::from_black_alpha(175);
    let label = |pos, text: String| {
        let galley = map.layout_no_wrap(text, font.clone(), Color32::WHITE);
        let rect = Rect::from_min_size(pos, galley.size());
        if square.shrink(2.).contains_rect(rect) {
            map.rect_filled(rect.expand(2.), 2., ink);
            map.galley(pos, galley, Color32::WHITE);
        }
    };
    for (world, offset) in ticks(view.center_x, span, side) {
        let x = square.left() + offset;
        map.vline(x, square.y_range(), stroke);
        label(pos2(x + 5., square.top() + 6.), format!("X {world}"));
    }
    for (world, offset) in ticks(view.center_z, span, side) {
        let y = square.top() + offset;
        map.hline(square.x_range(), y, stroke);
        if (24.0..side - 70.).contains(&offset) {
            label(pos2(square.left() + 6., y + 5.), format!("Z {world}"));
        }
    }
    let per_point = span / f64::from(side);
    let blocks = spacing(per_point, 120.);
    let width = (blocks as f64 / per_point) as f32;
    let start = square.left_bottom() + vec2(19., -20.);
    let end = start + vec2(width, 0.);
    map.rect_filled(
        Rect::from_min_max(start - vec2(9., 24.), end + vec2(9., 10.)),
        4.,
        ink,
    );
    map.text(
        start - vec2(0., 6.),
        Align2::LEFT_BOTTOM,
        format!("{blocks} blocks"),
        font.clone(),
        Color32::WHITE,
    );
    // The legacy readout uses framebuffer pixels, whereas the map and
    // its annotation geometry are specified in logical UI points.
    let per_pixel = per_point / f64::from(map.ctx().pixels_per_point());
    label(
        square.right_bottom() - vec2(138., 31.),
        format!("{per_pixel:.3} blocks/px"),
    );
    let bar = Stroke::new(2_f32, Color32::WHITE);
    map.line_segment([start, end], bar);
    for x in [start.x, end.x] {
        map.vline(x, (start.y - 4.)..=(start.y + 4.), bar);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panning_moves_labels_without_shifting_world_ticks() {
        let lines: Vec<_> = ticks(-75., 1024., 1024.).collect();
        assert_eq!(lines.first(), Some(&(-512, 75.)));
        assert!(lines.contains(&(0, 587.)));
        let shifted = ticks(25., 1024., 1024.);
        assert!(shifted.into_iter().any(|v| v == (0, 487.)));
    }

    #[test]
    fn scale_and_grid_are_bounded_across_zoom_and_world_limits() {
        for side in [446., 720., 2160.] {
            for span in [12.8, 1024., 32768.] {
                let scale = span / f64::from(side);
                let length = spacing(scale, 120.) as f64 / scale;
                assert!((120.0..240.).contains(&length));
                for center in [-2147400000., 0., 2147400000.] {
                    let lines: Vec<_> = ticks(center, span, side).collect();
                    assert!((1..=20).contains(&lines.len()));
                    for &(_, x) in &lines {
                        assert!((0.0..=side).contains(&x));
                    }
                    for pair in lines.windows(2) {
                        assert!(pair[1].0 > pair[0].0);
                        assert!(pair[1].1 - pair[0].1 >= 111.99);
                    }
                }
            }
        }
    }
}
