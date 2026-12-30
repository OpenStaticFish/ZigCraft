//! Presentation, input bindings, screens and settings. The host supplies a
//! renderer, a clock and platform events. No native device calls live here.
#![forbid(unsafe_code)]
mod config_file;
pub mod settings;
pub use settings::{Paths, Presets, Settings};
pub mod bindings;
mod geometry;
pub mod hud;
mod materials;
mod play;
mod scene;
pub use materials::Materials;
pub use play::Play;
pub use scene::Scene;
pub mod gui;
#[cfg(feature = "imgui")]
pub mod inspector;
pub mod interface;
pub mod inventory;
pub mod map;
pub mod menu;
