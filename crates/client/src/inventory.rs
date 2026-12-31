//! Layout and pointer capture for the inventory. Movement of a stack is
//! transactional, with no mutation until a drop is confirmed.
use crate::{
    Materials,
    bindings::{Action, Bindings, button_name},
    gui::theme::*,
    hud::slots,
};
use egui::{Align2, Color32, Context, FontId, LayerId, Order, Rect, StrokeKind, pos2, vec2};
use glam::Vec2;
use zc_game::{HOTBAR, Inventory, SLOTS};
use zc_platform::{ButtonId, InputEvent, InputFrame, PadButton};

/// Shared by the inventory and the developer weather panel. Fractions start
/// at midnight and changing the time leaves the freeze setting untouched.
pub(crate) const TIMES: [(f32, &str); 4] =
    [(0.25, "Dawn"), (0.5, "Noon"), (0.75, "Dusk"), (0., "Night")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Slot(usize),
    Time(usize),
}

#[derive(Default)]
pub struct Backpack {
    // A carried stack still occupies its original slot until a successful
    // drop. Closing the screen or losing focus cannot discard it.
    carried: Option<usize>,
    pressed: Option<Target>,
    hover: Option<Target>,
    focus: Option<Target>,
    pointer: Vec2,
}
const CELL: f32 = 57.;
fn origin(size: Vec2) -> Vec2 {
    size * 0.5 - Vec2::new(4.5, 1.8) * CELL
}
fn location(start: Vec2, index: usize) -> Vec2 {
    let row = if index < HOTBAR {
        3.35
    } else {
        (index / HOTBAR - 1) as f32
    };
    start + Vec2::new((index % HOTBAR) as f32, row) * CELL
}
fn slot_rect(start: Vec2, index: usize) -> Rect {
    let top = location(start, index);
    Rect::from_min_size(pos2(top.x, top.y), vec2(CELL - 3., CELL - 3.))
}

fn time_rect(start: Vec2, index: usize) -> Rect {
    let width = (CELL * HOTBAR as f32 + 5.) / TIMES.len() as f32;
    Rect::from_min_size(
        pos2(start.x + width * index as f32, start.y + CELL * 4.35 + 12.),
        vec2(width - 8., TARGET),
    )
}

fn preview_rect(screen: Rect, pointer: Vec2, target: Option<Rect>) -> Rect {
    let pointer = pos2(pointer.x, pointer.y);
    // Leave the entire destination visible, even at its far left edge.
    let right = target.map_or(pointer.x, |r| r.right());
    let left = target.map_or(pointer.x, |r| r.left());
    let x = if right + 54. <= screen.right() {
        (pointer.x + 42.).max(right + 30.)
    } else {
        (pointer.x - 42.).min(left - 30.)
    };
    let y = if pointer.y < screen.top() + 64. {
        pointer.y + 38.
    } else {
        pointer.y - 38.
    };
    Rect::from_center_size(screen.shrink(24.).clamp(pos2(x, y)), vec2(48., 48.))
}

fn hit(size: Vec2, p: Vec2) -> Option<Target> {
    let start = origin(size);
    (0..SLOTS)
        .find(|&i| slot_rect(start, i).contains(pos2(p.x, p.y)))
        .map(Target::Slot)
        .or_else(|| {
            (0..TIMES.len())
                .find(|&i| time_rect(start, i).contains(pos2(p.x, p.y)))
                .map(Target::Time)
        })
}

impl Backpack {
    fn source(&self) -> Option<usize> {
        self.carried.or(match self.pressed {
            Some(Target::Slot(index)) => Some(index),
            _ => None,
        })
    }

    fn activate(&mut self, inv: &mut Inventory, to: usize) {
        if let Some(from) = self.carried.take() {
            if from != to {
                inv.swap(from, to);
                // An occupied destination leaves its former contents in hand.
                self.carried = (!inv.slots()[from].is_empty()).then_some(from);
            }
        } else {
            inv.select(to);
            self.carried = (!inv.slots()[to].is_empty()).then_some(to);
        }
    }

