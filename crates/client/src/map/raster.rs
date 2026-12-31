use super::*;
use zc_world::MapImage;

// Public user texture, below the egui managed range (4096+).
const OVERVIEW: TextureId = TextureId(16);
const PREVIEW_SIZE: u32 = 256;

fn span(view: MapView) -> f32 {
    view.scale * view.width as f32
}

fn coverage(image: MapView, camera: MapView) -> f32 {
    let half = (span(image) + span(camera)) * 0.5;
    let overlap = |delta: f32| (half - delta.abs()).clamp(0., span(image).min(span(camera)));
    overlap(image.center_x - camera.center_x) * overlap(image.center_z - camera.center_z)
}

#[derive(Debug, Default)]
pub(super) struct Rasters {
    active: Option<(u64, MapView)>,
    destination: Option<MapView>,
    received: bool,
    deferred: Option<MapImage>,
    overview: Option<MapView>,
    pub(super) detail: Option<(MapView, MapPass)>,
}

impl Rasters {
    pub(super) fn clear<B: Backend>(&mut self, renderer: &mut Renderer<B>) {
        *self = Self::default();
        renderer.remove_texture(TextureId::MAP);
        renderer.remove_texture(OVERVIEW);
    }

    // Let at least one pass finish before superseding a request. World
    // coalesces identical views, including resident revision refreshes.
    fn next(&self, destination: MapView, moving: bool) -> MapView {
        if !self.received
            && let Some((_, view)) = self.active
        {
            return view;
        }
        if !moving {
            return destination;
        }
        // Spend the same sample budget as a coarse pass on extra coverage.
        // Keep the high resolution image above it until detail catches up.
        let width = span(destination);
        if let Some(wide) = self.overview
            && (2. * width..=6. * width).contains(&span(wide))
            && (wide.center_x - destination.center_x)
                .abs()
                .max((wide.center_z - destination.center_z).abs())
                < width * 0.5
        {
            return wide;
        }
        MapView {
            scale: (width * 3.).min(MAX_ZOOM * MAP_UNITS * 2.) / PREVIEW_SIZE as f32,
            width: PREVIEW_SIZE,
            height: PREVIEW_SIZE,
            ..destination
        }
    }

    fn requested(&mut self, id: u64, view: MapView) {
        if self.active != Some((id, view)) {
            self.active = Some((id, view));
            self.received = false;
            self.deferred = None;
        }
    }

    fn accept<B: Backend>(
        &mut self,
        image: MapImage,
        camera: MapView,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        if self.active != Some((image.request, image.view)) {
            return Ok(());
        }
        self.received = true;
        let view = image.view;
        let overview = view.width == PREVIEW_SIZE;
        if image.pass == MapPass::Coarse
            && (self.detail == Some((view, MapPass::Full))
                || self
                    .deferred
                    .as_ref()
                    .is_some_and(|old| old.pass == MapPass::Full))
        {
            return Ok(());
        }
        let old = if overview {
            self.overview
        } else {
            self.detail.map(|v| v.0)
        };
        if let Some(old) = old
            && view != camera
            && coverage(view, camera) < coverage(old, camera)
        {
            // The worker won't redeliver a completed request. Keep its
            // newest pass until it covers at least as much of the camera.
            self.deferred = Some(image);
            return Ok(());
        }
        self.deferred = None;
        renderer.set_texture(
            if overview { OVERVIEW } else { TextureId::MAP },
            view.width,
            view.height,
            &image.rgba,
        )?;
        if overview {
            self.overview = Some(view);
        } else {
            self.detail = Some((view, image.pass));
        }
        Ok(())
    }

    fn poll<B: Backend>(
        &mut self,
        incoming: Option<MapImage>,
        camera: MapView,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        if let Some(image) = incoming {
            self.accept(image, camera, renderer)?;
        }
        if self
            .deferred
            .as_ref()
            .is_some_and(|image| coverage(image.view, camera) > 0.)
            && let Some(image) = self.deferred.take()
        {
            self.accept(image, camera, renderer)?;
        }
        Ok(())
    }

    pub(super) fn draw(&self, painter: &egui::Painter, square: Rect, camera: MapView) {
        let mut visible = false;
        let mut last = None;
        let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        for (texture, raster) in [
            (OVERVIEW, self.overview),
            (TextureId::MAP, self.detail.map(|v| v.0)),
        ] {
            let Some(view) = raster else { continue };
            let id = egui::TextureId::User(texture.0.into());
            last = Some(id);
            if coverage(view, camera) > 0. {
                let [u, v] = camera.map_point(view.center_x, view.center_z);
                let center = square.min + vec2(u, v) * (square.width() / SIZE as f32);
                let rect =
                    Rect::from_center_size(center, square.size() * (span(view) / span(camera)));
                painter.image(id, rect, uv, Color32::WHITE);
                visible = true;
            }
        }
        if !visible {
            // A teleport or unbounded pan can leave both footprints. Show
            // the previous image explicitly as a reference, never as terrain
            // under unrelated world coordinates.
            let label = if let Some(id) = last {
                let inset = Rect::from_center_size(square.center(), square.size() * 0.32);
                painter.image(id, inset, uv, Color32::WHITE);
                inset.center_bottom() + vec2(0., 15.)
            } else {
                square.center()
            };
            painter.text(
                label,
                Align2::CENTER_CENTER,
                if last.is_some() {
                    "Previous view · mapping terrain…"
                } else {
                    "Mapping terrain…"
                },
                FontId::proportional(17.),
                Color32::LIGHT_GRAY,
            );
        }
    }
}

