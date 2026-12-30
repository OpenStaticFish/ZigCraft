//! Lightweight developer controls for builds without Dear ImGui.
//! Hotkeys and frame measurements are shared with the default inspector.
use super::{Overlays, Presentation};
use crate::{Play, Settings, hud::spatial::Slice};
use egui::{Align2, Color32, Context, FontId, Rect, Stroke, pos2, vec2};

impl Overlays {
    pub(super) fn draw(&mut self, ctx: &Context, view: &Presentation<'_>, timestamps: bool) {
        use crate::hud::diagnostics::{chunks, player, readout, streaming, target, timings};
        self.draw_spatial(ctx, view.settings);
        let play = &*view.play;
        let stats = view.stats;
        let world = std::cell::LazyCell::new(|| play.world.stats());
        if self.fps || self.chunks {
            let mut text = if self.chunks {
                chunks(play, play.game.center(), &world, stats)
            } else {
                streaming(&world, stats)
            };
            if self.fps {
                let ms = view.dt.max(0.000001) * 1000.;
                text = format!(
                    "{:.1} FPS  {ms:.2} ms\n{}\n{text}",
                    1000. / ms,
                    player(play)
                );
            }
            readout(ctx, Align2::LEFT_TOP, text);
        }
        if self.timings {
            let ms = view.dt.max(0.000001) * 1000.;
            readout(
                ctx,
                Align2::RIGHT_TOP,
                format!(
                    "{:.1} FPS  {ms:.2} ms\nBegin {:.2} ms   Fence {:.2} ms\nRecord {:.2} ms   Submit {:.2} ms\n{}",
                    1000. / ms,
                    stats.cpu.begin_frame_ms,
                    stats.cpu.fence_wait_ms,
                    stats.cpu.record_ms,
                    stats.cpu.submit_ms,
                    timings(&world, stats, stats.gpu.as_ref(), timestamps)
                ),
            );
        }
        let mut details = String::new();
        if self.block {
            details = play.game.target.map_or_else(
                || "No block in reach".into(),
                |hit| {
                    format!(
                        "{}  #{}   {:.2} blocks\n{}",
                        hit.block.def().name,
                        hit.block.raw(),
                        hit.distance,
                        target(
                            play,
                            hit,
                            &view.materials.tiles,
                            &view.settings.texture_pack
                        )
                    )
                },
            );
        }
        if view.settings.shadow_probe_enabled {
            let screen = ctx.content_rect();
            self.spatial
                .shadow_probe(play, screen.aspect_ratio(), |text, _| {
                    if !details.is_empty() {
                        details.push('\n');
                    }
                    details.push_str(text);
                });
        }
        if !details.is_empty() {
            readout(ctx, Align2::RIGHT_BOTTOM, details);
        }
    }

