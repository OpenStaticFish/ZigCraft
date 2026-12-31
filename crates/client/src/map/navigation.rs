use super::*;
use zc_platform::InputEvent;

const HOLD_SECONDS: f32 = 0.08;

const AXES: [[Action; 2]; 3] = [
    [Action::MoveRight, Action::MoveLeft],
    [Action::MoveForward, Action::MoveBackward],
    [Action::MapZoomIn, Action::MapZoomOut],
];

fn direction(positive: bool, negative: bool) -> f32 {
    f32::from(u8::from(positive)) - f32::from(u8::from(negative))
}

/// Keep Wave 1's gesture distances in framebuffer pixels. `side` is the
/// reference length for zoom, independent of the rectangular crop.
#[derive(Debug, Clone, Copy)]
pub(super) struct Viewport {
    center: Vec2,
    pub(super) side: f32,
    pub(super) scale: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            center: Vec2::new(512., 512. + atlas::STRIP),
            side: 1024.,
            scale: 1.,
        }
    }
}

impl Viewport {
    pub(super) fn new([w, h]: [u32; 2], scale: f32) -> Self {
        Self {
            center: Vec2::new(w as f32, h as f32) * 0.5,
            side: (w.min(h) as f32 * SCREEN_FRACTION)
                .max(w.max(h) as f32 * 0.25)
                .max(1.),
            scale,
        }
    }

    pub(super) fn terrain(self) -> Rect {
        let center = pos2(self.center.x, self.center.y) / self.scale;
        let size = vec2(center.x, center.y - atlas::STRIP).max(vec2(0.5, 0.5)) * 2.;
        Rect::from_center_size(center, size)
    }

    pub(super) fn span(self, zoom: f32) -> DVec2 {
        let size = self.terrain().size();
        Vec2::new(size.x, size.y).as_dvec2()
            * (f64::from(self.scale) * f64::from(MAP_UNITS * zoom) / f64::from(self.side))
    }

    fn contains(&self, pointer: Vec2) -> bool {
        self.terrain()
            .contains(pos2(pointer.x, pointer.y) / self.scale)
    }

    fn offset(&self, pointer: Vec2) -> DVec2 {
        (pointer - self.center).as_dvec2() * (f64::from(MAP_UNITS) / f64::from(self.side))
    }
}

impl Map {
    pub(crate) fn resize(&mut self, extent: [u32; 2], scale: f32) {
        self.viewport = Viewport::new(extent, scale);
    }

    pub(crate) fn seed_navigation(&mut self, inputs: &InputFrame, bindings: &Bindings) {
        self.navigation_down.clear();
        self.navigation_down.extend(
            AXES.into_iter()
                .flatten()
                .flat_map(|action| bindings.buttons(action))
                .filter(|key| inputs.held(*key) && !self.suppressed.contains(key)),
        );
    }

    fn suppress_navigation(&mut self, inputs: &InputFrame, bindings: &Bindings) {
        self.navigation_down.clear();
        self.suppressed.clear();
        self.suppressed.extend(
            AXES.into_iter()
                .flatten()
                .flat_map(|action| bindings.buttons(action))
                .filter(|key| inputs.held(*key)),
        );
        self.suppress_pan_stick = inputs.left_stick != Vec2::ZERO;
    }

    pub fn interrupt(&mut self) {
        self.pressed = None;
        self.navigation_down.clear();
        self.stop_motion();
    }

    fn stop_motion(&mut self) {
        self.drag = None;
        self.drag_idle = 0.;
        self.last_motion_ns = None;
        self.velocity = Vec2::ZERO;
        self.keyboard = Vec3::ZERO;
        self.target_center = self.center;
        self.target_zoom = self.zoom;
    }

    fn wheel(&mut self, viewport: &Viewport, pointer: Vec2, lines: f32) -> bool {
        if lines == 0. || !viewport.contains(pointer) {
            return false;
        }
        let zoom = (self.zoom * (-lines * 0.28).exp()).clamp(min_zoom(self.center), MAX_ZOOM);
        let offset = viewport.offset(pointer);
        let anchored =
            |scale: f32| bounded(self.center + offset * (f64::from(self.zoom) - f64::from(scale)));
        let zoom = zoom.max(min_zoom(anchored(zoom)));
        self.center = anchored(zoom);
        self.zoom = zoom;
        self.target_center = self.center;
        self.target_zoom = zoom;
        self.velocity = Vec2::ZERO;
        self.keyboard = Vec3::ZERO;
        true
    }