impl Map {
    pub fn update<B: Backend>(
        &mut self,
        world: &mut World,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        self.rasters
            .poll(world.poll_map()?, self.view(), renderer)?;
        let destination = Self::raster(self.target_center, self.target_zoom);
        let previous = self.rasters.destination.replace(destination);
        let moving =
            previous.is_some_and(|last| last != destination) || self.velocity != Vec2::ZERO;
        let view = self.rasters.next(destination, moving);
        let id = world.request_map(view)?;
        self.rasters.requested(id, view);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_platform::InputEvent;
    use zc_renderer::recording::Recorder;

    fn image(request: u64, view: MapView, pass: MapPass) -> MapImage {
        MapImage {
            request,
            view,
            pass,
            revision: 0,
            rgba: vec![255; (view.width * view.height * 4) as usize],
        }
    }

    #[test]
    fn delayed_detail_keeps_the_larger_footprint_until_handoff() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let initial = Map::raster(Vec2::ZERO, 4.);
        let destination = Map::raster(Vec2::new(1024., 0.), 4.);
        let mut rasters = Rasters {
            detail: Some((initial, MapPass::Full)),
            ..Default::default()
        };
        rasters.requested(1, destination);
        let first_overlap = Map::raster(Vec2::X, 4.);
        rasters.poll(
            Some(image(1, destination, MapPass::Full)),
            first_overlap,
            &mut renderer,
        )?;
        for x in [1., 256., 513., 1024.] {
            let camera = Map::raster(Vec2::new(x, 0.), 4.);
            rasters.poll(None, camera, &mut renderer)?;
            let visible = coverage(rasters.detail.unwrap().0, camera);
            assert!(visible >= 512. * 1024.);
        }
        assert_eq!(rasters.detail, Some((destination, MapPass::Full)));
        Ok(())
    }

    #[test]
    fn early_full_recenter_result_is_promoted_without_redelivery() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let mut map = Map::default();
        let initial = map.view();
        map.rasters.detail = Some((initial, MapPass::Full));
        let eye = Vec3::new(-4096., 80., -256.);
        let mut f = InputFrame::default();
        f.button(ButtonId::Key(32), true);
        let tick = |map: &mut Map, f: &InputFrame| {
            map.input(f, &Bindings::default(), eye, [1280, 720], 1. / 144.);
        };
        tick(&mut map, &f);
        f.begin();
        let destination = Map::raster(map.target_center, map.target_zoom);
        map.rasters.requested(2, destination);
        map.rasters.poll(
            Some(image(2, destination, MapPass::Full)),
            map.view(),
            &mut renderer,
        )?;
        assert_eq!(map.rasters.detail, Some((initial, MapPass::Full)));
        for _ in 0..60 {
            tick(&mut map, &f);
            map.rasters.poll(None, map.view(), &mut renderer)?;
            map.rasters.requested(2, destination);
        }
        assert!(map.ready());
        Ok(())
    }

    #[test]
    fn slow_worker_during_drag_and_reopen() -> Result<()> {
        for hz in [20, 144] {
            let mut renderer = Renderer::new(Recorder::default());
            let mut map = Map::default();
            let eye = Vec3::new(-512., 80., -256.);
            map.open(eye);
            let initial = map.view();
            map.rasters.requested(1, initial);
            let mut f = InputFrame::default();
            f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
            f.button(ButtonId::Mouse(1), true);
            let keys = Bindings::default();
            for frame in 1..=hz / 4 {
                let dx = 1200. * frame as f32 / hz as f32;
                f.push(InputEvent::Pointer(Vec2::new(640. + dx, 360.)));
                map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
                assert!((map.center.x - (eye.x - dx * 1024. / 655.2)).abs() < 0.01);
                assert_eq!(map.rasters.next(map.view(), true), initial);
                f.begin();
            }
            let dragged = map.view();
            map.rasters
                .accept(image(1, initial, MapPass::Coarse), dragged, &mut renderer)?;
            assert_eq!(map.view(), dragged);
            assert!(coverage(initial, dragged) > 0.);
            let wide = map.rasters.next(dragged, true);
            assert!(span(wide) >= 2. * span(dragged));
            map.rasters.requested(2, wide);
            map.rasters
                .accept(image(2, wide, MapPass::Full), dragged, &mut renderer)?;
            map.rasters.requested(2, wide);
            f.push(InputEvent::Pointer(Vec2::new(1450., 360.)));
            map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
            let outside = map.view();
            assert_eq!(coverage(initial, outside), 0.);
            assert!(coverage(wide, outside) > 0.);
            f.begin();
            f.push(InputEvent::Focus(false));
            f.push(InputEvent::Focus(true));
            map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
            assert_eq!(map.velocity, Vec2::ZERO);
            assert!(map.drag.is_none());
            assert_eq!(map.rasters.next(outside, false), outside);
            map.rasters.requested(3, outside);
            map.rasters
                .accept(image(3, outside, MapPass::Full), outside, &mut renderer)?;
            map.rasters
                .accept(image(1, initial, MapPass::Full), outside, &mut renderer)?;
            assert!(map.ready());
            map.rasters.clear(&mut renderer);
            map.open(eye);
            map.rasters.requested(4, initial);
            map.rasters
                .accept(image(1, initial, MapPass::Full), initial, &mut renderer)?;
            assert!(!map.ready());
            assert!(map.rasters.overview.is_none());
        }
        Ok(())
    }
}
