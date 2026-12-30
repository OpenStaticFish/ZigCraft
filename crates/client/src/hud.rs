//! The gameplay HUD is independent of the menu frontend and the optional
//! developer inspector. All coordinates are logical points, including text.
pub(crate) mod diagnostics;
pub(crate) mod spatial;

use crate::Materials;
use egui::{Align2, Color32, Context, FontId, LayerId, Order, Painter, Rect, pos2, vec2};
use zc_game::{HOTBAR, Inventory, Player};
use zc_renderer::TextureId;

pub(crate) fn painter(ctx: &Context) -> Painter {
    ctx.layer_painter(LayerId::new(Order::Middle, "hud".into()))
}

pub(crate) fn loading(ctx: &Context) {
    let paint = painter(ctx);
    let center = ctx.content_rect().center() - vec2(0., 48.);
    paint.rect_filled(
        Rect::from_center_size(center, vec2(186., 34.)),
        4,
        Color32::from_black_alpha(190),
    );
    paint.text(
        center,
        Align2::CENTER_CENTER,
        "Loading terrain…",
        FontId::proportional(16.),
        Color32::WHITE,
    );
}

pub(crate) fn hotbar(ctx: &Context, materials: &Materials, inventory: &Inventory) {
    let screen = ctx.content_rect();
    let paint = painter(ctx);
    for (thickness, length, color) in [
        (4., 19., Color32::from_black_alpha(115)),
        (2., 17., Color32::from_white_alpha(230)),
    ] {
        for size in [vec2(thickness, length), vec2(length, thickness)] {
            paint.rect_filled(Rect::from_center_size(screen.center(), size), 0, color);
        }
    }
    const CELL: f32 = 42.;
    let center = screen.center_bottom() - vec2(0., 45.);
    let bar = Rect::from_center_size(center, vec2(CELL * HOTBAR as f32, CELL));
    let cell = |index: usize| {
        Rect::from_min_size(bar.min + vec2(index as f32 * CELL, 0.), vec2(CELL, CELL))
    };
    paint.rect_filled(
        bar.expand(4.),
        3,
        Color32::from_rgba_unmultiplied(36, 45, 50, 222),
    );
    paint.rect_filled(
        cell(inventory.selected()),
        1,
        Color32::from_rgb(245, 253, 237),
    );
    for index in 0..HOTBAR {
        paint.rect_filled(cell(index).shrink(2.), 0, Color32::from_rgb(91, 99, 107));
    }
    // Batch every block in the atlas before switching back to the font.
    let slots = &inventory.slots()[..HOTBAR];
    for (index, slot) in slots.iter().enumerate() {
        if !slot.is_empty() {
            let [x, y, w, h] = materials.uv(slot.block);
            paint.image(
                egui::TextureId::User(TextureId::ATLAS.0.into()),
                cell(index).shrink(6.),
                Rect::from_min_size(pos2(x, y), vec2(w, h)),
                Color32::WHITE,
            );
        }
    }
    for (index, slot) in slots.iter().enumerate() {
        let rect = cell(index).shrink(3.);
        number(&paint, rect.min, Align2::LEFT_TOP, index + 1, 11.);
        if !slot.is_empty() && slot.count > 1 {
            number(
                &paint,
                rect.max,
                Align2::RIGHT_BOTTOM,
                slot.count.into(),
                13.,
            );
        }
    }
}

/// Keep counts readable over both snow and dark rock textures.
pub(crate) fn number(paint: &Painter, point: egui::Pos2, anchor: Align2, value: usize, size: f32) {
    let galley = paint.layout_no_wrap(value.to_string(), FontId::monospace(size), Color32::WHITE);
    let bounds = anchor.anchor_size(point, galley.size());
    paint.rect_filled(
        bounds.expand2(vec2(1., 0.)),
        2.,
        Color32::from_black_alpha(158),
    );
    paint.galley(bounds.min, galley, Color32::WHITE);
}

pub(crate) fn status(ctx: &Context, player: &Player, timings: bool, preview: bool) {
    let paint = ctx.layer_painter(LayerId::new(Order::Foreground, "player-status".into()));
    let screen = ctx.content_rect();
    let mut end = screen.right_top() + vec2(-12., 12.);
    let preview_width = if preview {
        (screen.size().min_elem() / 3.).min(320. / ctx.pixels_per_point())
    } else {
        0.
    };
    end.x -= preview_width.max(if timings { 300. } else { 0. });
    for (active, text, color) in [
        (
            player.creative,
            "Creative",
            Color32::from_rgb(146, 213, 255),
        ),
        (player.flying, "Flying", Color32::from_rgb(164, 246, 181)),
    ] {
        if active {
            let galley = paint.layout_no_wrap(text.into(), FontId::proportional(14.), color);
            let rect = Align2::RIGHT_TOP.anchor_size(end, galley.size());
            paint.rect_filled(
                rect.expand2(vec2(6., 3.)),
                3,
                Color32::from_black_alpha(160),
            );
            paint.galley(rect.min, galley, color);
            end.y += rect.height() + 9.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    fn labels(player: &Player) -> Vec<String> {
        let ctx = Context::default();
        let mut inventory = Inventory::default();
        inventory.set(0, Default::default());
        inventory.set(
            1,
            zc_game::Stack {
                count: 1,
                ..inventory.slots()[1]
            },
        );
        let materials = Materials {
            tiles: [[0; 3]; 256],
            pbr: false,
            colors: [[0; 3]; 256],
            resolution: 16,
        };
        let output = ctx.run(Default::default(), |ctx| {
            hotbar(ctx, &materials, &inventory);
            status(ctx, player, false, false);
        });
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) if t.fallback_color != Color32::BLACK => {
                    Some(t.galley.text().to_owned())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn all_slots_numbered_with_counts_only_for_stacks_and_current_modes() {
        let mut player = Player::new(Vec3::ZERO);
        let text = labels(&player);
        for slot in 1..=HOTBAR {
            assert_eq!(text.iter().filter(|s| **s == slot.to_string()).count(), 1);
        }
        assert_eq!(text.iter().filter(|s| *s == "64").count(), HOTBAR - 2);
        assert!(text.iter().any(|s| s == "Creative"));
        assert!(text.iter().any(|s| s == "Flying"));
        player.set_creative(false);
        assert!(
            !labels(&player)
                .iter()
                .any(|s| s == "Creative" || s == "Flying")
        );
    }
}
