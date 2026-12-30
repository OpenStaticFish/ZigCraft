//! The same eye paths are used by the graphics harness and CPU replay tests.
use clap::ValueEnum;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Scenario {
    Stationary,
    Traversal,
    RapidTurn,
    TeleportEviction,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    /// Camera position, including the player's eye-height offset.
    pub pos: Vec3,
    pub look: Vec3,
}

impl Pose {
    pub fn yaw(self) -> f32 {
        self.look.z.atan2(self.look.x)
    }
    pub fn pitch(self) -> f32 {
        self.look
            .y
            .atan2((self.look.x * self.look.x + self.look.z * self.look.z).sqrt())
    }
}

#[derive(Clone, Copy)]
struct Waypoint {
    pos: Vec3,
    look: Vec3,
    seconds: f32,
}

const fn waypoint(pos: [f32; 3], look: [f32; 3], seconds: f32) -> Waypoint {
    Waypoint {
        pos: Vec3::from_array(pos),
        look: Vec3::from_array(look),
        seconds,
    }
}

const START: [f32; 3] = [8., 100., 8.];
const STATIONARY: [Waypoint; 1] = [waypoint(START, [1., -0.1, 0.], 60.)];
const TRAVERSAL: [Waypoint; 6] = [
    waypoint(START, [1., 0., 0.], 5.),
    waypoint([200., 150., 200.], [0., -0.3, 1.], 10.),
    waypoint([-500., 80., 300.], [1., 0., -1.], 10.),
    waypoint([-900., 120., -200.], [0.2, -0.7, 0.1], 10.),
    waypoint([300., 90., -800.], [-1., 0.25, 0.2], 10.),
    waypoint([900., 160., 700.], [0.3, -0.9, -0.1], 15.),
];
const RAPID_TURN: [Waypoint; 4] = [
    waypoint(START, [1., 0., 0.], 1.),
    waypoint(START, [0.2, -0.2, 1.], 1.),
    waypoint(START, [-1., 0.1, 0.], 1.),
    waypoint(START, [-0.2, 0.2, -1.], 1.),
];
const TELEPORT: [Waypoint; 5] = [
    waypoint(START, [1., -0.1, 0.], 4.),
    waypoint([1536., 140., 512.], [-1., -0.2, 0.], 4.),
    waypoint([-1536., 120., 1024.], [0., -0.1, -1.], 4.),
    waypoint([-1024., 160., -1536.], [1., -0.3, 0.2], 4.),
    waypoint([1024., 110., -1024.], [0.1, -0.1, 1.], 4.),
];

impl Scenario {
    pub const ALL: [Self; 4] = [
        Self::Stationary,
        Self::Traversal,
        Self::RapidTurn,
        Self::TeleportEviction,
    ];

    pub fn parse(name: &str) -> anyhow::Result<Self> {
        Self::from_str(name, false).map_err(anyhow::Error::msg)
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Stationary => "stationary",
            Self::Traversal => "traversal",
            Self::RapidTurn => "rapid-turn",
            Self::TeleportEviction => "teleport-eviction",
        }
    }
    fn path(self) -> &'static [Waypoint] {
        match self {
            Self::Stationary => &STATIONARY,
            Self::Traversal => &TRAVERSAL,
            Self::RapidTurn => &RAPID_TURN,
            Self::TeleportEviction => &TELEPORT,
        }
    }

    pub fn period_s(self) -> f32 {
        self.path().iter().map(|w| w.seconds).sum()
    }

    pub fn pose(self, elapsed_s: f32) -> Pose {
        let path = self.path();
        let mut remaining = if elapsed_s.is_finite() {
            elapsed_s.max(0.) % self.period_s()
        } else {
            0.
        };
        let continuous = self != Self::TeleportEviction;
        for (i, w) in path.iter().enumerate() {
            if remaining < w.seconds
                || (continuous && remaining == w.seconds)
                || i + 1 == path.len()
            {
                if !continuous {
                    return Pose {
                        pos: w.pos,
                        look: w.look.normalize(),
                    };
                }
                let next = path[(i + 1) % path.len()];
                let t = (remaining / w.seconds).clamp(0., 1.);
                let eased = t * t * (3. - 2. * t);
                let blend = |a: Vec3, b: Vec3| a + (b - a) * eased;
                return Pose {
                    pos: blend(w.pos, next.pos),
                    look: blend(w.look, next.look).normalize(),
                };
            }
            remaining -= w.seconds;
        }
        unreachable!("each scenario has at least one waypoint")
    }
}

impl fmt::Display for Scenario {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loop_and_segment_boundaries() {
        for scenario in Scenario::ALL {
            assert_eq!(Scenario::parse(scenario.name()).unwrap(), scenario);
            let first = scenario.pose(0.);
            assert_eq!(first, scenario.pose(scenario.period_s()));
            assert!(first.look.is_normalized());
        }
        assert!(Scenario::parse("unbounded").is_err());
        let mid = Scenario::Traversal.pose(2.5);
        assert_eq!(mid.pos, Vec3::new(104., 125., 104.));
        assert_eq!(Scenario::TeleportEviction.pose(3.99).pos.x, 8.);
        assert_eq!(Scenario::TeleportEviction.pose(4.).pos.x, 1536.);
        assert_eq!(Scenario::RapidTurn.pose(2.).pos, Vec3::from_array(START));
        assert!(Scenario::Stationary.pose(2.).pitch() < 0.);
        assert_eq!(Scenario::Traversal.pose(0.).yaw(), 0.);
    }
}