    pub(super) fn menu(
        &mut self,
        ctx: &Context,
        s: &mut Settings,
        play: &mut Play,
        wireframe: bool,
    ) {
        let mut open = self.interactive;
        egui::Window::new("Craftination inspector")
            .anchor(Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .order(egui::Order::Foreground)
            .fade_in(false)
            .fade_out(false)
            .frame(egui::Frame::window(&ctx.style()).fill(Color32::from_rgb(23, 35, 42)))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.set_width(410.);
                let spacing = ui.spacing_mut();
                spacing.item_spacing = vec2(10., 5.);
                spacing.interact_size.y = 21.;
                spacing.button_padding = vec2(6., 2.);
                ui.columns(2, |cols| {
                    let ui = &mut cols[0];
                    ui.strong("Diagnostics");
                    ui.checkbox(&mut self.fps, "FPS and world (F2)");
                    ui.checkbox(&mut self.timings, "Frame timing (F4)");
                    ui.checkbox(&mut self.block, "Block info (F5)");
                    ui.checkbox(&mut self.chunks, "Chunk inspector (J)");
                    if ui
                        .checkbox(&mut s.shadow_probe_enabled, "Shadow probe (F6)")
                        .changed()
                    {
                        s.shadow_sandbox_enabled |= s.shadow_probe_enabled;
                    }
                    if ui
                        .checkbox(&mut s.debug_frustum_active, "Frozen frustum (H)")
                        .changed()
                    {
                        self.spatial.reset_frustum();
                    }
                    ui.checkbox(&mut s.debug_lpv_overlay_active, "LPV slice (F11)");
                    ui.separator();
                    ui.strong("Player and time");
                    let mut creative = play.game.player.creative;
                    if ui.checkbox(&mut creative, "Creative (F12)").changed() {
                        play.game.player.set_creative(creative);
                    }
                    ui.checkbox(&mut play.game.environment.clock.frozen, "Freeze sun (N)");
                    let ui = &mut cols[1];
                    ui.strong("Rendering");
                    ui.add_enabled(
                        wireframe,
                        egui::Checkbox::new(&mut s.wireframe_enabled, "Wireframe (F)"),
                    );
                    ui.checkbox(&mut s.textures_enabled, "Textures (T)");
                    ui.checkbox(&mut s.vsync, "VSync (V)");
                    ui.checkbox(&mut s.geometry_prepass, "Geometry prepass (F7)");
                    ui.checkbox(&mut s.ssao_enabled, "SSAO (F8)");
                    ui.checkbox(&mut s.fog_enabled, "Fog (F10)");
                    ui.checkbox(&mut s.clouds_enabled, "Clouds");
                    ui.checkbox(&mut s.lpv_enabled, "Light propagation (LPV)");
                    ui.checkbox(&mut s.shadow_sandbox_enabled, "Shadow pass");
                    ui.checkbox(&mut s.shadow_beauty_enabled, "Apply shadows to scene");
                });
                ui.separator();
                let mut channel = s.debug_channel;
                let active = Settings::TERRAIN_VIEWS
                    .iter()
                    .find(|(id, _)| *id == channel)
                    .map_or("Unknown", |(_, label)| *label);
                egui::ComboBox::from_label("Terrain view")
                    .selected_text(active)
                    .show_ui(ui, |ui| {
                        for (id, label) in Settings::TERRAIN_VIEWS {
                            ui.selectable_value(&mut channel, id, label);
                        }
                    });
                if channel != s.debug_channel {
                    s.set_debug_channel(channel);
                    s.shadow_sandbox_enabled |= (1..=4).contains(&channel);
                }
                egui::ComboBox::from_label("Shadow preview")
                    .selected_text(
                        self.preview
                            .map_or_else(|| "Off".into(), |i| format!("Cascade {i}")),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.preview, None, "Off");
                        for i in 0..4 {
                            if ui
                                .selectable_value(
                                    &mut self.preview,
                                    Some(i),
                                    format!("Cascade {i}"),
                                )
                                .changed()
                            {
                                s.shadow_sandbox_enabled = true;
                            }
                        }
                    });
            });
        self.interactive = open;
    }

    fn draw_spatial(&mut self, ctx: &Context, settings: &Settings) {
        let screen = ctx.content_rect();
        let paint = crate::hud::painter(ctx);
        if settings.debug_frustum_active {
            let color = Color32::from_rgb(46, 242, 245);
            if self.spatial.frustum(screen.size().into(), |a, b| {
                paint.line_segment([a.into(), b.into()], Stroke::new(2_f32, color));
            }) {
                paint.text(
                    screen.left_bottom() + vec2(9., -9.),
                    Align2::LEFT_BOTTOM,
                    "H  Frozen camera frustum",
                    FontId::monospace(13.),
                    color,
                );
            }
        } else {
            self.spatial.reset_frustum();
        }
        if settings.debug_lpv_overlay_active {
            draw_slice(&paint, screen, &self.spatial.slice);
        }
    }
}

fn draw_slice(paint: &egui::Painter, screen: Rect, slice: &Slice) {
    let side = (screen.height() * 0.28)
        .clamp(128., 260.)
        .min(screen.width() * 0.4);
    let font = FontId::monospace(13.);
    if slice.side == 0 {
        let message = paint.layout_no_wrap("LPV input unavailable".into(), font, Color32::WHITE);
        let pos = pos2(14., screen.bottom() - 59.);
        paint.rect_filled(
            Rect::from_min_size(pos, message.size()).expand(5.),
            4,
            Color32::from_black_alpha(174),
        );
        paint.galley(pos, message, Color32::WHITE);
        return;
    }
    let area = Rect::from_min_size(pos2(14., screen.bottom() - side - 59.), vec2(side, side));
    paint.rect_filled(
        area.expand2(vec2(6., 23.)),
        4,
        Color32::from_black_alpha(174),
    );
    paint.text(
        area.left_top() - vec2(0., 4.),
        Align2::LEFT_BOTTOM,
        format!("LPV input   Y {:.1}", slice.y),
        font.clone(),
        Color32::WHITE,
    );
    let pixel = side / slice.side as f32;
    let place = |v: glam::Vec2| area.min + vec2(v.x, v.y) * pixel;
    paint.rect_filled(area, 0, Color32::from_rgb(18, 26, 33));
    slice.occupied(|start, end| {
        paint.rect_filled(
            Rect::from_min_max(place(start), place(end)),
            0,
            Color32::from_rgb(105, 143, 158),
        );
    });
    for &(point, [r, g, b, _]) in &slice.emitters {
        paint.circle_filled(
            place(point),
            (pixel * 0.42).max(1.5),
            Color32::from_rgb((r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8),
        );
    }
    paint.circle_stroke(
        place(slice.camera),
        4.,
        Stroke::new(1.6_f32, Color32::WHITE),
    );
    paint.text(
        area.left_bottom() + vec2(0., 4.),
        Align2::LEFT_TOP,
        format!("Lights {} / {}", slice.emitters.len(), slice.light_count),
        font,
        Color32::WHITE,
    );
}
