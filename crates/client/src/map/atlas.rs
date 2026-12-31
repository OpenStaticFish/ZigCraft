//! The two instrument strips reserve space outside the terrain. All sizes
//! here are logical points, including pointer targets at fractional DPI.
use super::*;
use crate::gui::theme::*;
use egui::{Painter, Pos2};

pub(super) const STRIP: f32 = TARGET + 16.;
const PLAYER: Color32 = Color32::from_rgb(255, 117, 85);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Control {
    Out,
    In,
    Center,
    Close,
}

impl Control {
    fn layout(width: f32) -> [(Self, Rect); 4] {
        let mut x = width - 12.;
        [
            (Self::Close, 78.),
            (Self::Center, 100.),
            (Self::In, TARGET),
            (Self::Out, TARGET),
        ]
        .map(|(action, w)| {
            x -= w;
            let rect = Rect::from_min_size(pos2(x, 8.), vec2(w, TARGET));
            x -= if action == Self::In { 4. } else { GAP };
            (action, rect)
        })
    }

    pub(super) fn hit(width: f32, pos: Pos2) -> Option<Self> {
        Self::layout(width)
            .into_iter()
            .find_map(|(button, rect)| rect.contains(pos).then_some(button))
    }
}

fn arrow(p: &Painter, at: Pos2, dir: egui::Vec2, color: Color32) {
    let perp = dir.rot90();
    p.add(Shape::convex_polygon(
        vec![
            at + dir * 12.,
            at - dir * 7. + perp * 8.,
            at - dir * 7. - perp * 8.,
        ],
        color,
        Stroke::NONE,
    ));
}

fn marker(rect: Rect, point: Pos2, forward: Vec3) -> (Pos2, egui::Vec2, bool) {
    let safe = rect.shrink(21.);
    let offset = point - rect.center();
    let factor = (offset.abs() / (safe.size() * 0.5)).max_elem();
    if factor > 1. {
        (rect.center() + offset / factor, offset.normalized(), true)
    } else {
        let heading = vec2(forward.x, forward.z);
        (
            point,
            if heading.length_sq() > 0. {
                heading.normalized()
            } else {
                egui::Vec2::UP
            },
            false,
        )
    }
}

impl Map {
    pub fn draw(&self, ctx: &Context, eye: Vec3, forward: Vec3) {
        let screen = ctx.content_rect();
        let terrain = self.viewport.terrain();
        let p = ctx.layer_painter(LayerId::new(Order::Middle, "map".into()));
        p.rect_filled(screen, 0, PANEL);
        let map = p.with_clip_rect(terrain);
        map.rect_filled(terrain, 0, ROW);
        self.rasters.draw(&map, terrain, self);
        let player = Vec2::new(eye.x, eye.z).as_dvec2();
        let (at, dir, away) = marker(terrain, self.project(terrain, player), forward);
        let per_point = self.per_point();
        grid::draw(&map, terrain, self.center, per_point, at);
        map.circle(at, 16., INK, Stroke::new(2_f32, TEXT));
        if away {
            map.circle_filled(at, 14., PLAYER);
        }
        arrow(&map, at, dir, if away { INK } else { PLAYER });
        let hover = ctx.pointer_hover_pos();
        let cursor = hover.filter(|p| terrain.contains(*p));
        let [x, z] = self
            .unproject(terrain, cursor.unwrap_or(terrain.center()))
            .to_array();
        self.toolbar(&p, screen.width(), hover, cursor.is_some(), x, z);
        Self::footer(&p, terrain, eye, forward, away, per_point);
    }

