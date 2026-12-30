//! ImGui presentation for the shared world-space diagnostics.
use crate::{
    Play, Settings,
    hud::spatial::{Slice, Spatial},
};
use glam::Vec2;
use imgui::{Condition, Ui};

impl Spatial {
    pub(in crate::inspector) fn draw_shadow_probe(&self, ui: &Ui, play: &Play) {
        let [w, h] = ui.io().display_size;
        self.shadow_probe(play, w / h, |line, secondary| {
            if secondary {
                ui.text_disabled(line);
            } else {
                ui.text(line);
            }
        });
    }
    pub(in crate::inspector) fn draw(&mut self, ui: &Ui, settings: &Settings) {
        let size = ui.io().display_size;
        if settings.debug_frustum_active {
            let draw = ui.get_background_draw_list();
            let color = [0.18, 0.95, 0.96, 0.94];
            if self.frustum(size, |a, b| {
                draw.add_line(a, b, color).thickness(2.).build();
            }) {
                draw.add_text([9., size[1] - 24.], color, "H  Frozen camera frustum");
            }
        } else {
            self.reset_frustum();
        }
        if settings.debug_lpv_overlay_active {
            self.slice.draw(ui);
        }
    }
}

impl Slice {
    fn draw(&self, ui: &Ui) {
        let [w, h] = ui.io().display_size;
        ui.window("##lpv-slice")
            .no_inputs()
            .no_decoration()
            .always_auto_resize(true)
            .focus_on_appearing(false)
            .movable(false)
            .bg_alpha(0.82)
            .position([8., h - 32.], Condition::Always)
            .position_pivot([0., 1.])
            .build(|| {
                if self.side == 0 {
                    ui.text("LPV input unavailable");
                    return;
                }
                ui.text(format!("LPV input   Y {:.1}", self.y));
                let side = (h * 0.28).clamp(128., 260.).min(w * 0.4);
                let base = Vec2::from(ui.cursor_screen_pos());
                let pixel = side / self.side as f32;
                let draw = ui.get_window_draw_list();
                draw.add_rect(
                    base.to_array(),
                    (base + Vec2::splat(side)).to_array(),
                    [0.07, 0.10, 0.13, 1.],
                )
                .filled(true)
                .build();
                self.occupied(|start, end| {
                    let a = base + start * pixel;
                    let b = base + end * pixel;
                    draw.add_rect(a.to_array(), b.to_array(), [0.41, 0.56, 0.62, 1.])
                        .filled(true)
                        .build();
                });
                for &(point, color) in &self.emitters {
                    draw.add_circle(
                        (base + point * pixel).to_array(),
                        (pixel * 0.42).max(1.5),
                        color,
                    )
                    .filled(true)
                    .build();
                }
                draw.add_circle(
                    (base + self.camera * pixel).to_array(),
                    4.,
                    [1., 1., 1., 1.],
                )
                .thickness(1.6)
                .build();
                ui.dummy([side, side]);
                ui.text(format!(
                    "Lights {} / {}",
                    self.emitters.len(),
                    self.light_count
                ));
            });
    }
}