    /// Return true only for a completed Close click. The interface owns
    /// the transition, including consuming held controls and cancelling work.
    pub fn input(
        &mut self,
        inputs: &InputFrame,
        bindings: &Bindings,
        eye: Vec3,
        extent: [u32; 2],
        dt: f32,
    ) -> bool {
        if inputs.interrupted() {
            self.interrupt();
            self.pointer = None;
            if !inputs.focused || inputs.minimized {
                return false;
            }
        }
        let dt = dt.clamp(0., 0.1);
        self.resize(extent, self.viewport.scale);
        let viewport = self.viewport;
        let scale = inputs.pointer_scale();
        if scale != self.pointer_scale || extent != self.pointer_extent {
            let rebase = |p: Vec2| {
                if scale == self.pointer_scale {
                    p
                } else {
                    p / self.pointer_scale * scale
                }
            };
            self.pointer = self.pointer.map(rebase);
            if let Some(last) = self.drag {
                // The zoom unit follows the shorter framebuffer axis, but the
                // pointer scales independently on each axis. Keep the same
                // world point under it before processing any new motion.
                let previous = Viewport::new(self.pointer_extent, viewport.scale);
                let next = rebase(last);
                let shift = previous.offset(last) - viewport.offset(next);
                self.center = bounded(self.center + shift * f64::from(self.zoom));
                self.target_center = self.center;
                self.drag = Some(next);
                self.velocity = Vec2::ZERO;
                self.drag_idle = 0.;
            }
            self.pointer_scale = scale;
            self.pointer_extent = extent;
        }
        let mut pointer = self.pointer.unwrap_or(inputs.pointer);
        self.pointer = Some(inputs.pointer);
        let mut direct = self.drag.is_some();
        self.suppressed.retain(|key| inputs.held(*key));
        self.suppress_pan_stick &= inputs.left_stick != Vec2::ZERO;
        let mut travel = Vec2::ZERO;
        let mut scrolled = false;
        let mut taps = [0.; 3];
        let mut fresh = Vec::new();
        for (index, event) in inputs.events.iter().enumerate() {
            let time = inputs.pointer_time(index);
            match *event {
                InputEvent::Scroll(lines) => {
                    scrolled = true;
                    if self.wheel(&viewport, pointer, lines.y) {
                        taps.fill(0.);
                        fresh.clear();
                        self.suppress_navigation(inputs, bindings);
                        direct = true;
                        travel = Vec2::ZERO;
                    }
                    continue;
                }
                InputEvent::Pointer(p) | InputEvent::Button { pointer: p, .. } => pointer = p,
                _ => continue,
            }
            // Apply the coordinates carried by the release itself, even if
            // there was no intervening motion event or we left the terrain.
            if let Some(last) = self.drag {
                self.drag = Some(pointer);
                let delta = (last - pointer) * (self.zoom * MAP_UNITS / viewport.side);
                self.center = bounded(self.center + delta.as_dvec2());
                self.target_center = self.center;
                if let (Some(previous), Some(now)) = (self.last_motion_ns, time) {
                    // Process each device sample, even if the whole flick
                    // arrived in one render poll. A stationary release must
                    // measure from the last displacement, not an empty poll.
                    let elapsed = now.saturating_sub(previous) as f32 * 1e-9;
                    if delta != Vec2::ZERO {
                        self.velocity = (delta / elapsed.clamp(0.001, HOLD_SECONDS))
                            .clamp_length_max(900. * self.zoom);
                        self.last_motion_ns = Some(now);
                    } else if elapsed >= HOLD_SECONDS {
                        self.velocity = Vec2::ZERO;
                    }
                } else if delta != Vec2::ZERO {
                    self.last_motion_ns = None;
                    if travel.dot(delta) < 0. {
                        travel = Vec2::ZERO;
                    }
                    travel += delta;
                }
            }
            if let InputEvent::Button {
                button,
                down,
                repeat: false,
                ..
            } = *event
            {
                // Snapshotting held state also sees later presses in this
                // poll. Their own edge re-arms only that physical control.
                self.suppressed.retain(|key| *key != button);
                let mut center =
                    down && bindings.buttons(Action::MapCenter).any(|key| key == button);
                if button == ButtonId::Mouse(1) && self.drag.is_none() {
                    let hit = atlas::Control::hit(
                        viewport.terrain().width(),
                        pos2(pointer.x, pointer.y) / viewport.scale,
                    );
                    if down && hit.is_some() {
                        self.pressed = hit;
                        continue;
                    }
                    if !down && let Some(pressed) = self.pressed.take() {
                        if hit != Some(pressed) {
                            continue;
                        }
                        match pressed {
                            atlas::Control::Close => return true,
                            atlas::Control::Center => center = true,
                            atlas::Control::In | atlas::Control::Out => {
                                let factor = if pressed == atlas::Control::In {
                                    0.5
                                } else {
                                    2.
                                };
                                let target = (self.target_zoom * factor)
                                    .clamp(min_zoom(self.center), MAX_ZOOM);
                                self.interrupt();
                                self.suppress_navigation(inputs, bindings);
                                self.target_zoom = target;
                                taps.fill(0.);
                                fresh.clear();
                                travel = Vec2::ZERO;
                                direct = false;
                                continue;
                            }
                        }
                    }
                }
                if center {
                    self.interrupt();
                    self.target_center = bounded(Vec2::new(eye.x, eye.z).as_dvec2());
                    taps.fill(0.);
                    fresh.clear();
                    self.suppress_navigation(inputs, bindings);
                    direct = false;
                    travel = Vec2::ZERO;
                } else if button == ButtonId::Mouse(1) && down && viewport.contains(pointer) {
                    self.interrupt();
                    self.suppress_navigation(inputs, bindings);
                    self.drag = Some(pointer);
                    self.last_motion_ns = time;
                    taps.fill(0.);
                    fresh.clear();
                    direct = true;
                    travel = Vec2::ZERO;
                } else if button == ButtonId::Mouse(1) && !down {
                    self.drag = None;
                } else if self.drag.is_none() {
                    let matches = |action| bindings.buttons(action).any(|key| key == button);
                    if !AXES.into_iter().flatten().any(matches) {
                        continue;
                    }
                    self.navigation_down.retain(|key| *key != button);
                    fresh.retain(|key| *key != button);
                    if down {
                        self.navigation_down.push(button);
                        fresh.push(button);
                        self.stop_motion();
                        direct = false;
                    }
                    // Replay every physical edge. A shared binding can hold
                    // both actions even while an exclusive key is tapped.
                    let active = |action| {
                        bindings
                            .buttons(action)
                            .any(|key| self.navigation_down.contains(&key))
                    };
                    for (tap, [plus, minus]) in taps.iter_mut().zip(AXES) {
                        if matches(plus) || matches(minus) {
                            let value = direction(active(plus), active(minus));
                            // A release may uncover an older hold. Only a
                            // newly pressed control can supply a missed tap.
                            let action = if value > 0. { plus } else { minus };
                            if value != 0.
                                && bindings.buttons(action).any(|key| fresh.contains(&key))
                            {
                                *tap = value;
                            }
                        }
                    }
                }
            }
        }
        if !scrolled && self.wheel(&viewport, inputs.pointer, inputs.scroll.y) {
            direct = true;
            taps.fill(0.);
            self.suppress_navigation(inputs, bindings);
        }
        self.seed_navigation(inputs, bindings);
        let held = |action| {
            bindings
                .buttons(action)
                .any(|key| self.navigation_down.contains(&key))
        };
        for (value, [positive, negative]) in taps.iter_mut().zip(AXES) {
            let (plus, minus) = (held(positive), held(negative));
            if plus || minus {
                *value = direction(plus, minus);
            }
        }
        let [x, y, rate] = taps;
        let stick = if self.suppress_pan_stick {
            Vec2::ZERO
        } else {
            inputs.left_stick
        };
        let pan = (Vec2::new(x, y) + stick).clamp_length_max(1.) * Vec2::new(1., -1.);
        let keyboard = pan.extend(rate);
        if keyboard == Vec3::ZERO {
            self.keyboard = Vec3::ZERO;
        }
        if direct {
            self.zoom = self.zoom.max(min_zoom(self.center));
            self.target_zoom = self.zoom;
            if self.last_motion_ns.is_some() {
                if self.drag.is_none() {
                    self.last_motion_ns = None;
                }
                return false;
            }
            // Legacy replays don't carry device timestamps.
            // Empty polls between motion samples are common on fast displays.
            // Expire a stationary hold by time, including the release poll.
            // Saturate rather than restart the clock: a small correction
            // after a long hold always uses the same sampling interval.
            self.drag_idle = (self.drag_idle + dt).min(HOLD_SECONDS);
            if travel != Vec2::ZERO {
                self.velocity =
                    (travel / self.drag_idle.max(0.001)).clamp_length_max(900. * self.zoom);
                self.drag_idle = 0.;
            } else if self.drag_idle >= HOLD_SECONDS {
                self.velocity = Vec2::ZERO;
            }
            return false;
        } else if keyboard != Vec3::ZERO {
            if self.keyboard == Vec3::ZERO || keyboard.dot(self.keyboard) <= 0. {
                self.stop_motion();
            }
            self.keyboard = keyboard;
            self.target_zoom = (self.target_zoom * (-rate * 2. * dt).exp()).clamp(0.05, MAX_ZOOM);
            self.target_center =
                bounded(self.target_center + (pan * (320. * self.zoom * dt)).as_dvec2());
        } else if self.velocity != Vec2::ZERO {
            let decay = (-dt * 12.).exp();
            self.center = bounded(self.center + (self.velocity * ((1. - decay) / 12.)).as_dvec2());
            self.target_center = self.center;
            self.velocity *= decay;
            if self.velocity.length() < self.zoom * MAP_UNITS / viewport.side {
                self.velocity = Vec2::ZERO;
            }
        }
        self.target_zoom = self.target_zoom.max(min_zoom(self.target_center));
        self.zoom = approach(
            f64::from(self.zoom),
            f64::from(self.target_zoom),
            1. - (-30. * dt).exp(),
            self.target_zoom * 0.0001,
        ) as f32;
        let tolerance = self.zoom * MAP_UNITS / viewport.side * 0.1;
        let step = 1. - (-35. * dt).exp();
        self.center = DVec2::new(
            approach(self.center.x, self.target_center.x, step, tolerance),
            approach(self.center.y, self.target_center.y, step, tolerance),
        );
        self.zoom = self.zoom.max(min_zoom(self.center));
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captured_drag_rebases_across_displays_without_a_jump_or_coast() {
        for scale in [Vec2::splat(2.), Vec2::new(1.5, 1.25)] {
            for movement in [0., 12.] {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                let tick = |map: &mut Map, f: &mut InputFrame| {
                    let size = Vec2::new(1280., 720.) * f.pointer_scale();
                    map.input(
                        f,
                        &Bindings::default(),
                        Vec3::ZERO,
                        size.as_uvec2().to_array(),
                        0.016,
                    );
                    f.begin();
                };
                f.push(InputEvent::Pointer(Vec2::new(620., 360.)));
                f.button(ButtonId::Mouse(1), true);
                f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
                tick(&mut map, &mut f);
                assert_ne!(map.velocity, Vec2::ZERO);
                let before = map.center;
                f.set_pointer_scale(scale);
                if movement != 0. {
                    tick(&mut map, &mut f);
                    assert_eq!(map.center, before);
                    assert_eq!(map.velocity, Vec2::ZERO);
                    f.push(InputEvent::Pointer(
                        Vec2::new(640. + movement, 360.) * scale,
                    ));
                }
                assert_eq!(f.pointer, Vec2::new(640. + movement, 360.) * scale);
                f.button(ButtonId::Mouse(1), false);
                tick(&mut map, &mut f);
                let dx = movement * scale.x * 1024. / (720. * scale.y * SCREEN_FRACTION);
                assert!((map.center.x - before.x + f64::from(dx)).abs() < 0.001);
                assert_eq!(map.center.y, before.y);
                if movement == 0. {
                    tick(&mut map, &mut f);
                    assert_eq!(map.center, before);
                }
            }
        }
    }

    #[test]
    fn post_pump_metrics_apply_to_motion_and_release_already_in_the_queue() {
        let mut map = Map::default();
        let mut f = InputFrame::default();
        let tick = |map: &mut Map, f: &InputFrame| {
            let (w, h) = f.framebuffer_size.unwrap();
            map.input(f, &Bindings::default(), Vec3::ZERO, [w, h], 0.016);
        };
        let logical = (1280, 720);
        let grab = Vec2::new(740., 410.);
        f.begin_window_poll();
        f.push(InputEvent::Pointer(grab));
        f.button(ButtonId::Mouse(1), true);
        f.finish_window_poll(logical, (1600, 900));
        tick(&mut map, &f);
        let world = map.unproject(map.viewport.terrain(), pos2(925., 512.5));

        f.begin_window_poll();
        f.push_timed(InputEvent::Pointer(grab), 10_000_000);
        f.button(ButtonId::Mouse(1), false);
        // The new scale becomes known only after both events were queued.
        f.finish_window_poll(logical, (1920, 900));
        tick(&mut map, &f);
        let projected = map.project(map.viewport.terrain(), world);
        assert!(projected.distance(pos2(1110., 512.5)) < 0.001);
        assert!(map.drag.is_none());
        assert_eq!(map.velocity, Vec2::ZERO);
    }

    #[test]
    fn off_center_drag_keeps_the_grabbed_world_point_across_viewport_changes() {
        for (scale, extent) in [
            (Vec2::new(1.5, 1.25), [1920, 900]),
            (Vec2::ONE, [900, 1080]),
            (Vec2::splat(2.), [2560, 1440]),
        ] {
            for continued in [false, true] {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                let tick = |map: &mut Map, f: &mut InputFrame, size| {
                    map.input(f, &Bindings::default(), Vec3::ZERO, size, 0.016);
                    f.begin();
                };
                let start = [1280, 720];
                let grab = pos2(720., 390.);
                map.resize(start, 1.);
                let world = map.unproject(map.viewport.terrain(), grab);
                f.push(InputEvent::Pointer(Vec2::new(grab.x, grab.y)));
                f.button(ButtonId::Mouse(1), true);
                f.push(InputEvent::Pointer(Vec2::new(740., 410.)));
                tick(&mut map, &mut f, start);
                f.set_pointer_scale(scale);
                let check = |map: &Map, f: &InputFrame| {
                    let projected = map.project(map.viewport.terrain(), world);
                    assert!(projected.distance(pos2(f.pointer.x, f.pointer.y)) < 0.001);
                };
                if continued {
                    tick(&mut map, &mut f, extent);
                    check(&map, &f);
                    assert_eq!(map.velocity, Vec2::ZERO);
                    f.push(InputEvent::Pointer(f.pointer + Vec2::new(12., -8.)));
                    tick(&mut map, &mut f, extent);
                    check(&map, &f);
                }
                f.button(ButtonId::Mouse(1), false);
                tick(&mut map, &mut f, extent);
                check(&map, &f);
                if !continued {
                    assert_eq!(map.velocity, Vec2::ZERO);
                    tick(&mut map, &mut f, extent);
                    check(&map, &f);
                }
            }
        }
    }

    #[test]
    fn same_poll_focus_recovery_accepts_only_the_new_drag() {
        let mut map = Map::default();
        let mut f = InputFrame::default();
        let tick = |map: &mut Map, f: &InputFrame| {
            map.input(f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
        };
        f.push(InputEvent::Pointer(Vec2::new(400., 360.)));
        f.button(ButtonId::Mouse(1), true);
        tick(&mut map, &f);
        f.begin();
        f.push(InputEvent::Pointer(Vec2::new(500., 360.)));
        f.push(InputEvent::Focus(false));
        f.push(InputEvent::Focus(true));
        f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
        f.button(ButtonId::Mouse(1), true);
        f.push(InputEvent::Pointer(Vec2::new(660., 360.)));
        tick(&mut map, &f);
        assert_eq!(map.drag, Some(f.pointer));
        let expected = -20. * MAP_UNITS * map.zoom / map.viewport.side;
        assert!((map.center.x - f64::from(expected)).abs() < 0.001);
    }

    #[test]
    fn shared_opposing_binding_is_neutral_when_tapped_or_held() {
        let mut bindings = Bindings::default();
        let key = ButtonId::Key(100);
        bindings.set(Action::MoveLeft, false, Some(key));
        for split in [false, true] {
            let mut map = Map::default();
            let mut f = InputFrame::default();
            f.button(key, true);
            if split {
                map.input(&f, &bindings, Vec3::ZERO, [1280, 720], 0.05);
                assert_eq!(map.center, DVec2::ZERO);
                f.begin();
            }
            f.button(key, false);
            map.input(&f, &bindings, Vec3::ZERO, [1280, 720], 0.05);
            assert_eq!(map.center, DVec2::ZERO);
        }
    }

    #[test]
    fn shared_alternate_cancels_exclusive_taps_across_all_poll_partitions() {
        let shared = ButtonId::Key(113);
        for ([positive, negative], key) in AXES.into_iter().zip([100, 119, 61]) {
            let mut bindings = Bindings::default();
            bindings.set(positive, true, Some(shared));
            bindings.set(negative, true, Some(shared));
            let exclusive = ButtonId::Key(key);
            for split in 0..8 {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                let events = [
                    (shared, true),
                    (exclusive, true),
                    (exclusive, false),
                    (shared, false),
                ];
                for (i, (button, down)) in events.into_iter().enumerate() {
                    f.button(button, down);
                    if i == 3 || split & (1 << i) != 0 {
                        map.input(&f, &bindings, Vec3::ZERO, [1280, 720], 0.05);
                        assert_eq!(map.center, DVec2::ZERO);
                        assert_eq!(map.zoom, 4.);
                        f.begin();
                    }
                }
            }
        }
    }

    #[test]
    fn overlapping_opposites_preserve_direction_across_poll_boundaries() {
        for (outer, inner) in [(100, 97), (97, 100), (61, 45), (45, 61)] {
            for split in 0..8 {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                let events = [(outer, true), (inner, true), (inner, false), (outer, false)];
                for (i, (key, down)) in events.into_iter().enumerate() {
                    f.button(ButtonId::Key(key), down);
                    if i == 3 || split & (1 << i) != 0 {
                        map.input(&f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
                        f.begin();
                    }
                }
                let movement = match outer {
                    100 => map.center.x,
                    97 => -map.center.x,
                    61 => f64::from(4. - map.zoom),
                    _ => f64::from(map.zoom - 4.),
                };
                if split == 0b010 {
                    // One neutral held poll followed by two releases.
                    assert_eq!(movement, 0.);
                } else {
                    assert!(movement > 0., "key {outer}, split {split:03b}");
                }
            }
        }
    }

    #[test]
    fn neutral_chord_releases_never_add_a_tap() {
        for (first, last) in [(100, 97), (97, 100), (61, 45), (45, 61)] {
            for split in [false, true] {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                let tick = |map: &mut Map, f: &mut InputFrame| {
                    map.input(f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
                    f.begin();
                };
                f.button(ButtonId::Key(first), true);
                f.button(ButtonId::Key(last), true);
                tick(&mut map, &mut f);
                assert_eq!((map.target_center, map.target_zoom), (DVec2::ZERO, 4.));
                f.button(ButtonId::Key(first), false);
                if split {
                    tick(&mut map, &mut f);
                    // Only this poll has a genuinely held direction.
                    assert_ne!(map.keyboard, Vec3::ZERO);
                }
                let target = (map.target_center, map.target_zoom);
                f.button(ButtonId::Key(last), false);
                tick(&mut map, &mut f);
                assert_eq!(map.keyboard, Vec3::ZERO);
                assert_eq!((map.target_center, map.target_zoom), target);
            }
        }
    }

    #[test]
    fn completed_tap_does_not_mask_a_later_reversal() {
        for (first, second) in [(100, 97), (61, 45)] {
            for split in [false, true] {
                let mut map = Map::default();
                let mut f = InputFrame::default();
                f.button(ButtonId::Key(first), true);
                f.button(ButtonId::Key(first), false);
                if split {
                    map.input(&f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
                    f.begin();
                }
                map.resize([1280, 720], 1.);
                let before = map.view();
                f.button(ButtonId::Key(second), true);
                map.input(&f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
                if second == 97 {
                    assert!(map.view().center_x < before.center_x);
                } else {
                    assert!(map.view().scale > before.scale);
                }
            }
        }
    }

    #[test]
    fn timed_uncapped_release_uses_device_interval_not_poll_duration() {
        let replay = |hz: u64| {
            let mut map = Map::default();
            let mut f = InputFrame::default();
            let button = |down, x| InputEvent::Button {
                button: ButtonId::Mouse(1),
                down,
                repeat: false,
                pointer: Vec2::new(x, 360.),
                modifiers: Default::default(),
            };
            let mut events = [
                (1_000_000, button(true, 640.)),
                (16_000_000, InputEvent::Pointer(Vec2::new(634., 360.))),
                (36_000_000, button(false, 630.)),
            ]
            .into_iter()
            .peekable();
            let mut release = None;
            for frame in 1..=hz * 2 {
                f.begin();
                while events
                    .peek()
                    .is_some_and(|(time, _)| *time <= frame * 1_000_000_000 / hz)
                {
                    let (time, event) = events.next().unwrap();
                    f.push_timed(event, time);
                }
                map.input(
                    &f,
                    &Bindings::default(),
                    Vec3::ZERO,
                    [1280, 720],
                    1. / hz as f32,
                );
                if events.peek().is_none() && release.is_none() {
                    assert!((map.velocity.x - 312.576).abs() < 0.01);
                    release = Some(map.center.x);
                }
            }
            map.center.x - release.unwrap()
        };
        let low = replay(20);
        assert!(low > 25.);
        assert!((low - replay(144)).abs() < 0.1);
    }

    #[test]
    fn quick_navigation_taps_interrupt_coast_and_recenter_even_with_batched_release() {
        for key in [ButtonId::Key(100), ButtonId::Key(61)] {
            for recenter in [true, false] {
                let replay = |batched| {
                    let mut map = Map::default();
                    let mut f = InputFrame::default();
                    let tick = |m: &mut Map, f: &mut InputFrame| {
                        m.input(
                            f,
                            &Bindings::default(),
                            Vec3::new(-1024., 0., -256.),
                            [1280, 720],
                            0.05,
                        );
                        f.begin();
                    };
                    if recenter {
                        f.button(ButtonId::Key(32), true);
                        tick(&mut map, &mut f);
                    } else {
                        map.velocity = Vec2::new(-500., 100.);
                    }
                    let before = map.center;
                    f.button(key, true);
                    if batched {
                        f.button(key, false);
                    }
                    tick(&mut map, &mut f);
                    if !batched {
                        f.button(key, false);
                    }
                    tick(&mut map, &mut f);
                    assert_eq!(map.velocity, Vec2::ZERO);
                    assert_eq!(map.center.y, before.y);
                    assert!(map.center.x > before.x || map.zoom < 4.);
                    map.view()
                };
                assert_eq!(replay(true), replay(false));
            }
        }
    }

    #[test]
    fn extreme_zoom_keeps_distinct_procedural_samples() {
        for x in [-1_073_741_824., 1_073_741_824.] {
            let mut map = Map::default();
            map.open(Vec3::new(x, 0., -x));
            let mut f = InputFrame::default();
            f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
            f.push(InputEvent::Scroll(Vec2::Y * 100.));
            map.input(&f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.05);
            let view = map.view();
            let first = view.world_point(0., 0.);
            let last = view.world_point(view.width as f32 - 1., view.height as f32 - 1.);
            assert!(first[0] < x && last[0] > x);
            assert!(first[1] < -x && last[1] > -x);
        }
    }

    #[test]
    fn close_zoom_keeps_subpixel_anchor_far_from_origin() {
        let extent = [3840, 2160];
        let terrain = Viewport::new(extent, 2.).terrain();
        let pixel = Vec2::new(2520., 780.);
        let point = pos2(pixel.x, pixel.y) / 2.;
        for x in [-1_048_576., 1_048_576.] {
            let mut map = Map {
                zoom: 0.06,
                ..Default::default()
            };
            map.open(Vec3::new(x, 0., -x));
            map.resize(extent, 2.);
            let anchor = map.unproject(terrain, point);
            let mut f = InputFrame::default();
            for _ in 0..24 {
                f.begin();
                f.push(InputEvent::Pointer(pixel));
                f.push(InputEvent::Scroll(Vec2::new(0., 0.025)));
                map.input(&f, &Bindings::default(), Vec3::ZERO, extent, 1. / 144.);
                assert!(map.project(terrain, anchor).distance(point) * 2. < 1.);
            }
            assert!(map.zoom < 0.052);
        }
    }

    #[test]
    fn release_only_flick_coasts_equally_despite_empty_polls() {
        let coast = |hz: usize, gap: f32, correction: f32| {
            let mut map = Map::default();
            let mut f = InputFrame::default();
            let mut tick = |f: &mut InputFrame| {
                map.input(
                    f,
                    &Bindings::default(),
                    Vec3::ZERO,
                    [1280, 720],
                    1. / hz as f32,
                );
                f.begin();
                map.center.x
            };
            f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
            f.button(ButtonId::Mouse(1), true);
            for frame in 1..=hz / 4 {
                let x = 640. - 300. * frame as f32 / hz as f32;
                f.push(InputEvent::Pointer(Vec2::new(x, 360.)));
                tick(&mut f);
            }
            for _ in 1..(gap * hz as f32).round() as usize {
                tick(&mut f);
            }
            if correction != 0. {
                f.push(InputEvent::Pointer(f.pointer - Vec2::X * correction));
            }
            f.button(ButtonId::Mouse(1), false);
            let release = tick(&mut f);
            for _ in 1..hz {
                tick(&mut f);
            }
            tick(&mut f) - release
        };
        let low = coast(20, 0.05, 0.);
        assert!(low > 30.);
        assert!((low - coast(144, 0.05, 0.)).abs() < 0.1);
        for hz in [20, 144] {
            assert_eq!(coast(hz, 0.15, 0.), 0.);
        }
        let resumed = coast(20, 0.25, 4.);
        assert!(resumed > 0. && resumed < low);
        assert!((resumed - coast(144, 0.25, 4.)).abs() < 0.1);
    }

    #[test]
    fn recenter_requires_fresh_pan_zoom_or_stick_input_to_interrupt() {
        let mut map = Map::default();
        let mut f = InputFrame::default();
        let eye = Vec3::new(-1024., 0., -256.);
        let pan = ButtonId::Key(100);
        let center = ButtonId::Key(32);
        let tick = |m: &mut Map, f: &mut InputFrame| {
            f.left_stick = Vec2::Y;
            m.input(f, &Bindings::default(), eye, [1280, 720], 1. / 144.);
            f.begin();
        };
        f.button(pan, true);
        f.button(ButtonId::Key(61), true);
        tick(&mut map, &mut f);
        let zoom = map.zoom;
        f.button(center, true);
        for _ in 0..60 {
            tick(&mut map, &mut f);
        }
        assert_eq!(map.center, Vec2::new(eye.x, eye.z).as_dvec2());
        assert_eq!(map.zoom, zoom);
        map.open(Vec3::ZERO);
        f.button(center, false);
        f.button(center, true);
        tick(&mut map, &mut f);
        let partial = map.center;
        f.button(pan, false);
        f.button(pan, true);
        tick(&mut map, &mut f);
        assert!(map.center.x > partial.x);
        assert_eq!(map.center.y, partial.y);
        assert_eq!(map.zoom, zoom);
    }

    #[test]
    fn later_wheel_or_recenter_wins_across_poll_boundaries() {
        for split in [false, true] {
            for wheel_last in [false, true] {
                let eye = Vec3::new(-1024., 0., -256.);
                let mut map = Map::default();
                let mut f = InputFrame::default();
                f.push(InputEvent::Pointer(Vec2::new(720., 360.)));
                for last in [false, true] {
                    if last == wheel_last {
                        f.push(InputEvent::Scroll(Vec2::Y));
                    } else {
                        f.button(ButtonId::Key(32), true);
                    }
                    if split || last {
                        map.input(&f, &Bindings::default(), eye, [1280, 720], 1. / 60.);
                        f.begin();
                    }
                }
                assert!(map.zoom < 4.);
                if wheel_last {
                    assert_eq!(map.target_center, map.center);
                } else {
                    assert_eq!(map.target_center, Vec2::new(eye.x, eye.z).as_dvec2());
                }
            }
        }
    }

    #[test]
    fn same_poll_release_outside_and_new_press_cancel_coast() {
        let mut map = Map::default();
        let mut f = InputFrame::default();
        let tick = |m: &mut Map, f: &mut InputFrame| {
            m.input(f, &Bindings::default(), Vec3::ZERO, [1280, 720], 0.016);
            f.begin();
        };
        f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
        f.button(ButtonId::Mouse(1), true);
        f.push(InputEvent::Pointer(Vec2::new(720., 360.)));
        f.pointer.x = -140.;
        f.button(ButtonId::Mouse(1), false);
        f.push(InputEvent::Pointer(Vec2::new(640., 360.)));
        tick(&mut map, &mut f);
        assert!((map.center.x - 780. * 1024. / 655.2).abs() < 0.001);
        assert!(map.velocity.x > 0.);
        let release = map.view();
        f.button(ButtonId::Mouse(1), true);
        tick(&mut map, &mut f);
        assert_eq!(map.view(), release);
        assert_eq!(map.velocity, Vec2::ZERO);
        f.button(ButtonId::Mouse(1), false);
        tick(&mut map, &mut f);
        tick(&mut map, &mut f);
        assert_eq!(map.view(), release);
    }

    #[test]
    fn fractional_wheel_anchors_at_event_time_across_dpi_and_aspect_ratios() {
        for (extent, scale) in [([1280, 720], 1.), ([1170, 1755], 1.5), ([3840, 2160], 2.)] {
            let terrain = Viewport::new(extent, scale).terrain();
            let point = terrain.min + terrain.size() * vec2(0.27, 0.81);
            let pixel = Vec2::new(point.x, point.y) * scale;
            let mut map = Map::default();
            map.open(Vec3::new(-3456., 0., -852.));
            map.velocity = Vec2::new(100., -300.);
            map.target_zoom = 2.;
            map.resize(extent, scale);
            let anchor = map.unproject(terrain, point);
            let mut f = InputFrame::default();
            for _ in 0..32 {
                f.begin();
                f.push(InputEvent::Pointer(pixel));
                f.push(InputEvent::Scroll(Vec2::new(0., 0.025)));
                f.push(InputEvent::Pointer(Vec2::ZERO));
                map.input(&f, &Bindings::default(), Vec3::ZERO, extent, 1. / 20.);
                let projected = map.project(terrain, anchor);
                assert!(projected.distance(point) * scale < 1.);
                assert_eq!(map.velocity, Vec2::ZERO);
            }
            let zoom = map.zoom;
            assert!((zoom - 4. * (-0.28_f32 * 0.025 * 32.).exp()).abs() < 0.001);
            f.begin();
            f.push(InputEvent::Scroll(Vec2::Y));
            map.input(&f, &Bindings::default(), Vec3::ZERO, extent, 1. / 20.);
            assert_eq!(zoom, map.zoom);
        }
    }
}