    fn toolbar(&self, p: &Painter, width: f32, hover: Option<Pos2>, cursor: bool, x: f64, z: f64) {
        let middle = STRIP / 2.;
        let north = pos2(31., middle);
        p.circle_stroke(north, 18., Stroke::new(1_f32, SELECT));
        arrow(p, north, egui::Vec2::UP, MINT);
        p.text(
            pos2(57., middle),
            Align2::LEFT_CENTER,
            "N",
            FontId::proportional(BODY),
            MINT,
        );
        p.text(
            pos2(86., middle),
            Align2::LEFT_CENTER,
            "World atlas",
            FontId::proportional(23.),
            TEXT,
        );
        let mode = match self.zoom {
            z if z < 2. => "Local",
            z if z < 10. => "District",
            _ => "Region",
        };
        let status = if self.ready() {
            mode
        } else if self.rasters.detail.is_some() {
            "Refining…"
        } else {
            "Mapping…"
        };
        p.text(
            pos2(230., middle),
            Align2::LEFT_CENTER,
            status,
            FontId::proportional(DETAIL),
            MINT,
        );
        let controls = Control::layout(width);
        let end = controls[3].1.left() - 16.;
        let coords = format!("X {x:.0}   Z {z:.0}");
        let font = FontId::monospace(DETAIL);
        let galley = p.layout_no_wrap(coords, font.clone(), TEXT);
        let available = end - 310.;
        if galley.size().x <= available {
            let left = end - galley.size().x;
            if left > if width >= 1180. { 620. } else { 370. } {
                p.text(
                    pos2(left - 12., middle),
                    Align2::RIGHT_CENTER,
                    if cursor { "Cursor" } else { "Center" },
                    FontId::proportional(DETAIL),
                    MUTED,
                );
            }
            p.galley(pos2(left, middle - galley.size().y * 0.5), galley, TEXT);
        } else {
            for (dy, name, value) in [(-9., "X", x), (9., "Z", z)] {
                p.text(
                    pos2(end, middle + dy),
                    Align2::RIGHT_CENTER,
                    format!("{name} {value:.0}"),
                    font.clone(),
                    TEXT,
                );
            }
        }
        if width >= 1180. {
            p.text(
                pos2(335., middle),
                Align2::LEFT_CENTER,
                "Drag to pan   /   Scroll to zoom",
                FontId::proportional(DETAIL),
                MUTED,
            );
        }
        for (action, rect) in controls {
            let (text, size) = match action {
                Control::Out => ("−", 24.),
                Control::In => ("+", 24.),
                Control::Center => ("Recenter", BODY),
                Control::Close => ("Close", BODY),
            };
            let over = self.drag.is_none() && hover.is_some_and(|pos| rect.contains(pos));
            let pressed = over && self.pressed == Some(action);
            let disabled = match action {
                Control::Out => self.target_zoom >= MAX_ZOOM,
                Control::In => self.target_zoom <= min_zoom(self.target_center),
                _ => false,
            };
            let (fill, color) = if disabled {
                (INK, MUTED)
            } else if pressed {
                (MINT, INK)
            } else if over || action == Control::Center {
                (SELECT, MINT)
            } else {
                (ROW, TEXT)
            };
            p.rect_filled(rect, 5, fill);
            if over && !disabled {
                p.rect_stroke(rect, 5, Stroke::new(2_f32, MINT), egui::StrokeKind::Inside);
            }
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(size),
                color,
            );
        }
    }

    fn footer(p: &Painter, terrain: Rect, eye: Vec3, forward: Vec3, away: bool, per_point: f64) {
        let y = terrain.bottom() + STRIP / 2.;
        let width = terrain.width();
        let heading = forward
            .x
            .atan2(-forward.z)
            .to_degrees()
            .round()
            .rem_euclid(360.);
        p.text(
            pos2(16., y - 10.),
            Align2::LEFT_CENTER,
            format!(
                "Player   {heading:03.0}°{}",
                if away { "   /   Off map" } else { "" }
            ),
            FontId::proportional(DETAIL),
            PLAYER,
        );
        p.text(
            pos2(16., y + 10.),
            Align2::LEFT_CENTER,
            format!("X {:.0}   Z {:.0}", eye.x, eye.z),
            FontId::monospace(DETAIL),
            TEXT,
        );
        let legend = [
            ("Water", [54, 152, 184]),
            ("Forest", [54, 117, 82]),
            ("Grass", [164, 192, 104]),
            ("Dry", [228, 178, 99]),
            ("Peaks", [211, 217, 211]),
        ];
        let gap = ((width - 390.) / legend.len() as f32).min(105.);
        let left = 250. + (width - 390. - gap * legend.len() as f32) * 0.5;
        for (i, (name, [r, g, b])) in legend.into_iter().enumerate() {
            let x = left + i as f32 * gap;
            p.rect_filled(
                Rect::from_min_size(pos2(x, y - 6.), vec2(12., 12.)),
                2,
                Color32::from_rgb(r, g, b),
            );
            p.text(
                pos2(x + 18., y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(DETAIL),
                TEXT,
            );
        }
        grid::scale(p, pos2(width - 20., y), per_point);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_platform::InputEvent;

    #[test]
    fn controls_take_complete_clicks_only_and_never_start_a_drag() {
        for (extent, scale) in [([760, 980], 1.), ([1920, 1080], 1.5), ([3840, 2160], 2.)] {
            let mut map = Map::default();
            map.resize(extent, scale);
            let width = extent[0] as f32 / scale;
            let [close, center, plus, minus] = Control::layout(width).map(|(_, r)| {
                let pt = r.center() * scale;
                Vec2::new(pt.x, pt.y)
            });
            let eye = Vec3::new(20., 50., -40.);
            let click = |map: &mut Map, start, end| {
                let mut f = InputFrame::default();
                f.push(InputEvent::Pointer(start));
                f.button(ButtonId::Mouse(1), true);
                f.push(InputEvent::Pointer(end));
                f.button(ButtonId::Mouse(1), false);
                let close = map.input(&f, &Bindings::default(), eye, extent, 0.016);
                assert!(map.drag.is_none() && map.pressed.is_none());
                close
            };
            assert!(!click(&mut map, plus, close));
            assert_eq!(map.target_zoom, 4.);
            assert!(!click(&mut map, plus, plus));
            assert_eq!(map.target_zoom, 2.);
            assert!(!click(&mut map, minus, minus));
            assert_eq!(map.target_zoom, 4.);
            assert!(!click(&mut map, center, center));
            assert_eq!(map.target_center, DVec2::new(20., -40.));
            assert!(click(&mut map, close, close));
        }
    }

    #[test]
    fn player_bearing_intersects_inset_edge_in_every_quadrant() {
        for size in [vec2(760., 1000.), vec2(1920., 600.)] {
            let rect = Rect::from_min_size(pos2(0., STRIP), size);
            for dx in [-2., 2.] {
                for dy in [-1., 1.] {
                    let offset = vec2(dx, dy) * 10000.;
                    let (at, dir, away) = marker(rect, rect.center() + offset, Vec3::X);
                    assert!(
                        away && rect.shrink(20.).contains(at) && !rect.shrink(22.).contains(at)
                    );
                    assert!(dir.dot(offset.normalized()) > 0.9999);
                    assert!((at - rect.center()).normalized().dot(dir) > 0.9999);
                }
            }
            assert_eq!(
                marker(rect, rect.center(), Vec3::X),
                (rect.center(), vec2(1., 0.), false)
            );
        }
    }
}
