//! One atlas batch for the block previews between the wells and their labels.
use crate::{
    Materials,
    bindings::{Action, Bindings, button_name},
    gui::theme::*,
};
use egui::{Align2, Color32, FontId, Mesh, Painter, Rect, StrokeKind, epaint::Vertex, pos2, vec2};
use zc_game::{HOTBAR, Stack};
use zc_platform::ButtonId;
use zc_renderer::TextureId;
use zc_voxel::{BlockId, Face, RenderShape};

pub(crate) fn label(stack: Stack) -> String {
    if stack.is_empty() {
        return "Empty slot".into();
    }
    let mut name = stack.block.def().name.replace('_', " ");
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    name
}

fn shortcut(bindings: &Bindings, index: usize) -> String {
    let action = Action::ALL[Action::Slot1 as usize + index];
    match bindings.buttons(action).next() {
        None => "—".into(),
        Some(ButtonId::Mouse(n)) => format!("M{n}"),
        id => button_name(id),
    }
}

fn preview(mesh: &mut Mesh, materials: &Materials, block: BlockId, rect: Rect) {
    // Water, foliage and grass tops are grayscale masks in the atlas.
    let def = block.def();
    let mut quad = |corners: [_; 4], face: Face, shade: u8| {
        let [u, v, w, h] = materials.face_uv(block, face);
        let color = if def.is_tintable || (block == BlockId::GRASS && face == Face::Top) {
            let [r, g, b] = def
                .default_color
                .map(|c| (c.sqrt() * f32::from(shade)) as u8);
            Color32::from_rgb(r, g, b)
        } else {
            Color32::from_gray(shade)
        };
        let base = mesh.vertices.len() as u32;
        let uv = [
            pos2(u, v),
            pos2(u + w, v),
            pos2(u + w, v + h),
            pos2(u, v + h),
        ];
        for (pos, uv) in corners.into_iter().zip(uv) {
            mesh.vertices.push(Vertex { pos, uv, color });
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
    };
    if def.render_shape != RenderShape::Cube {
        quad(
            [rect.min, rect.right_top(), rect.max, rect.left_bottom()],
            Face::Top,
            255,
        );
        return;
    }
    let depth = vec2(0., rect.height() * 0.52);
    let left = rect.left_top() + vec2(0., rect.height() * 0.24);
    let right = pos2(rect.right(), left.y);
    let front = rect.center_bottom() - depth;
    quad([rect.center_top(), right, front, left], Face::Top, 255);
    quad([left, front, front + depth, left + depth], Face::North, 222);
    quad(
        [front, right, right + depth, front + depth],
        Face::East,
        178,
    );
}

fn atlas() -> Mesh {
    Mesh::with_texture(egui::TextureId::User(TextureId::ATLAS.0.into()))
}

fn count(paint: &Painter, rect: Rect, stack: Stack) {
    let galley = paint.layout_no_wrap(stack.count.to_string(), FontId::monospace(DETAIL), TEXT);
    let bounds = Align2::RIGHT_BOTTOM.anchor_size(rect.max - vec2(5., 3.), galley.size());
    paint.rect_filled(bounds.expand2(vec2(2., 0.)), 3, INK);
    paint.galley(bounds.min, galley, TEXT);
}

pub(crate) fn carried(paint: &Painter, materials: &Materials, rect: Rect, stack: Stack) {
    paint.rect_filled(
        rect.translate(vec2(0., 3.)),
        6,
        Color32::from_black_alpha(120),
    );
    paint.rect_filled(rect, 6, INK);
    paint.rect_stroke(rect, 6, (2., MINT), StrokeKind::Inside);
    let mut mesh = atlas();
    preview(&mut mesh, materials, stack.block, rect.shrink(6.));
    paint.add(mesh);
    count(paint, rect, stack);
}

pub(crate) struct Grid<'a> {
    pub stacks: &'a [Stack],
    pub selected: usize,
    pub focus: Option<usize>,
    pub source: Option<usize>,
}

impl Grid<'_> {
    pub fn draw(
        &self,
        paint: &Painter,
        materials: &Materials,
        bindings: &Bindings,
        cell: impl Fn(usize) -> Rect,
    ) {
        let mut mesh = atlas();
        for (i, stack) in self.stacks.iter().enumerate() {
            let rect = cell(i);
            let focused = self.focus == Some(i);
            let source = self.source == Some(i);
            let fill = if source || stack.is_empty() && !focused {
                INK
            } else if i == self.selected || focused {
                SELECT
            } else {
                ROW
            };
            paint.rect_filled(rect, 5, fill);
            if focused || i == self.selected {
                let stroke = if focused { (2., TEXT) } else { (2., MINT) };
                paint.rect_stroke(rect, 5, stroke, StrokeKind::Inside);
            }
            if i == self.selected {
                paint.rect_filled(
                    Rect::from_center_size(rect.left_center() + vec2(3., 0.), vec2(4., 16.)),
                    1,
                    MINT,
                );
            }
            if source || stack.is_empty() {
                paint.text(
                    rect.center(),
                    Align2::CENTER_CENTER,
                    if source { "↩" } else { "–" },
                    FontId::proportional(ICON),
                    MUTED,
                );
            } else {
                preview(&mut mesh, materials, stack.block, rect.shrink(7.));
            }
            if focused && !source && self.source.is_some() {
                for p in [
                    rect.left_top(),
                    rect.right_top(),
                    rect.left_bottom(),
                    rect.right_bottom(),
                ] {
                    paint.circle_filled(p + (rect.center() - p).normalized() * 5., 3.5, MINT);
                }
            }
        }
        paint.add(mesh);
        for (i, &stack) in self.stacks.iter().enumerate() {
            let rect = cell(i);
            if i < HOTBAR {
                let (bg, fg) = if i == self.selected {
                    (MINT, INK)
                } else {
                    (INK, MUTED)
                };
                let mut job = egui::text::LayoutJob::simple_singleline(
                    shortcut(bindings, i),
                    FontId::monospace(12.),
                    fg,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 10.);
                let galley = paint.layout_job(job);
                let badge =
                    Rect::from_min_size(rect.min + vec2(2., 2.), galley.size() + vec2(6., 0.));
                paint.rect_filled(badge, 3, bg);
                paint.galley(badge.min + vec2(3., 0.), galley, fg);
            }
            if !stack.is_empty()
                && self.source != Some(i)
                && (stack.count > 1 || self.stacks.len() > HOTBAR)
            {
                count(paint, rect, stack);
            }
        }
    }
}