    fn navigate(&mut self, button: ButtonId, target: Target) {
        use ButtonId::{Key, Pad};
        let (i, columns) = match target {
            Target::Slot(i) => (i, HOTBAR),
            Target::Time(i) => (i, TIMES.len()),
        };
        let horizontal = |next| match target {
            Target::Slot(_) => Target::Slot(next),
            Target::Time(_) => Target::Time(next),
        };
        self.focus = Some(match button {
            Key(0x40000050) | Pad(PadButton::Left) if !i.is_multiple_of(columns) => {
                horizontal(i - 1)
            }
            Key(0x4000004f) | Pad(PadButton::Right) if i % columns + 1 < columns => {
                horizontal(i + 1)
            }
            Key(0x40000052) | Pad(PadButton::Up) => match target {
                Target::Time(i) => Target::Slot((2 * i + 1) * HOTBAR / (2 * TIMES.len())),
                Target::Slot(i) if i < HOTBAR => Target::Slot(SLOTS - HOTBAR + i),
                Target::Slot(i) if i >= 2 * HOTBAR => Target::Slot(i - HOTBAR),
                _ => target,
            },
            Key(0x40000051) | Pad(PadButton::Down) => match target {
                Target::Slot(i) if i < HOTBAR => Target::Time(i * TIMES.len() / HOTBAR),
                Target::Slot(i) => Target::Slot((i + HOTBAR) % SLOTS),
                _ => target,
            },
            _ => return,
        });
    }

    /// Returns a requested time of day, in fractions of a day.
    pub fn input(
        &mut self,
        input: &InputFrame,
        inv: &mut Inventory,
        extent: [u32; 2],
        scale: f32,
        bindings: &Bindings,
    ) -> Option<f32> {
        if input.interrupted() {
            *self = Self::default();
            return None;
        }
        let size = Vec2::new(extent[0] as f32, extent[1] as f32) / scale;
        self.pointer = input.pointer / scale;
        self.hover = hit(size, self.pointer);
        let mut time = None;
        for e in &input.events {
            match e {
                InputEvent::Button {
                    button: ButtonId::Mouse(1),
                    pointer,
                    down,
                    ..
                } => {
                    self.focus = None;
                    let target = hit(size, *pointer / scale);
                    if *down {
                        self.pressed = target;
                        if target.is_none() {
                            self.carried = None;
                        }
                        continue;
                    }
                    match (self.pressed.take(), target) {
                        (Some(Target::Time(i)), Some(Target::Time(j))) if i == j => {
                            time = Some(TIMES[i].0);
                        }
                        (Some(Target::Slot(start)), Some(Target::Slot(to))) => {
                            if start != to && self.carried.is_none() {
                                if !inv.slots()[start].is_empty() {
                                    inv.swap(start, to);
                                }
                            } else {
                                self.activate(inv, to);
                            }
                        }
                        _ => self.carried = None,
                    }
                }
                InputEvent::PointerGone => *self = Self::default(),
                InputEvent::Pointer(_) => self.focus = None,
                InputEvent::Button {
                    button,
                    pointer,
                    down: true,
                    repeat: false,
                    ..
                } if self.pressed.is_none() => {
                    // The final hover can be several motion events past this edge.
                    let target = self.focus.or_else(|| hit(size, *pointer / scale));
                    let selected = Target::Slot(inv.selected());
                    if bindings.buttons(Action::UiConfirm).any(|b| b == *button) {
                        // Selection can seed a pickup, never an implicit drop.
                        let target = match target {
                            Some(target) => target,
                            None if self.carried.is_none() => selected,
                            None => continue,
                        };
                        self.focus = Some(target);
                        match target {
                            Target::Slot(i) => self.activate(inv, i),
                            Target::Time(i) => time = Some(TIMES[i].0),
                        }
                    } else {
                        self.navigate(*button, target.unwrap_or(selected));
                    }
                }
                _ => {}
            }
        }
        time
    }

