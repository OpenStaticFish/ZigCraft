//! Reproducible cameras for lighting and shader diagnostics. Positions are feet,
//! in world blocks, and pitch is converted from the reference angles in degrees.
use crate::Player;
use glam::Vec3;
use std::f32::consts::FRAC_PI_2;

pub const LIGHTING_SCENES: [&str; 8] = [
    "noon",
    "low-sun",
    "sealed-cave",
    "rgb-emitter",
    "foliage-cutout",
    "water",
    "cross-chunk-corridor",
    "cave-entrance",
];

pub fn scene(name: &str) -> Option<(Player, f32)> {
    let (x, y, z, pitch, yaw, time): (_, _, _, f32, _, _) = match name {
        "noon" => (0., 68., 18., -8., FRAC_PI_2, 0.5),
        "low-sun" => (0., 68., 18., -8., FRAC_PI_2, 0.3),
        "sealed-cave" => (-25., 65., -4., 0., FRAC_PI_2, 0.5),
        "rgb-emitter" => (-46., 65., -5., 0., FRAC_PI_2, 0.5),
        "foliage-cutout" => (12., 67., 10., -8., FRAC_PI_2, 0.5),
        "water" => (25., 68., -12., -18., FRAC_PI_2, 0.5),
        "cross-chunk-corridor" => (10., 65., 32., 0., 0., 0.5),
        "bend" => (5.5, 65., -14., -8., FRAC_PI_2, 0.5),
        "cave-entrance" | "dug-cave" | "dug" | "test" => (0., 65., -16., -5., FRAC_PI_2, 0.5),
        _ => return None,
    };
    let mut player = Player::new(Vec3::new(x, y, z));
    player.pitch = pitch.to_radians();
    player.yaw = yaw;
    Some((player, time))
}
