//! Layout and pointer capture for the inventory. Movement of a stack is
//! transactional, with no mutation until the pointer is released on a slot.
use crate::Materials;
use egui::{Align2, Color32, Context, FontId, LayerId, Order, Rect, pos2, vec2};
use glam::Vec2;
use zc_game::{HOTBAR, Inventory, SLOTS};
use zc_platform::{ButtonId, InputEvent, InputFrame};
use zc_renderer::TextureId;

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
fn time_rect(start: Vec2, index: usize) -> Rect {
    let width = (CELL * HOTBAR as f32 + 5.) / TIMES.len() as f32;
    Rect::from_min_size(
        pos2(start.x + width * index as f32, start.y + CELL * 4.35 + 12.),
        vec2(width - 8., 32.),
    )
}

fn hit(size: Vec2, p: Vec2) -> Option<Target> {
    let start = origin(size);
    (0..SLOTS)
        .find(|&i| {
            let relative = p - location(start, i);
            relative.min_element() >= 0. && relative.max_element() < CELL - 3.
        })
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

    /// Returns a requested time of day, in fractions of a day.
    pub fn input(
        &mut self,
        input: &InputFrame,
        inv: &mut Inventory,
        extent: [u32; 2],
        scale: f32,
    ) -> Option<f32> {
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
                            if let Some(from) = self.carried.take() {
                                if from != to {
                                    inv.swap(from, to);
                                    // Clicking an occupied slot picks up its former contents.
                                    if !inv.slots()[from].is_empty() {
                                        self.carried = Some(from);
                                    }
                                }
                            } else if start != to {
                                if !inv.slots()[start].is_empty() {
                                    inv.swap(start, to);
                                }
                            } else {
                                if to < HOTBAR {
                                    inv.select(to);
                                }
                                if !inv.slots()[to].is_empty() {
                                    self.carried = Some(to);
                                }
                            }
                        }
                        _ => self.carried = None,
                    }
                }
                InputEvent::Focus(false) | InputEvent::PointerGone => {
                    self.pressed = None;
                    self.carried = None;
                }
                _ => {}
            }
        }
        time
    }

    pub fn draw(&self, ctx: &Context, inv: &Inventory, materials: &Materials) {
        let screen = ctx.content_rect();
        let size = Vec2::new(screen.width(), screen.height());
        let start = origin(size);
        let painter = ctx.layer_painter(LayerId::new(Order::Middle, "inventory".into()));
        painter.rect_filled(screen, 0, Color32::from_black_alpha(155));
        let panel = Rect::from_min_size(
            pos2(start.x - 26., start.y - 69.),
            vec2(CELL * 9. + 49., CELL * 4.35 + 158.),
        );
        painter.rect_filled(panel, 9, Color32::from_rgb(22, 32, 41));
        painter.text(
            panel.min + vec2(26., 18.),
            Align2::LEFT_TOP,
            "Inventory",
            FontId::proportional(25.),
            Color32::WHITE,
        );
        let display = |center, index: usize| {
            let slot = inv.slots()[index];
            if slot.is_empty() {
                return;
            }
            let [x, y, w, h] = materials.uv(slot.block);
            painter.image(
                egui::TextureId::User(TextureId::ATLAS.0.into()),
                Rect::from_center_size(center, vec2(38., 38.)),
                Rect::from_min_size(pos2(x, y), vec2(w, h)),
                Color32::WHITE,
            );
            crate::hud::number(
                &painter,
                center + vec2(23., 23.),
                Align2::RIGHT_BOTTOM,
                slot.count.into(),
                14.,
            );
        };
        for index in 0..SLOTS {
            let top = location(start, index);
            let rect = Rect::from_min_size(pos2(top.x, top.y), vec2(CELL - 3., CELL - 3.));
            let fill = if self.hover == Some(Target::Slot(index)) {
                Color32::from_rgb(69, 99, 100)
            } else if inv.selected() == index {
                Color32::from_rgb(76, 119, 98)
            } else {
                Color32::from_rgb(43, 58, 66)
            };
            painter.rect_filled(rect, 4, fill);
            if self.source() != Some(index) {
                display(rect.center(), index);
            }
        }
        for (index, (_, label)) in TIMES.iter().enumerate() {
            let rect = time_rect(start, index);
            let target = Some(Target::Time(index));
            let color = if self.hover != target {
                Color32::from_rgb(43, 58, 66)
            } else if self.pressed == target {
                Color32::from_rgb(76, 119, 98)
            } else {
                Color32::from_rgb(69, 99, 100)
            };
            painter.rect_filled(rect, 4, color);
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                *label,
                FontId::proportional(15.),
                Color32::WHITE,
            );
        }
        let prompt = match self.hover {
            Some(Target::Slot(i)) if !inv.slots()[i].is_empty() => inv.slots()[i].block.def().name,
            Some(Target::Time(_)) => "Set the time of day",
            _ if self.carried.is_some() => "Click a slot to place or click outside to cancel",
            _ => "Click to pick up and place, or drag between slots",
        };
        painter.text(
            panel.left_bottom() + vec2(26., -13.),
            Align2::LEFT_BOTTOM,
            prompt,
            FontId::proportional(15.),
            Color32::LIGHT_GRAY,
        );
        if let Some(index) = self.source() {
            display(pos2(self.pointer.x, self.pointer.y), index);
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
        bag.input(&input, inv, [1350, 810], 1.5)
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
        bag.input(&input, &mut inv, [1350, 810], 1.5);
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
        backpack.input(&input, &mut inventory, [900, 540], 1.);
        assert_eq!(*inventory.slots(), before);
        input.begin();
        input.push(pointer(0));
        input.button(ButtonId::Mouse(1), true);
        input.push(pointer(16));
        input.button(ButtonId::Mouse(1), false);
        backpack.input(&input, &mut inventory, [900, 540], 1.);
        assert_eq!(inventory.slots()[0], before[16]);
        assert_eq!(inventory.slots()[16], before[0]);
    }
}