    pub fn draw(&self, ctx: &Context, inv: &Inventory, materials: &Materials, bindings: &Bindings) {
        let screen = ctx.content_rect();
        let size = Vec2::new(screen.width(), screen.height());
        let start = origin(size);
        let painter = ctx.layer_painter(LayerId::new(Order::Foreground, "inventory".into()));
        painter.rect_filled(screen, 0, Color32::from_black_alpha(126));
        let width = CELL * HOTBAR as f32 - 3.;
        let panel = Rect::from_min_size(
            pos2(start.x - 22., start.y - 62.),
            vec2(width + 44., CELL * 4.35 + 152.),
        );
        painter.rect_filled(
            panel.translate(vec2(0., 5.)),
            9,
            Color32::from_black_alpha(80),
        );
        painter.rect_filled(panel, 9, PANEL);
        painter.text(
            panel.min + vec2(22., 31.),
            Align2::LEFT_CENTER,
            "Inventory",
            FontId::proportional(27.),
            TEXT,
        );
        let target = self.focus.or(self.hover);
        let focus = match target {
            Some(Target::Slot(i)) => Some(i),
            _ => None,
        };
        let source = self.source().filter(|&i| !inv.slots()[i].is_empty());
        let title = if let Some(i) = source {
            let stack = inv.slots()[i];
            format!("Carrying   {}  × {}", slots::label(stack), stack.count)
        } else if let Some(i) = focus {
            slots::label(inv.slots()[i])
        } else {
            format!("Selected   {}", slots::label(inv.held()))
        };
        painter.text(
            panel.right_top() + vec2(-22., 31.),
            Align2::RIGHT_CENTER,
            title,
            FontId::proportional(BODY),
            MINT,
        );
        let divider = slot_rect(start, 0).left_top() - vec2(0., 12.);
        painter.text(
            divider,
            Align2::LEFT_CENTER,
            "Hotbar",
            FontId::proportional(DETAIL),
            MUTED,
        );
        painter.line_segment(
            [divider + vec2(56., 0.), divider + vec2(width, 0.)],
            (1., ROW),
        );
        slots::Grid {
            stacks: inv.slots(),
            selected: inv.selected(),
            focus,
            source,
        }
        .draw(&painter, materials, bindings, |i| slot_rect(start, i));
        for (index, (time, label)) in TIMES.iter().enumerate() {
            let rect = time_rect(start, index);
            let active = target == Some(Target::Time(index));
            let pressed = active && self.pressed == target;
            painter.rect_filled(rect, 5, if pressed { MINT } else { ROW });
            if active {
                painter.rect_stroke(rect, 5, (2., TEXT), StrokeKind::Inside);
            }
            painter.text(
                rect.left_center() + vec2(12., 0.),
                Align2::LEFT_CENTER,
                *label,
                FontId::proportional(DETAIL),
                if pressed { INK } else { TEXT },
            );
            painter.text(
                rect.right_center() - vec2(12., 0.),
                Align2::RIGHT_CENTER,
                format!("{:02}:00", (time * 24.) as u8),
                FontId::monospace(13.),
                if pressed { INK } else { MUTED },
            );
        }
        let prompt = match (source, target) {
            (Some(_), Some(Target::Time(_))) => "Time control  ·  Drop on a slot instead".into(),
            (Some(from), Some(Target::Slot(i))) if from == i && self.carried.is_none() => {
                "Release to pick up  ·  Drag to another slot to swap".into()
            }
            (Some(from), Some(Target::Slot(i))) if from == i => {
                "Return to this slot to cancel".into()
            }
            (Some(_), Some(Target::Slot(i))) if inv.slots()[i].is_empty() => {
                "Place in empty slot".into()
            }
            (Some(_), Some(Target::Slot(i))) => {
                format!("Swap with {}", slots::label(inv.slots()[i]))
            }
            (Some(_), None) => "Choose a slot to place  ·  Click outside to cancel".into(),
            (_, Some(Target::Slot(i))) if inv.slots()[i].is_empty() => {
                "Nothing to pick up  ·  Drop a stack here".into()
            }
            (_, Some(Target::Time(_))) => "Set the time of day".into(),
            _ if self.focus.is_some() => format!(
                "Arrows to move  ·  {} to pick up",
                button_name(bindings.buttons(Action::UiConfirm).next())
            ),
            _ => "Click to pick up or place  ·  Drag to swap".into(),
        };
        painter.text(
            panel.center_bottom() - vec2(0., 20.),
            Align2::CENTER_CENTER,
            prompt,
            FontId::proportional(DETAIL),
            if source.is_some() { MINT } else { MUTED },
        );
        if let Some(i) = source
            && self.focus.is_none()
        {
            slots::carried(
                &painter,
                materials,
                preview_rect(screen, self.pointer, focus.map(|i| slot_rect(start, i))),
                inv.slots()[i],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn click(bag: &mut Backpack, inv: &mut Inventory, point: Vec2) -> Option<f32> {
        let mut input = InputFrame::default();
        input.push(InputEvent::Pointer(point * 1.5));
        input.button(ButtonId::Mouse(1), true);
        input.button(ButtonId::Mouse(1), false);
        bag.input(&input, inv, [1350, 810], 1.5, &Bindings::default())
    }

    #[test]
    fn confirm_over_margin_keeps_backpack_stack_in_hand() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        inv.select(4);
        inv.remove(12, 17);
        let expected = *inv.slots();
        let start = origin(Vec2::new(900., 540.));
        click(&mut bag, &mut inv, location(start, 12) + Vec2::splat(20.));
        for confirm in [ButtonId::Key(13), ButtonId::Pad(PadButton::South)] {
            let mut input = InputFrame::default();
            input.push(InputEvent::Pointer((start - Vec2::X * 10.) * 1.5));
            input.button(confirm, true);
            input.button(confirm, false);
            bag.input(&input, &mut inv, [1350, 810], 1.5, &Bindings::default());
            assert_eq!(bag.source(), Some(12));
            assert_eq!(bag.focus, None);
            assert_eq!(inv.selected(), 4);
            assert_eq!(*inv.slots(), expected);
        }
    }

    #[test]
    fn confirm_uses_pointer_at_press_not_later_motion_in_the_same_poll() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        inv.remove(1, 7);
        inv.remove(2, 23);
        let mut expected = *inv.slots();
        let slot = |i| location(origin(Vec2::new(900., 540.)), i) + Vec2::splat(20.);
        click(&mut bag, &mut inv, slot(0));
        let mut input = InputFrame::default();
        input.push(InputEvent::Pointer(slot(1) * 1.5));
        input.button(ButtonId::Key(13), true);
        input.push(InputEvent::Pointer(slot(2) * 1.5));
        bag.input(&input, &mut inv, [1350, 810], 1.5, &Bindings::default());
        expected.swap(0, 1);
        assert_eq!(*inv.slots(), expected);
        assert_eq!(bag.source(), Some(0));
        assert_eq!(bag.focus, None);
        assert_eq!(bag.hover, Some(Target::Slot(2)));
    }

    #[test]
    fn carried_preview_clears_every_slot_corner_at_minimum_size() {
        let screen = Rect::from_min_size(pos2(0., 0.), vec2(760., 490.));
        let start = origin(Vec2::new(screen.width(), screen.height()));
        for i in 0..SLOTS {
            let target = slot_rect(start, i);
            for p in [
                target.min,
                target.right_top(),
                target.max,
                target.left_bottom(),
            ] {
                let preview = preview_rect(screen, Vec2::new(p.x, p.y), Some(target));
                assert!(screen.contains_rect(preview));
                assert!(!preview.intersects(target.expand(3.)));
            }
        }
    }

    #[test]
    fn keyboard_and_controller_share_carry_and_cancel_with_pointer() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        inv.set(SLOTS - HOTBAR, Default::default());
        let mut expected = *inv.slots();
        let mut bindings = Bindings::default();
        let confirm = ButtonId::Key(113);
        bindings.set(Action::UiConfirm, false, Some(confirm));
        let mut press = |bag: &mut Backpack, button| {
            let mut input = InputFrame::default();
            input.button(button, true);
            input.button(button, false);
            bag.input(&input, &mut inv, [1280, 720], 1., &bindings)
        };
        press(&mut bag, ButtonId::Key(13));
        assert_eq!(bag.source(), None);
        press(&mut bag, confirm);
        assert_eq!(bag.source(), Some(0));
        press(&mut bag, ButtonId::Key(0x40000052));
        press(&mut bag, ButtonId::Pad(PadButton::South));
        expected.swap(0, SLOTS - HOTBAR);
        assert_eq!(bag.source(), None);
        assert_eq!(*inv.slots(), expected);
        let slot = location(origin(Vec2::new(900., 540.)), 2) + Vec2::splat(20.);
        click(&mut bag, &mut inv, slot);
        assert!(bag.focus.is_none());
        assert_eq!(bag.source(), Some(2));
        let mut interrupted = InputFrame::default();
        interrupted.push(InputEvent::Focus(false));
        interrupted.push(InputEvent::Focus(true));
        interrupted.button(confirm, true);
        bag.input(&interrupted, &mut inv, [1280, 720], 1., &bindings);
        assert_eq!(bag.source(), None);
        assert_eq!(*inv.slots(), expected);
    }

