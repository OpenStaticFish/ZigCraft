use super::*;
use zc_world::MapImage;

/// Nonblocking source of progressively refined map images. Request IDs
/// distinguish late completions, including across cancellation and reopen.
pub trait MapSource {
    fn poll(&mut self) -> Result<Option<MapImage>>;
    fn request(&mut self, view: MapView) -> Result<u64>;
    fn cancel(&mut self);
}

impl MapSource for World {
    fn poll(&mut self) -> Result<Option<MapImage>> {
        Ok(self.poll_map()?)
    }

    fn request(&mut self, view: MapView) -> Result<u64> {
        Ok(self.request_map(view)?)
    }

    fn cancel(&mut self) {
        self.cancel_map();
    }
}

// Public user texture, below the egui managed range (4096+).
const OVERVIEW: TextureId = TextureId(16);
const PREVIEW_SIZE: u32 = 256;

fn span(view: MapView) -> f32 {
    view.scale * view.width as f32
}

fn placement(camera: &Map, square: Rect, view: MapView, pass: MapPass) -> (Rect, Rect) {
    let center = camera.project(square, Vec2::new(view.center_x, view.center_z).as_dvec2());
    let rect = Rect::from_center_size(
        center,
        square.size() * (span(view) / (camera.zoom * MAP_UNITS)),
    );
    // The worker samples at integer offset step / 2 within each group.
    // Even groups are already centered. Full and odd groups need half a
    // texel of UV bias; the clamp sampler extends the last texel to the edge.
    let step = match pass {
        MapPass::Full => 1,
        MapPass::Coarse => view.coarse_step(),
    };
    let bias = (step % 2) as f32 * 0.5;
    let uv = Rect::from_min_size(
        pos2(bias / view.width as f32, bias / view.height as f32),
        egui::Vec2::splat(1.),
    );
    (rect, uv)
}

/// Visible terrain is measured against the unpadded display square, never
/// against a worker footprint enlarged to compensate for f32 rounding.
#[derive(Clone, Copy)]
struct Display {
    center: DVec2,
    span: f64,
}

impl Display {
    fn footprint(view: MapView) -> Self {
        Self {
            center: DVec2::new(f64::from(view.center_x), f64::from(view.center_z)),
            span: f64::from(span(view)),
        }
    }

    fn coverage(self, image: MapView) -> f64 {
        let width = f64::from(span(image));
        let half = (width + self.span) * 0.5;
        let overlap = |delta: f64| (half - delta.abs()).clamp(0., width.min(self.span));
        overlap(f64::from(image.center_x) - self.center.x)
            * overlap(f64::from(image.center_z) - self.center.y)
    }
}

#[derive(Debug, Default)]
pub(super) struct Rasters {
    active: Option<(u64, MapView)>,
    destination: Option<MapView>,
    received: bool,
    // Accepted pixels outlive the request that produced them. A new detail
    // request must not evict an overview waiting for the camera (or vice versa).
    deferred: [Vec<MapImage>; 2],
    installed_revision: [u64; 2],
    overview: Option<MapView>,
    overview_pass: Option<MapPass>,
    detail_request: Option<u64>,
    pub(super) detail: Option<(MapView, MapPass)>,
}

impl Rasters {
    pub(super) fn ready(&self, view: MapView) -> bool {
        self.detail == Some((view, MapPass::Full))
            && self
                .detail_request
                .is_some_and(|id| self.active == Some((id, view)))
    }

