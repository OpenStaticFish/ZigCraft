//! Map input in framebuffer coordinates. A slow map generation never blocks
//! interaction. Pan and zoom reproject the last completed texture immediately.
mod atlas;
mod grid;
mod navigation;
mod raster;
pub use raster::MapSource;

use crate::bindings::{Action, Bindings};
use anyhow::Result;
use egui::{Align2, Color32, Context, FontId, LayerId, Order, Rect, Shape, Stroke, pos2, vec2};
use glam::{DVec2, Vec2, Vec3};
use zc_platform::{ButtonId, InputFrame};
use zc_renderer::{Backend, Renderer, TextureId};
use zc_world::{MapPass, MapView, World};

const SIZE: u32 = 1024;
const MAP_UNITS: f32 = 256.;
const SCREEN_FRACTION: f32 = 0.91;
const MAX_ZOOM: f32 = 128.;

// The procedural sampler consumes f32 coordinates. Keep at least four
// representable steps across the reference span, without jumps at powers of two.
fn min_zoom(center: DVec2) -> f32 {
    (center.abs().max_element() as f32 * f32::EPSILON * 4. / MAP_UNITS).max(0.05)
}

fn bounded(center: DVec2) -> DVec2 {
    // A view opened immediately after a teleport must already be safe to
    // sample at maximum zoom, before the first input frame arrives.
    let limit = f64::from(i32::MAX) - f64::from(MAX_ZOOM * MAP_UNITS * 8.);
    center.clamp(DVec2::splat(-limit), DVec2::splat(limit))
}

fn approach(current: f64, target: f64, step: f32, tolerance: f32) -> f64 {
    let next = current + (target - current) * f64::from(step);
    if (target - next).abs() <= f64::from(tolerance) || (step > 0. && current == next) {
        // A float can stop advancing at large world coordinates. Reach an
        // exact final pose so that the completed raster remains reusable.
        target
    } else {
        next
    }
}

#[derive(Debug)]
pub struct Map {
    center: DVec2,
    zoom: f32,
    target_center: DVec2,
    target_zoom: f32,
    velocity: Vec2,
    keyboard: Vec3,
    navigation_down: Vec<ButtonId>,
    suppressed: Vec<ButtonId>,
    suppress_pan_stick: bool,
    drag: Option<Vec2>,
    drag_idle: f32,
    last_motion_ns: Option<u64>,
    pointer: Option<Vec2>,
    pointer_scale: Vec2,
    pointer_extent: [u32; 2],
    viewport: navigation::Viewport,
    pressed: Option<atlas::Control>,
    rasters: raster::Rasters,
}

impl Default for Map {
    fn default() -> Self {
        Self {
            center: DVec2::ZERO,
            zoom: 4.,
            target_center: DVec2::ZERO,
            target_zoom: 4.,
            velocity: Vec2::ZERO,
            keyboard: Vec3::ZERO,
            navigation_down: Vec::new(),
            suppressed: Vec::new(),
            suppress_pan_stick: false,
            drag: None,
            drag_idle: 0.,
            last_motion_ns: None,
            pointer: None,
            pointer_scale: Vec2::ONE,
            pointer_extent: [0; 2],
            viewport: navigation::Viewport::default(),
            pressed: None,
            rasters: raster::Rasters::default(),
        }
    }
}

impl Map {
    pub fn open(&mut self, eye: Vec3) {
        self.center = bounded(Vec2::new(eye.x, eye.z).as_dvec2());
        self.zoom = self.zoom.max(min_zoom(self.center));
        self.interrupt();
        self.suppressed.clear();
        self.suppress_pan_stick = false;
        self.pointer = None;
        self.rasters = raster::Rasters::default();
    }
    pub fn close<B: Backend>(&mut self, world: &mut impl MapSource, renderer: &mut Renderer<B>) {
        self.interrupt();
        world.cancel();
        self.rasters.clear(renderer);
    }
    /// Quantize only for the worker. The display keeps sub-block offsets
    /// even where a single f32 step spans many framebuffer pixels.
    pub fn view(&self) -> MapView {
        self.raster(self.center, self.zoom)
    }
    fn raster(&self, center: DVec2, zoom: f32) -> MapView {
        let quantized = center.as_vec2();
        // Cover the true viewport even when the nearest worker coordinate
        // lies outside it. Reprojection uses the actual raster span.
        let padding = (center - quantized.as_dvec2()).abs();
        let span = self.viewport.span(zoom);
        // Fit approximately one megapixel regardless of aspect ratio.
        // Quantize to even dimensions for a sample at the exact center.
        let aspect = (span.x / span.y).sqrt().clamp(0.5, 2.);
        let axis = |ratio: f64| (f64::from(SIZE / 2) * ratio).ceil() as u32 * 2;
        let (width, height) = (axis(aspect), axis(1. / aspect));
        let scale = ((span + padding * 2.) / DVec2::new(width.into(), height.into())).max_element();
        let mut rounded = scale as f32;
        if f64::from(rounded) < scale {
            rounded = rounded.next_up();
        }
        MapView {
            center_x: quantized.x,
            center_z: quantized.y,
            scale: rounded,
            width,
            height,
        }
    }
    pub fn ready(&self) -> bool {
        self.center == self.target_center
            && self.zoom == self.target_zoom
            && self.rasters.ready(self.view())
    }
    fn per_point(&self) -> f64 {
        f64::from(self.zoom * MAP_UNITS) * f64::from(self.viewport.scale)
            / f64::from(self.viewport.side)
    }

