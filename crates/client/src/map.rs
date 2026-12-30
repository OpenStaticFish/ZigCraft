//! Map input in framebuffer coordinates. A slow map generation never blocks
//! interaction. Pan and zoom reproject the last completed texture immediately.
mod grid;

use crate::bindings::{Action, Bindings};
use anyhow::Result;
use egui::{Align2, Color32, Context, FontId, LayerId, Order, Rect, Shape, Stroke, pos2, vec2};
use glam::{Vec2, Vec3};
use zc_platform::{ButtonId, InputFrame};
use zc_renderer::{Backend, Renderer, TextureId};
use zc_world::{MapPass, MapView, World};

const SIZE: u32 = 1024;
const MAP_UNITS: f32 = 256.;
const SCREEN_FRACTION: f32 = 0.91;
const MAX_ZOOM: f32 = 128.;

fn bounded(center: Vec2) -> Vec2 {
    // A view opened immediately after a teleport must already be safe to
    // sample at maximum zoom, before the first input frame arrives.
    let limit = i32::MAX as f32 - MAX_ZOOM * MAP_UNITS;
    center.clamp(Vec2::splat(-limit), Vec2::splat(limit))
}

fn approach(current: f32, target: f32, step: f32, tolerance: f32) -> f32 {
    let next = current + (target - current) * step;
    if (target - next).abs() <= tolerance || (step > 0. && current == next) {
        // A float can stop advancing at large world coordinates. Reach an
        // exact final pose so that the completed raster remains reusable.
        target
    } else {
        next
    }
}

#[derive(Debug)]
pub struct Map {
    center: Vec2,
    zoom: f32,
    target_center: Vec2,
    target_zoom: f32,
    velocity: Vec2,
    drag: Option<Vec2>,
    loaded: Option<(MapView, MapPass)>,
}

impl Default for Map {
    fn default() -> Self {
        Self {
            center: Vec2::ZERO,
            zoom: 4.,
            target_center: Vec2::ZERO,
            target_zoom: 4.,
            velocity: Vec2::ZERO,
            drag: None,
            loaded: None,
        }
    }
}