    #[cfg(test)]
    pub(super) fn set_ready_for_test(&mut self, view: MapView) {
        self.requested(1, view);
        self.detail_request = Some(1);
        self.detail = Some((view, MapPass::Full));
    }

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
        }
    }

    fn poll<B: Backend>(
        &mut self,
        incoming: Option<MapImage>,
        camera: Display,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        if let Some(image) =
            incoming.filter(|image| self.active == Some((image.request, image.view)))
        {
            self.received = true;
            let view = image.view;
            let overview = view.width == PREVIEW_SIZE;
            let pending = &mut self.deferred[usize::from(overview)];
            let full = (view, MapPass::Full);
            if image.pass == MapPass::Full
                || !(self.detail == Some(full)
                    || self.overview.zip(self.overview_pass) == Some(full)
                    || pending.iter().any(|old| (old.view, old.pass) == full))
            {
                pending.retain(|old| old.view != view);
                pending.push(image);
            }
        }
        let destination = self.destination;
        let target = destination.map(Display::footprint).unwrap_or(camera);
        let target_order = |a: MapView, b: MapView| {
            (Some(a) == destination)
                .cmp(&(Some(b) == destination))
                .then_with(|| target.coverage(a).total_cmp(&target.coverage(b)))
        };
        let display_order = |a: MapView, b: MapView| {
            camera
                .coverage(a)
                .total_cmp(&camera.coverage(b))
                .then_with(|| target_order(a, b))
        };
        for (layer, texture, installed) in [
            (0, TextureId::MAP, self.detail.map(|v| v.0)),
            (1, OVERVIEW, self.overview),
        ] {
            let pending = &mut self.deferred[layer];
            let revision = &mut self.installed_revision[layer];
            // A completed request may predate edits already displayed.
            // Keep disjoint fallbacks, but never paint older pixels over
            // a newer footprint, even after the camera leaves that area.
            let discard_stale = |pending: &mut Vec<MapImage>, view, revision| {
                let footprint = Display::footprint(view);
                pending.retain(|other| {
                    other.revision >= revision || footprint.coverage(other.view) == 0.
                });
            };
            if let Some(view) = installed {
                discard_stale(pending, view, *revision);
            }
            // Keep the displayed footprint on ties to avoid alternating
            // uploads, but allow a full pass or refresh of that same view.
            let Some((best, image)) = pending.iter().enumerate().max_by(|(_, a), (_, b)| {
                display_order(a.view, b.view)
                    .then_with(|| (Some(a.view) == installed).cmp(&(Some(b.view) == installed)))
            }) else {
                continue;
            };
            if installed
                .is_none_or(|old| old == image.view || display_order(image.view, old).is_gt())
            {
                let view = image.view;
                renderer.set_texture(texture, view.width, view.height, &image.rgba)?;
                *revision = image.revision;
                if texture == OVERVIEW {
                    self.overview = Some(view);
                    self.overview_pass = Some(image.pass);
                } else {
                    self.detail_request = Some(image.request);
                    self.detail = Some((view, image.pass));
                }
                pending.remove(best);
                discard_stale(pending, view, *revision);
            }
            if pending.len() > 2 {
                // A reversal can make the oldest image the destination.
                // Reserve it independently of the best intermediate image.
                let goal = pending
                    .iter()
                    .enumerate()
                    .max_by(|(_, a), (_, b)| target_order(a.view, b.view))
                    .unwrap()
                    .0;
                let discard = pending
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != goal)
                    .min_by(|(_, a), (_, b)| display_order(a.view, b.view))
                    .unwrap()
                    .0;
                pending.remove(discard);
            }
        }
        Ok(())
    }

    pub(super) fn draw(&self, painter: &egui::Painter, square: Rect, camera: &Map) {
        let mut visible = false;
        let mut last = None;
        let uv = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
        for (texture, raster) in [
            (OVERVIEW, self.overview.zip(self.overview_pass)),
            (TextureId::MAP, self.detail),
        ] {
            let Some((view, pass)) = raster else { continue };
            let id = egui::TextureId::User(texture.0.into());
            last = Some(id);
            let (rect, uv) = placement(camera, square, view, pass);
            if rect.intersects(square) {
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
    fn display(&self) -> Display {
        Display {
            center: self.center,
            span: f64::from(self.zoom * MAP_UNITS),
        }
    }

    pub fn update<B: Backend>(
        &mut self,
        source: &mut impl MapSource,
        renderer: &mut Renderer<B>,
    ) -> Result<()> {
        let destination = Self::raster(self.target_center, self.target_zoom);
        let previous = self.rasters.destination.replace(destination);
        self.rasters
            .poll(source.poll()?, self.display(), renderer)?;
        // While captured, velocity is only a release estimate. A stationary
        // pointer can already request detail even before button-up.
        let moving = previous.is_some_and(|last| last != destination)
            || (self.drag.is_none() && self.velocity != Vec2::ZERO);
        let view = self.rasters.next(destination, moving);
        let id = source.request(view)?;
        self.rasters.requested(id, view);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zc_platform::InputEvent;
    use zc_renderer::recording::Recorder;

    #[test]
    fn preview_coarse_and_detail_project_the_same_water_cell_at_4k() {
        use zc_voxel::{BlockId, GeneratorId};
        use zc_worldgen::{Generator, map::render};

        let generator = Generator::new(GeneratorId::Flat, 42);
        let camera = Map {
            zoom: 8.,
            ..Map::default()
        };
        let square = navigation::Viewport::new([3840, 2160]).square(1.);
        let feature = DVec2::new(96., -96.);
        let expected = camera.project(square, feature);
        let detail = camera.view();
        let wide = camera.rasters.next(detail, true);
        // Offset the coarse request so the same cell is at a group center.
        let coarse = MapView {
            center_x: -4.,
            center_z: -4.,
            ..detail
        };
        for (view, pass) in [
            (wide, MapPass::Full),
            (coarse, MapPass::Coarse),
            (detail, MapPass::Full),
        ] {
            let rgba = render(
                &generator,
                view,
                pass,
                |x, z| ((x, z) == (96, -96)).then_some((80, BlockId::WATER)),
                || false,
            )
            .unwrap();
            let (rect, uv) = placement(&camera, square, view, pass);
            let mut sum = egui::Vec2::ZERO;
            let mut count = 0;
            for (i, pixel) in rgba.as_chunks::<4>().0.iter().enumerate() {
                if pixel[2] <= pixel[0] {
                    continue;
                }
                let w = view.width as usize;
                let texel = vec2((i % w) as f32 + 0.5, (i / w) as f32 + 0.5) / w as f32;
                sum += rect.min.to_vec2() + (texel - uv.min.to_vec2()) / uv.size() * rect.size();
                count += 1;
            }
            assert!(count > 0);
            let actual = (sum / count as f32).to_pos2();
            assert!(
                actual.distance(expected) < 0.01,
                "{view:?} {pass:?}: {actual:?} vs {expected:?}"
            );
        }
    }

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
        let initial = Map::raster(DVec2::ZERO, 4.);
        let destination = Map::raster(DVec2::new(1024., 0.), 4.);
        let mut rasters = Rasters {
            detail: Some((initial, MapPass::Full)),
            ..Default::default()
        };
        rasters.requested(1, destination);
        let first_overlap = Display {
            center: DVec2::X,
            span: 1024.,
        };
        rasters.poll(
            Some(image(1, destination, MapPass::Full)),
            first_overlap,
            &mut renderer,
        )?;
        for x in [1., 256., 513., 1024.] {
            let camera = Display {
                center: DVec2::new(x, 0.),
                ..first_overlap
            };
            rasters.poll(None, camera, &mut renderer)?;
            let visible = camera.coverage(rasters.detail.unwrap().0);
            assert!(visible >= 512. * 1024.);
        }
        assert_eq!(rasters.detail, Some((destination, MapPass::Full)));
        Ok(())
    }

    #[test]
    fn padded_worker_overlap_cannot_displace_visible_detail() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let origin = DVec2::new(1_073_741_824., 0.);
        let mut map = Map {
            center: origin + DVec2::X * 55.,
            zoom: 0.05,
            ..Default::default()
        };
        map.interrupt();
        let visible = Map::raster(origin + DVec2::X * 128., 160. / MAP_UNITS);
        let offscreen = Map::raster(origin, 50. / MAP_UNITS);
        assert!(map.display().coverage(visible) > 0.);
        assert_eq!(map.display().coverage(offscreen), 0.);
        map.rasters.detail = Some((visible, MapPass::Full));
        let mut worker = Delayed {
            id: 1,
            active: Some(offscreen),
            incoming: Some(image(1, offscreen, MapPass::Full)),
            polled: false,
        };
        map.rasters.requested(1, offscreen);
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((visible, MapPass::Full)));
        let destination = map.view();
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert!(map.ready());
        Ok(())
    }

    #[test]
    fn early_full_recenter_result_survives_same_view_revision_refresh() -> Result<()> {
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
        let mut worker = Delayed::default();
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(worker.active, Some(destination));
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        // The next request observes a new resident revision while polling
        // the full result of the original request in the same update.
        worker.id += 1;
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((initial, MapPass::Full)));
        worker.incoming = Some(image(worker.id, destination, MapPass::Coarse));
        for _ in 0..60 {
            tick(&mut map, &f);
            map.update(&mut worker, &mut renderer)?;
        }
        assert!(!map.ready());
        assert_eq!(map.rasters.detail, Some((destination, MapPass::Full)));
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert!(map.rasters.received);
        assert!(map.ready());
        Ok(())
    }

    #[derive(Default)]
    struct Delayed {
        id: u64,
        active: Option<MapView>,
        incoming: Option<MapImage>,
        polled: bool,
    }

    impl MapSource for Delayed {
        fn poll(&mut self) -> Result<Option<MapImage>> {
            self.polled = true;
            Ok(self.incoming.take())
        }

        fn request(&mut self, view: MapView) -> Result<u64> {
            assert!(std::mem::take(&mut self.polled), "request before poll");
            if self.active != Some(view) {
                self.id += 1;
                self.active = Some(view);
            }
            Ok(self.id)
        }

        fn cancel(&mut self) {
            self.active = None;
        }
    }

    #[test]
    fn older_deferred_detail_cannot_roll_back_overlapping_edits() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let mut map = Map::default();
        let mut worker = Delayed::default();
        let origin = map.view();
        map.rasters.detail = Some((origin, MapPass::Full));
        map.target_center.x = 800.;
        map.update(&mut worker, &mut renderer)?;
        let old = worker.active.unwrap();
        worker.incoming = Some(image(worker.id, old, MapPass::Full));
        map.target_center.x = 0.;
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.deferred[0].len(), 1);
        worker.incoming = Some(image(worker.id, worker.active.unwrap(), MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(worker.active, Some(origin));
        let mut edited = image(worker.id, origin, MapPass::Full);
        edited.revision = 1;
        edited.rgba[0] = 0;
        worker.incoming = Some(edited);
        map.update(&mut worker, &mut renderer)?;
        assert!(map.ready());
        map.target_center.x = 800.;
        map.center = map.target_center;
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((origin, MapPass::Full)));
        assert_eq!(map.rasters.installed_revision[0], 1);
        assert!(!map.ready());
        Ok(())
    }

    #[test]
    fn reversal_promotes_older_destination_without_redelivery() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let mut map = Map::default();
        let mut worker = Delayed::default();
        map.rasters.detail = Some((map.view(), MapPass::Full));
        map.target_center.x = 1600.;
        map.update(&mut worker, &mut renderer)?;
        let destination = worker.active.unwrap();
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        map.target_center.x = 800.;
        map.update(&mut worker, &mut renderer)?;
        worker.incoming = Some(image(worker.id, worker.active.unwrap(), MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        let middle = worker.active.unwrap();
        assert_eq!(middle.center_x, 800.);
        map.target_center.x = 1600.;
        map.center.x = 700.;
        worker.incoming = Some(image(worker.id, middle, MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((middle, MapPass::Full)));
        map.center = map.target_center;
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((destination, MapPass::Full)));
        // The original pixels are visible without redelivery. A new
        // worker request must still finish before a replay can capture.
        assert!(!map.ready());
        worker.incoming = Some(image(worker.id, worker.active.unwrap(), MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(worker.active, Some(destination));
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        assert!(map.ready());
        Ok(())
    }

    #[test]
    fn better_waiting_detail_wins_when_another_result_arrives() -> Result<()> {
        competing_detail(700.)
    }

    #[test]
    fn early_destination_does_not_evict_intermediate_detail() -> Result<()> {
        competing_detail(100.)
    }

    fn competing_detail(arrival_x: f64) -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let mut map = Map::default();
        let initial = map.view();
        map.rasters.detail = Some((initial, MapPass::Full));
        let mut worker = Delayed::default();
        map.target_center = DVec2::X * 800.;
        map.update(&mut worker, &mut renderer)?;
        let middle = worker.active.unwrap();
        worker.incoming = Some(image(worker.id, middle, MapPass::Full));
        map.center.x = 100.;
        map.target_center.x = 2400.;
        // Finish the first detail, then the wide preview for the new target.
        map.update(&mut worker, &mut renderer)?;
        assert_eq!(map.rasters.detail, Some((initial, MapPass::Full)));
        worker.incoming = Some(image(worker.id, worker.active.unwrap(), MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        let destination = worker.active.unwrap();
        assert_eq!(destination.width, SIZE);
        map.center.x = arrival_x;
        worker.incoming = Some(image(worker.id, destination, MapPass::Full));
        map.update(&mut worker, &mut renderer)?;
        if arrival_x == 100. {
            assert_eq!(map.rasters.detail, Some((initial, MapPass::Full)));
            map.center.x = 700.;
            map.update(&mut worker, &mut renderer)?;
        }
        assert_eq!(map.rasters.detail, Some((middle, MapPass::Full)));
        map.center = map.target_center;
        map.update(&mut worker, &mut renderer)?;
        assert!(map.ready());
        Ok(())
    }

    #[test]
    fn recenter_promotes_early_overview_while_detail_is_pending() -> Result<()> {
        let mut renderer = Renderer::new(Recorder::default());
        let mut map = Map::default();
        let mut worker = Delayed::default();
        let initial = map.view();
        let old = map.rasters.next(initial, true);
        map.rasters.overview = Some(old);
        map.rasters.destination = Some(initial);
        let eye = Vec3::new(4096., 80., 0.);
        let mut f = InputFrame::default();
        f.button(ButtonId::Key(32), true);
        for frame in 0..60 {
            map.input(&f, &Bindings::default(), eye, [1280, 720], 1. / 144.);
            f.begin();
            map.update(&mut worker, &mut renderer)?;
            let request = worker.active.unwrap();
            if frame == 0 {
                assert_eq!(request.width, PREVIEW_SIZE);
                worker.incoming = Some(image(worker.id, request, MapPass::Full));
            } else {
                assert_eq!(request.width, SIZE);
                if frame == 1 {
                    assert_eq!(map.rasters.overview, Some(old));
                }
            }
        }
        assert_eq!(map.display().coverage(old), 0.);
        assert!(map.display().coverage(map.rasters.overview.unwrap()) > 0.);
        assert!(!map.ready());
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
            let mut worker = Delayed::default();
            map.update(&mut worker, &mut renderer)?;
            let mut f = InputFrame::default();
            f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
            f.button(ButtonId::Mouse(1), true);
            let keys = Bindings::default();
            for frame in 1..=hz / 4 {
                let dx = 1200. * frame as f32 / hz as f32;
                f.push(InputEvent::Pointer(Vec2::new(640. + dx, 360.)));
                map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
                assert!((map.center.x - f64::from(eye.x - dx * 1024. / 655.2)).abs() < 0.01);
                assert_eq!(worker.active, Some(initial));
                if frame == hz / 4 {
                    worker.incoming = Some(image(1, initial, MapPass::Coarse));
                }
                map.update(&mut worker, &mut renderer)?;
                f.begin();
            }
            let dragged = map.display();
            assert_eq!(map.rasters.detail, Some((initial, MapPass::Coarse)));
            assert!(dragged.coverage(initial) > 0.);
            let wide = worker.active.unwrap();
            assert!(f64::from(span(wide)) >= 2. * dragged.span);
            worker.incoming = Some(image(2, wide, MapPass::Full));
            f.push(InputEvent::Pointer(Vec2::new(1450., 360.)));
            map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
            let outside = map.view();
            map.update(&mut worker, &mut renderer)?;
            assert_eq!(map.view(), outside);
            assert_eq!(map.rasters.overview, Some(wide));
            assert_eq!(map.display().coverage(initial), 0.);
            assert!(map.display().coverage(wide) > 0.);
            f.begin();
            f.push(InputEvent::Focus(false));
            f.push(InputEvent::Focus(true));
            map.input(&f, &keys, eye, [1280, 720], 1. / hz as f32);
            assert_eq!(map.velocity, Vec2::ZERO);
            assert!(map.drag.is_none());
            worker.incoming = Some(image(worker.id, worker.active.unwrap(), MapPass::Full));
            map.update(&mut worker, &mut renderer)?;
            assert_eq!(worker.active, Some(outside));
            worker.incoming = Some(image(worker.id, outside, MapPass::Full));
            map.update(&mut worker, &mut renderer)?;
            worker.incoming = Some(image(1, initial, MapPass::Full));
            map.update(&mut worker, &mut renderer)?;
            assert!(map.ready());
            map.close(&mut worker, &mut renderer);
            assert!(worker.active.is_none());
            map.open(eye);
            map.update(&mut worker, &mut renderer)?;
            worker.incoming = Some(image(1, initial, MapPass::Full));
            map.update(&mut worker, &mut renderer)?;
            assert!(!map.ready());
            assert!(map.rasters.overview.is_none());
            worker.incoming = Some(image(worker.id, initial, MapPass::Full));
            map.update(&mut worker, &mut renderer)?;
            assert!(map.ready());
        }
        Ok(())
    }
}
