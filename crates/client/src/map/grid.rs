//! Map annotations in logical screen points. World ticks stay anchored at
//! multiples of a power of two while the terrain pans under the cursor.
use crate::gui::theme::{DETAIL, INK, MINT, TEXT};
use egui::{Align2, Color32, FontId, Painter, Pos2, Rect, Stroke, pos2, vec2};
use glam::DVec2;

fn spacing(per_point: f64, target: f64) -> i64 {
    ((per_point * target).ceil() as u64)
        .max(1)
        .next_power_of_two() as i64
}

// Integer iteration matters near the world limits, where adding one step
// to a large f32 may round back to the same coordinate.
fn ticks(center: f64, span: f64, side: f32) -> impl Iterator<Item = (i64, f32)> {
    let per_point = span / f64::from(side);
    let step = spacing(per_point, 112.);
    let left = center - span * 0.5;
    let first = (left / step as f64).ceil() as i64;
    let last = ((left + span) / step as f64).floor() as i64;
    (first..=last).map(move |index| {
        let world = index * step;
        (world, ((world as f64 - left) / per_point) as f32)
    })
}

pub(super) fn draw(map: &Painter, rect: Rect, center: DVec2, per_point: f64, player: Pos2) {
    let stroke = |world| {
        Stroke::new(
            1_f32,
            Color32::from_white_alpha(if world == 0 { 100 } else { 49 }),
        )
    };
    let font = FontId::monospace(13.);
    let avoid = Rect::from_center_size(player, vec2(50., 50.));
    let label = |pos, text: String| {
        let galley = map.layout_no_wrap(text, font.clone(), TEXT);
        let bounds = Rect::from_min_size(pos, galley.size()).expand(3.);
        if rect.shrink(2.).contains_rect(bounds) && !bounds.intersects(avoid) {
            map.rect_filled(bounds, 3., INK.gamma_multiply(0.86));
            map.galley(pos, galley, TEXT);
        }
    };
    let axis = |center, length| ticks(center, per_point * f64::from(length), length);
    for (world, offset) in axis(center.x, rect.width()) {
        let x = rect.left() + offset;
        map.vline(x, rect.y_range(), stroke(world));
        label(pos2(x + 6., rect.top() + 9.), format!("X {world}"));
    }
    for (world, offset) in axis(center.y, rect.height()) {
        let y = rect.top() + offset;
        map.hline(rect.x_range(), y, stroke(world));
        if offset >= 30. {
            label(pos2(rect.left() + 9., y + 6.), format!("Z {world}"));
        }
    }
}

fn scale_blocks(per_point: f64) -> f64 {
    (per_point * 56.).log2().ceil().exp2()
}

pub(super) fn scale(map: &Painter, right: Pos2, per_point: f64) {
    let blocks = scale_blocks(per_point);
    let width = (blocks / per_point) as f32;
    let end = right + vec2(0., 11.);
    let start = end - vec2(width, 0.);
    map.text(
        end - vec2(0., 6.),
        Align2::RIGHT_BOTTOM,
        format!("{blocks} block{}", if blocks == 1. { "" } else { "s" }),
        FontId::proportional(DETAIL),
        TEXT,
    );
    let bar = Stroke::new(2_f32, MINT);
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
                let length = scale_blocks(scale) / scale;
                assert!((56.0..112.).contains(&length));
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
