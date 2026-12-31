//! Transient presentation only. Advance once per fixed tick, even when a
//! display frame spans several ticks. Never sample back into the simulation.
use crate::{Player, TICK};
use glam::Vec4;

pub(super) const EQUIP_START: Vec4 = Vec4::new(0.04, -0.4, 0., -0.18);

pub(super) struct Action {
    pub breaking: bool,
    pub contact: bool,
}

#[derive(Default)]
pub(super) struct Hand {
    previous: Vec4,
    current: Vec4,
    gesture: Vec4,
    animation: Option<Gesture>,
    stride: f32,
    drift: Vec4,
    landing: f32,
}

struct Gesture {
    start: Vec4,
    action: Option<Action>,
    retrigger: bool,
    tick: u8,
}

fn ease(t: f32) -> f32 {
    t * t * (3. - 2. * t)
}

impl Gesture {
    fn advance(&mut self) -> Vec4 {
        self.tick += 1;
        let t = f32::from(self.tick);
        let Some(action) = &self.action else {
            // Raise the newly selected block from below the frame.
            return self.start * (1. - ease((t / 9.).min(1.)));
        };
        let (windup, strike) = if action.breaking {
            (
                Vec4::new(0.045, -0.045, -0.03, -0.14),
                Vec4::new(-0.17, 0.2, 0.16, 0.61),
            )
        } else {
            (
                Vec4::new(0.01, -0.06, -0.05, 0.07),
                Vec4::new(-0.11, 0.13, 0.28, -0.19),
            )
        };
        let peak = strike * if action.contact { 1. } else { 0.64 };
        let contact = if self.retrigger { 2. } else { 6. };
        if t > contact {
            return peak * (1. - ease(((t - contact) / 10.).min(1.)));
        }
        if self.retrigger {
            self.start.lerp(peak, ease(t / contact))
        } else if self.tick <= 3 {
            self.start.lerp(windup, ease(t / 3.))
        } else {
            windup.lerp(peak, ease((t - 3.) / 3.))
        }
    }
}

impl Hand {
    pub fn sample(&self, fraction: f32) -> Vec4 {
        self.previous.lerp(self.current, fraction)
    }

    pub fn step(
        &mut self,
        player: &Player,
        landed: bool,
        equip: bool,
        action: Option<Action>,
        empty: bool,
    ) {
        if empty {
            *self = Self::default();
            return;
        }
        self.previous = self.current;
        if equip || action.is_some() {
            if equip {
                self.gesture = EQUIP_START;
                self.previous = self.gesture + self.drift;
            }
            // A new swing during windup or early recovery goes directly
            // from the interrupted pose to contact instead of winding up again.
            let retrigger = !equip
                && self
                    .animation
                    .as_ref()
                    .is_some_and(|old| old.action.is_some() && old.tick < 9);
            self.animation = Some(Gesture {
                start: self.gesture,
                action,
                retrigger,
                tick: 0,
            });
        }
        if let Some(animation) = &mut self.animation {
            self.gesture = animation.advance();
            if animation.tick == 16 {
                self.animation = None;
            }
        }

        let velocity = player.velocity;
        let target = if player.flying {
            let speed = (velocity.length() / 10.).min(1.);
            Vec4::new(
                0.024 * speed,
                -0.045 * speed - 0.02 * velocity.y.clamp(-1., 1.),
                0.,
                -0.055 * speed,
            )
        } else if player.grounded {
            let speed = velocity.with_y(0.).length().min(6.);
            self.stride = (self.stride + speed * TICK as f32 * crate::player::STRIDE_PHASE)
                % std::f32::consts::TAU;
            let sway = self.stride.sin();
            Vec4::new(
                0.03 * sway,
                0.022 * (2. * self.stride).sin(),
                0.,
                0.04 * sway,
            ) * (speed / 4.).min(1.)
        } else {
            Vec4::ZERO
        };
        self.drift = self.drift.lerp(target, 0.24);
        self.landing = if landed {
            0.085
        } else {
            (self.landing - 0.008).max(0.)
        };
        self.current = self.gesture + self.drift - Vec4::Y * self.landing;
    }
}
