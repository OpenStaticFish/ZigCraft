//! SDL display selection and optional compositor connector lookup. All
//! placement is advisory. Never move another application's focused window.
use super::{VideoSubsystem, Window, WindowFlags, WindowOptions};
use anyhow::{Context, Result};
use sdl3::rect::Rect;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    position: [i32; 2],
    size: [u32; 2],
}

fn center(area: Rect, w: u32, h: u32) -> Placement {
    let (w, h) = (w.min(area.width()), h.min(area.height()));
    Placement {
        position: [
            area.x().saturating_add(((area.width() - w) / 2) as i32),
            area.y().saturating_add(((area.height() - h) / 2) as i32),
        ],
        size: [w, h],
    }
}

#[cfg(target_os = "linux")]
fn named_output(data: &[u8], name: &str) -> Option<Rect> {
    let list: serde_json::Value = serde_json::from_slice(data).ok()?;
    let m = list.as_array()?.iter().find(|m| {
        m["name"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
            && m["disabled"] != true
    })?;
    let scale = m["scale"].as_f64().unwrap_or(1.);
    if !(0.25..=8.).contains(&scale) {
        return None;
    }
    let size = |key: &str| {
        let side = m[key].as_u64()?;
        (1..=65536)
            .contains(&side)
            .then(|| (side as f64 / scale).round().max(1.) as u32)
    };
    let (mut width, mut height) = (size("width")?, size("height")?);
    if m["transform"].as_u64().unwrap_or_default() % 2 == 1 {
        std::mem::swap(&mut width, &mut height);
    }
    Some(Rect::new(
        m["x"].as_i64()?.try_into().ok()?,
        m["y"].as_i64()?.try_into().ok()?,
        width,
        height,
    ))
}

fn compositor_output(name: &str) -> Option<Rect> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
        && std::env::var_os("ZIGCRAFT_PRIVATE_COMPOSITOR").is_none()
    {
        let output = std::process::Command::new("timeout")
            .args(["-k", "1s", "2s", "hyprctl", "monitors", "-j"])
            .output()
            .ok()?;
        if output.status.success() && output.stdout.len() <= 128 * 1024 {
            return named_output(&output.stdout, name);
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = name;
    None
}

pub(super) fn create_window(video: &VideoSubsystem, options: &WindowOptions) -> Result<Window> {
    let (w, h) = (options.width.max(320), options.height.max(180));
    let displays = video.displays()?;
    let bounds = |d: &sdl3::video::Display| d.get_usable_bounds().or_else(|_| d.get_bounds()).ok();
    let selected = options
        .monitor_name
        .as_deref()
        .and_then(|name| {
            displays
                .iter()
                .find(|d| d.get_name().is_ok_and(|s| s.eq_ignore_ascii_case(name)))
                .and_then(bounds)
                .or_else(|| compositor_output(name))
        })
        .or_else(|| {
            options
                .monitor_index
                .and_then(|index| displays.get(index))
                .and_then(bounds)
        });
    let placement = selected.map(|area| center(area, w, h));
    let [w, h] = placement.map_or([w, h], |p| p.size);
    let mut builder = video.window("Craftination", w, h);
    builder.vulkan().resizable().high_pixel_density();
    if options.hidden {
        builder.hidden();
    }
    if options.fullscreen {
        builder.fullscreen();
    }
    if options.no_focus {
        let flags = builder.flags() | WindowFlags::NOT_FOCUSABLE;
        builder.set_flags(flags);
    }
    if let Some(Placement {
        position: [x, y], ..
    }) = placement
    {
        builder.position(x, y);
    } else {
        if options.monitor_name.is_some() || options.monitor_index.is_some() {
            tracing::warn!("requested display unavailable, using compositor default");
        }
        builder.position_centered();
    }
    builder.build().context("create Vulkan window")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_to_the_selected_display_and_centers_on_negative_origins() {
        let area = Rect::new(-1920, 100, 1920, 1080);
        let p = center(area, 1280, 2160);
        assert_eq!(p.size, [1280, 1080]);
        assert_eq!(p.position, [-1600, 100]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn connector_dimensions_respect_rotation_and_fractional_scale() {
        let data = br#"[{"name":"DP-1","width":3840,"height":2160,"x":-1440,"y":0,"scale":1.5,"transform":1},{"name":"DP-2","width":0,"height":1200}]"#;
        assert_eq!(
            named_output(data, "dp-1"),
            Some(Rect::new(-1440, 0, 1440, 2560))
        );
        assert_eq!(named_output(data, "DP-2"), None);
        assert_eq!(named_output(b"error", "DP-1"), None);
    }
}