    #[test]
    fn click_swaps_chain_until_the_next_empty_slot() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        inv.set(15, Default::default());
        let mut expected = *inv.slots();
        let slot = |i| location(origin(Vec2::new(900., 540.)), i) + Vec2::splat(20.);
        click(&mut bag, &mut inv, slot(3));
        assert_eq!(bag.source(), Some(3));
        assert_eq!(inv.selected(), 3);
        assert_eq!(*inv.slots(), expected);
        click(&mut bag, &mut inv, slot(10));
        expected.swap(3, 10);
        assert_eq!(*inv.slots(), expected);
        assert_eq!(bag.source(), Some(3));
        click(&mut bag, &mut inv, slot(15));
        expected.swap(3, 15);
        assert_eq!(*inv.slots(), expected);
        assert_eq!(bag.source(), None);
        click(&mut bag, &mut inv, slot(3));
        assert_eq!(bag.source(), None);
    }

    #[test]
    fn cancel_click_or_lose_focus_keeps_the_original_stack() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        let before = *inv.slots();
        let slot = location(origin(Vec2::new(900., 540.)), 1) + Vec2::splat(20.);
        for cancel in [slot, Vec2::ZERO] {
            click(&mut bag, &mut inv, slot);
            click(&mut bag, &mut inv, cancel);
            assert_eq!(bag.source(), None);
        }
        click(&mut bag, &mut inv, slot);
        let mut input = InputFrame::default();
        input.push(InputEvent::Focus(false));
        bag.input(&input, &mut inv, [1350, 810], 1.5, &Bindings::default());
        assert_eq!(bag.source(), None);
        assert_eq!(*inv.slots(), before);
    }

    #[test]
    fn time_buttons_have_distinct_hits_at_scaled_coordinates() {
        let mut bag = Backpack::default();
        let mut inv = Inventory::default();
        let before = *inv.slots();
        for (index, hour) in [6., 12., 18., 0.].into_iter().enumerate() {
            let rect = time_rect(origin(Vec2::new(900., 540.)), index);
            let p = rect.center();
            let time = click(&mut bag, &mut inv, Vec2::new(p.x, p.y)).unwrap();
            assert_eq!(time * 24., hour);
        }
        assert_eq!(*inv.slots(), before);
    }

    #[test]
    fn drag_release_swaps_and_cancel_preserves_stacks() {
        let mut backpack = Backpack::default();
        let mut inventory = Inventory::default();
        let mut input = InputFrame::default();
        let before = *inventory.slots();
        let pointer =
            |i| InputEvent::Pointer(location(origin(Vec2::new(900., 540.)), i) + Vec2::splat(20.));
        input.push(pointer(0));
        input.button(ButtonId::Mouse(1), true);
        input.push(InputEvent::PointerGone);
        input.push(pointer(16));
        input.button(ButtonId::Mouse(1), false);
        backpack.input(&input, &mut inventory, [900, 540], 1., &Bindings::default());
        assert_eq!(*inventory.slots(), before);
        input.begin();
        input.push(pointer(0));
        input.button(ButtonId::Mouse(1), true);
        input.push(pointer(16));
        input.button(ButtonId::Mouse(1), false);
        backpack.input(&input, &mut inventory, [900, 540], 1., &Bindings::default());
        assert_eq!(inventory.slots()[0], before[16]);
        assert_eq!(inventory.slots()[16], before[0]);
    }
}