    fn project(&self, rect: Rect, world: DVec2) -> egui::Pos2 {
        let offset = ((world - self.center) / self.per_point()).as_vec2();
        rect.center() + vec2(offset.x, offset.y)
    }

    fn unproject(&self, rect: Rect, pos: egui::Pos2) -> DVec2 {
        let offset = pos - rect.center();
        self.center + Vec2::new(offset.x, offset.y).as_dvec2() * self.per_point()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_trace() {
        use zc_platform::InputEvent::{Pointer, Scroll};
        for hz in [20, 144] {
            let mut map = Map::default();
            let eye = Vec3::new(-512., 80., -256.);
            map.open(eye);
            let mut f = InputFrame::default();
            let tick = |m: &mut Map, f: &mut InputFrame| {
                m.input(f, &Bindings::default(), eye, [1280, 720], 1. / hz as f32);
                eprintln!(
                    "{hz} x={} v={} zoom={} target={}",
                    m.center.x, m.velocity.x, m.zoom, m.target_zoom
                );
                f.begin();
            };
            f.push(Pointer(Vec2::new(640., 360.)));
            f.button(ButtonId::Mouse(1), true);
            f.push(Pointer(Vec2::new(760., 360.)));
            tick(&mut map, &mut f);
            assert!((map.center.x + 699.546).abs() < 0.01);
            f.push(Pointer(Vec2::new(560., 360.)));
            tick(&mut map, &mut f);
            assert!(map.velocity.x > 0.);
            f.push(Pointer(Vec2::new(480., 360.)));
            f.button(ButtonId::Mouse(1), false);
            tick(&mut map, &mut f);
            assert!((map.center.x + 261.939).abs() < 0.01);
            tick(&mut map, &mut f);
            assert!(map.velocity.x > 0.);
            f.push(Scroll(Vec2::new(0., 0.025)));
            tick(&mut map, &mut f);
            assert_eq!(map.velocity, Vec2::ZERO);
            f.button(ButtonId::Key(100), true);
            f.button(ButtonId::Key(61), true);
            tick(&mut map, &mut f);
            assert!(map.target_center.x > map.center.x);
            let zoom = map.zoom;
            f.button(ButtonId::Key(100), false);
            f.button(ButtonId::Key(61), false);
            f.button(ButtonId::Key(32), true);
            tick(&mut map, &mut f);
            assert_eq!(map.target_center, Vec2::new(eye.x, eye.z).as_dvec2());
            assert_eq!(map.target_zoom, zoom);
        }
    }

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
        let destination = map.raster(map.target_center, map.target_zoom);
        map.rasters.set_ready_for_test(destination);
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
        assert_eq!(map.target_center, DVec2::ZERO);
        for _ in 0..30 {
            tick(&mut map, &InputFrame::default());
        }
        assert_eq!(map.center, DVec2::ZERO);
    }

    #[test]
    fn first_raster_and_smoothing_are_safe_at_extreme_coordinates() {
        let mut map = Map::default();
        map.open(Vec3::new(i32::MAX as f32, 0., i32::MIN as f32));
        assert!(map.view().is_valid());
        assert!(map.raster(map.target_center, MAX_ZOOM).is_valid());
        let x = map.center.x;
        assert_eq!(approach(x, x - 1e-6, 0.02, 1e-8), x - 1e-6);
        let close = map.raster(map.center - DVec2::X * 32., 0.05);
        assert!(close.is_valid());
        assert!(close.scale * SIZE as f32 >= 64. + 0.05 * MAP_UNITS);
    }

    #[test]
    fn wheel_anchors_terrain_beneath_cursor_and_respects_limits() {
        let mut map = Map::default();
        let mut input = InputFrame::default();
        input.pointer = Vec2::new(682., 500.);
        map.resize([1000, 1000], 1.);
        let point = |map: &Map| {
            map.unproject(map.viewport.terrain(), pos2(682., 500.))
                .to_array()
        };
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