impl Map {
    pub fn open(&mut self, eye: Vec3) {
        self.center = bounded(Vec2::new(eye.x, eye.z));
        self.target_center = self.center;
        self.target_zoom = self.zoom;
        self.velocity = Vec2::ZERO;
        self.drag = None;
        self.loaded = None;
    }
    pub fn close<B: Backend>(&mut self, world: &mut World, renderer: &mut Renderer<B>) {
        self.loaded = None;
        world.cancel_map();
        renderer.remove_texture(TextureId::MAP);
    }
    pub fn view(&self) -> MapView {
        Self::raster(self.center, self.zoom)
    }
    fn raster(center: Vec2, zoom: f32) -> MapView {
        MapView {
            center_x: center.x,
            center_z: center.y,
            scale: zoom * MAP_UNITS / SIZE as f32,
            width: SIZE,
            height: SIZE,
        }
    }
    pub fn ready(&self) -> bool {
        self.center == self.target_center
            && self.zoom == self.target_zoom
            && self.loaded == Some((self.view(), MapPass::Full))
    }
    pub fn input(
        &mut self,
        inputs: &InputFrame,
        bindings: &Bindings,
        eye: Vec3,
        [w, h]: [u32; 2],
        dt: f32,
    ) {
        let dt = dt.clamp(0., 0.1);
        let extent = Vec2::new(w as f32, h as f32);
        let side = (extent.min_element() * SCREEN_FRACTION).max(1.);
        let offset = inputs.pointer - extent * 0.5;
        let over_map = offset.abs().max_element() <= side * 0.5;
        let held = |action| f32::from(u8::from(bindings.held(inputs, action)));
        let rate =
            (held(Action::MapZoomIn) - held(Action::MapZoomOut)) * 2. * dt + inputs.scroll.y * 0.28;
        self.target_zoom = (self.target_zoom * (-rate).exp()).clamp(0.05, MAX_ZOOM);
        if inputs.scroll.y != 0. && over_map {
            // Wheel input is immediate. Anchor the world point in the
            // displayed view even if a keyboard animation is still running.
            self.center =
                bounded(self.center + offset * (self.zoom - self.target_zoom) * (MAP_UNITS / side));
            self.zoom = self.target_zoom;
            self.target_center = self.center;
            self.velocity = Vec2::ZERO;
        }
        self.zoom = approach(
            self.zoom,
            self.target_zoom,
            1. - (-30. * dt).exp(),
            self.target_zoom * 0.0001,
        );
        let pixel = self.zoom * MAP_UNITS / side;
        let left = ButtonId::Mouse(1);
        if over_map && inputs.pressed(left) {
            self.drag = Some(inputs.pointer);
            self.target_center = self.center;
            self.velocity = Vec2::ZERO;
        }
        if !inputs.held(left) {
            self.drag = None;
        }
        if let Some(last) = self.drag {
            let delta = (last - inputs.pointer) * pixel;
            self.center = bounded(self.center + delta);
            self.target_center = self.center;
            let speed = (delta / dt.max(0.001)).clamp_length_max(900. * self.zoom);
            self.velocity = self.velocity.lerp(speed, 1. - (-dt * 28.).exp());
            self.drag = Some(inputs.pointer);
        } else {
            self.velocity *= (-dt * 12.).exp();
            if self.velocity.length() < pixel {
                self.velocity = Vec2::ZERO;
            }
            let pan = bindings.movement(inputs).clamp_length_max(1.) * Vec2::new(1., -1.);
            self.target_center =
                bounded(self.target_center + (self.velocity + pan * 320. * self.zoom) * dt);
        }
        if bindings.pressed(inputs, Action::MapCenter) {
            self.target_center = bounded(Vec2::new(eye.x, eye.z));
            self.drag = None;
            self.velocity = Vec2::ZERO;
        }
        let step = 1. - (-35. * dt).exp();
        self.center = Vec2::new(
            approach(self.center.x, self.target_center.x, step, pixel * 0.1),
            approach(self.center.y, self.target_center.y, step, pixel * 0.1),
        );
    }
    pub fn update<B: Backend>(
        &mut self,
        world: &mut World,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        // Generate the destination once. Reproject the previous texture
        // while the camera eases, without restarting the worker each frame.
        world.request_map(Self::raster(self.target_center, self.target_zoom))?;
        if let Some(image) = world.poll_map()? {
            renderer.set_texture(
                TextureId::MAP,
                image.view.width,
                image.view.height,
                &image.rgba,
            )?;
            self.loaded = Some((image.view, image.pass));
        }
        Ok(())
    }
    pub fn draw(&self, ctx: &Context, eye: Vec3, forward: Vec3) {
        let screen = ctx.content_rect();
        let side = screen.size().min_elem() * SCREEN_FRACTION;
        let square = Rect::from_center_size(screen.center(), vec2(side, side));
        let painter = ctx.layer_painter(LayerId::new(Order::Middle, "map".into()));
        painter.rect_filled(screen, 0, Color32::from_black_alpha(185));
        painter.rect_filled(square.expand(5.), 4, Color32::from_rgb(21, 35, 42));
        let map = painter.with_clip_rect(square);
        let view = self.view();
        let anchor = |x, z| {
            let [u, v] = view.map_point(x, z);
            square.min + vec2(u, v) * (side / SIZE as f32)
        };
        if let Some((previous, _)) = self.loaded {
            let rect = Rect::from_center_size(
                anchor(previous.center_x, previous.center_z),
                vec2(side, side) * (previous.scale / view.scale),
            );
            map.image(
                egui::TextureId::User(TextureId::MAP.0.into()),
                rect,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            painter.text(
                square.center(),
                Align2::CENTER_CENTER,
                "Mapping terrain…",
                FontId::proportional(17.),
                Color32::LIGHT_GRAY,
            );
        }
        grid::draw(&map, square, view);
        let point = anchor(eye.x, eye.z);
        if square.contains(point) {
            let dir = vec2(forward.x, forward.z).normalized();
            let right = dir.rot90();
            let tri = vec![
                point + dir * 12.,
                point - dir * 8. + right * 7.,
                point - dir * 8. - right * 7.,
            ];
            map.add(Shape::convex_polygon(
                tri,
                Color32::from_rgb(255, 106, 86),
                Stroke::new(2_f32, Color32::WHITE),
            ));
        }
        let pos = ctx
            .pointer_hover_pos()
            .filter(|p| square.contains(*p))
            .unwrap_or(square.center());
        let cursor = (pos - square.min) * (SIZE as f32 / side);
        let [x, z] = view.world_point(cursor.x, cursor.y);
        let header = format!(
            "Cursor  X {x:.0}  Z {z:.0}     /     Center  {:.0}, {:.0}     /     Player  {:.0}, {:.0}     /     {:.0} blocks {}",
            self.center.x,
            self.center.y,
            eye.x,
            eye.z,
            self.zoom * MAP_UNITS,
            if self.ready() { "" } else { "  ·  updating" }
        );
        let font = FontId::proportional(14.);
        painter.text(
            square.center_top() - vec2(0., 5.),
            Align2::CENTER_BOTTOM,
            header,
            font.clone(),
            Color32::WHITE,
        );
        painter.text(
            square.center_bottom() + vec2(0., 5.),
            Align2::CENTER_TOP,
            "Drag to pan     /     Scroll or +/− to zoom     /     Space to center     /     M or Esc to close",
            font,
            Color32::WHITE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_ease_toward_one_raster_and_recenter_settles_exactly() {
        let mut map = Map::default();
        let mut input = InputFrame::default();
        let keys = Bindings::default();
        let tick = |map: &mut Map, inputs: &InputFrame| {
            map.input(inputs, &keys, Vec3::ZERO, [1280, 720], 1. / 60.);
        };
        input.button(ButtonId::Key(b'=' as u32), true);
        input.button(ButtonId::Key(b'd' as u32), true);
        tick(&mut map, &input);
        assert!(map.target_zoom < map.zoom && map.zoom < 4.);
        assert!(0. < map.center.x && map.center.x < map.target_center.x);
        let destination = Map::raster(map.target_center, map.target_zoom);
        map.loaded = Some((destination, MapPass::Full));
        assert!(!map.ready());
        input = InputFrame::default();
        for _ in 0..30 {
            tick(&mut map, &input);
        }
        assert!(map.ready());
        assert_eq!(map.view(), destination);
        input.button(ButtonId::Key(32), true);
        tick(&mut map, &input);
        assert!(map.center.x > 0.);
        assert_eq!(map.target_center, Vec2::ZERO);
        for _ in 0..30 {
            tick(&mut map, &InputFrame::default());
        }
        assert_eq!(map.center, Vec2::ZERO);
    }

    #[test]
    fn first_raster_and_smoothing_are_safe_at_extreme_coordinates() {
        let mut map = Map::default();
        map.open(Vec3::new(i32::MAX as f32, 0., i32::MIN as f32));
        assert!(map.view().is_valid());
        assert!(Map::raster(map.target_center, MAX_ZOOM).is_valid());
        let x = map.center.x;
        assert_eq!(approach(x, x - 128., 0.02, 0.01), x - 128.);
    }

    #[test]
    fn wheel_anchors_terrain_beneath_cursor_and_respects_limits() {
        let mut map = Map::default();
        let mut input = InputFrame::default();
        input.pointer = Vec2::new(682., 500.);
        let point = |map: &Map| map.view().world_point(716.8, 512.);
        let initial = point(&map);
        for wheel in [1., -1., 25., -40., 500.] {
            input.scroll.y = wheel;
            map.input(
                &input,
                &Bindings::default(),
                Vec3::ZERO,
                [1000, 1000],
                0.016,
            );
            assert!((point(&map)[0] - initial[0]).abs() < 0.002);
            assert!((0.05..=128.).contains(&map.zoom));
        }
    }
}
