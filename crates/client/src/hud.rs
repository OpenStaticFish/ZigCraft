//! The gameplay HUD is independent of the menu frontend and the optional
//! developer inspector. All coordinates are logical points, including text.
pub(crate) mod diagnostics;
pub(crate) mod slots;
pub(crate) mod spatial;

use crate::{Materials, bindings::Bindings, gui::theme::*};
use egui::{Align2, Context, FontId, LayerId, Order, Painter, Rect, vec2};
use zc_game::{HOTBAR, Inventory, Player};

pub(crate) fn painter(ctx: &Context) -> Painter {
    ctx.layer_painter(LayerId::new(Order::Middle, "hud".into()))
}

pub(crate) fn loading(ctx: &Context) {
    let paint = painter(ctx);
    let center = ctx.content_rect().center_bottom() - vec2(0., 134.);
    paint.rect_filled(Rect::from_center_size(center, vec2(164., 30.)), 5, PANEL);
    paint.text(
        center,
        Align2::CENTER_CENTER,
        "Loading terrain…",
        FontId::proportional(BODY),
        TEXT,
    );
}

pub(crate) fn hotbar(
    ctx: &Context,
    materials: &Materials,
    inventory: &Inventory,
    bindings: &Bindings,
) {
    let screen = ctx.content_rect();
    let paint = painter(ctx);
    // Leave the exact aim point open. Both edges stay opaque over snow and caves.
    for axis in [vec2(1., 0.), vec2(0., 1.)] {
        for sign in [-1., 1.] {
            let center = screen.center() + axis * (6. * sign);
            let arm = Rect::from_center_size(center, vec2(2., 2.) + axis * 4.);
            paint.rect_filled(arm.expand(1.), 0, INK);
            paint.rect_filled(arm, 0, TEXT);
        }
    }
    const PITCH: f32 = 50.;
    let bar = Rect::from_center_size(
        screen.center_bottom() - vec2(0., 42.),
        vec2(PITCH * HOTBAR as f32, PITCH),
    );
    paint.rect_filled(bar.expand(3.), 8, INK);
    let selected = inventory.selected();
    slots::Grid {
        stacks: &inventory.slots()[..HOTBAR],
        selected,
        source: None,
        focus: None,
    }
    .draw(&paint, materials, bindings, |i| {
        let lift = if i == selected { 5. } else { 0. };
        Rect::from_min_size(bar.min + vec2(i as f32 * PITCH, -lift), vec2(PITCH, PITCH)).shrink(1.5)
    });
    let name = paint.layout_no_wrap(
        slots::label(inventory.held()),
        FontId::proportional(BODY),
        TEXT,
    );
    let rect = Align2::CENTER_BOTTOM.anchor_size(bar.center_top() - vec2(0., 16.), name.size());
    paint.rect_filled(rect.expand2(vec2(GAP, 4.)), 5, INK);
    paint.galley(rect.min, name, TEXT);
}

/// Painter-only: warnings must be visible on the first frame and never take focus.
pub(crate) fn alert(ctx: &Context, failures: usize, warning: Option<&str>) {
    let paint = ctx.layer_painter(LayerId::new(Order::Tooltip, "world-alert".into()));
    let screen = ctx.content_rect();
    let mut message = match failures {
        0 => String::new(),
        1 => "One chunk failed to save. Check disk space and the game log.".into(),
        n => format!("{n} chunk saves failed. Check disk space and the game log."),
    };
    if let Some(warning) = warning {
        if failures > 0 {
            message.push('\n');
        }
        message.push_str(warning);
    }
    let mut job = egui::text::LayoutJob::simple(
        message,
        FontId::proportional(DETAIL),
        TEXT,
        (screen.width() - 280.).min(620.),
    );
    job.wrap.max_rows = 2;
    let text = paint.layout_job(job);
    let bounds = Align2::CENTER_TOP.anchor_size(
        screen.center_top() + vec2(0., 16.),
        text.size() + vec2(26., 0.),
    );
    paint.rect_filled(bounds.expand(8.), 5, INK);
    paint.circle_filled(bounds.left_center() + vec2(9., 0.), 9., WARN);
    paint.text(
        bounds.left_center() + vec2(9., 0.),
        Align2::CENTER_CENTER,
        "!",
        FontId::monospace(BODY),
        INK,
    );
    paint.galley(bounds.min + vec2(26., 0.), text, TEXT);
}

pub(crate) fn status(ctx: &Context, player: &Player, timings: bool, preview: bool) {
    let paint = ctx.layer_painter(LayerId::new(Order::Foreground, "player-status".into()));
    let screen = ctx.content_rect();
    // Keep the top center clear for save failures even with the profiler open.
    let mut end = if timings || preview {
        screen.left_bottom() + vec2(100., -66.)
    } else {
        screen.right_top() + vec2(-20., 16.)
    };
    for (active, text, flight) in [
        (player.creative, "Creative", false),
        (player.flying, "Flying", true),
    ] {
        if active {
            let rect = Align2::RIGHT_TOP.anchor_size(end, vec2(80., 18.));
            paint.rect_filled(rect.expand2(vec2(8., 5.)), 5, INK);
            let icon = rect.left_center() + vec2(6., 0.);
            if flight {
                for y in [-3., 2.] {
                    paint.line(
                        vec![
                            icon + vec2(-5., y + 3.),
                            icon + vec2(0., y - 1.),
                            icon + vec2(5., y + 3.),
                        ],
                        (2., MINT),
                    );
                }
            } else {
                for x in [-3., 3.] {
                    for y in [-3., 3.] {
                        paint.rect_filled(
                            Rect::from_center_size(icon + vec2(x, y), vec2(5., 5.)),
                            1,
                            MINT,
                        );
                    }
                }
            }
            paint.text(
                rect.left_center() + vec2(20., 0.),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(DETAIL),
                TEXT,
            );
            end.y += 32.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn combined_alert_is_passive_and_stays_above_inventory_at_minimum_size() {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(760., 490.));
        let ctx = Context::default();
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![egui::Event::PointerMoved(
                    screen.center_top() + vec2(0., 25.),
                )],
                ..Default::default()
            },
            |ctx| {
                alert(ctx, 2, Some(&"Could not save. ".repeat(100)));
                // Test during the pass, while egui still has its unused screen rect.
                assert!(!ctx.wants_pointer_input() && !ctx.wants_keyboard_input());
            },
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, egui::Shape::Text(t)
            if t.galley.text().starts_with("2 chunk saves failed.") && t.galley.elided))
        );
        for shape in output.shapes {
            let bounds = shape.shape.visual_bounding_rect();
            assert!(screen.contains_rect(bounds));
            assert!(bounds.bottom() < 70. && bounds.right() < screen.right() - 110.);
        }
    }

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
            hotbar(ctx, &materials, &inventory, &Bindings::default());
            status(ctx, player, false, false);
        });
        output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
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
