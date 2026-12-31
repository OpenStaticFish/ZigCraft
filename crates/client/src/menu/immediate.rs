//! Native Rust menu presentation. Every interaction produces a typed menu
//! action. The page snapshot never holds a filesystem or renderer handle.
use super::{Action, Modal, Page, TABS};
use egui::{
    Align, Align2, Button, Color32 as Color, Context, FontId, Frame, Key, Layout, Margin, Pos2,
    Rect, RichText, ScrollArea, Stroke, TextEdit, Ui, UiBuilder, Vec2, Widget, pos2, vec2,
};

use crate::gui::theme::*;
use zc_rmlui::HOME;

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Primary,
    Secondary,
    Quiet,
    Danger,
    Selected,
}

fn indicator(ui: &Ui, response: &egui::Response, selected: bool) {
    let rect = response.rect;
    let painter = ui.painter();
    if selected {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(4., rect.height())),
            2,
            MINT,
        );
    }
    if !response.enabled() {
        painter.line_segment(
            [rect.left_bottom(), rect.right_top()],
            Stroke::new(1_f32, MUTED),
        );
        return;
    }
    if response.is_pointer_button_down_on() {
        painter.rect_filled(rect, 5, Color::from_black_alpha(45));
        painter.hline(rect.x_range(), rect.top() + 2., Stroke::new(3_f32, INK));
    } else if response.hovered() {
        painter.rect_filled(rect, 5, Color::from_white_alpha(25));
    }
    if response.has_focus() {
        for (width, color) in [(4_f32, INK), (2., TEXT)] {
            painter.rect_stroke(
                rect.expand(2.),
                7,
                Stroke::new(width, color),
                egui::StrokeKind::Middle,
            );
        }
    }
}

fn button(text: impl Into<String>, style: Style, size: Vec2) -> impl Widget {
    let (bg, fg) = match style {
        Style::Primary => (MINT, INK),
        Style::Secondary => (ROW, TEXT),
        Style::Quiet => (Color::TRANSPARENT, MUTED),
        Style::Danger => (Color::from_rgb(63, 46, 46), WARN),
        Style::Selected => (SELECT, MINT),
    };
    let button = Button::new(RichText::new(text.into()).size(BODY).color(fg))
        .min_size(size)
        .fill(bg)
        .stroke(Stroke::NONE)
        .corner_radius(5);
    move |ui: &mut Ui| {
        let padding = ui.spacing().button_padding;
        if size.x <= TARGET {
            ui.spacing_mut().button_padding.x = 6.;
        }
        let response = button.ui(ui);
        ui.spacing_mut().button_padding = padding;
        indicator(ui, &response, style == Style::Selected);
        response
    }
}

fn control(ui: &mut Ui, label: &str, style: Style) -> bool {
    ui.add(button(label, style, vec2(100., TARGET))).clicked()
}

fn detail(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(DETAIL).color(MUTED));
}

fn label(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).size(17.).color(TEXT));
}

pub(crate) fn shade(ui: &Ui, alpha: u8) {
    ui.painter().rect_filled(
        ui.max_rect(),
        0,
        Color::from_rgba_unmultiplied(5, 10, 17, alpha),
    );
}

fn cube(ui: &Ui, center: Pos2, r: f32) {
    let face = |points: [[f32; 2]; 4], color| {
        let points = points.map(|[x, y]| center + vec2(x, y) * r);
        ui.painter().add(egui::Shape::convex_polygon(
            points.to_vec(),
            color,
            Stroke::NONE,
        ));
    };
    face([[-0.88, -0.50], [0., -1.], [0.88, -0.50], [0., 0.]], MINT);
    face(
        [[-0.88, -0.50], [0., 0.], [0., 1.], [-0.88, 0.50]],
        Color::from_rgb(87, 182, 134),
    );
    face(
        [[0., 0.], [0.88, -0.50], [0.88, 0.50], [0., 1.]],
        Color::from_rgb(47, 132, 109),
    );
}

fn home(ui: &mut Ui, actions: &mut Vec<Action>) {
    let screen = ui.max_rect();
    let x = screen.width() * 0.06 + 28.;
    let top = screen.center().y - 226.;
    let panel = Rect::from_min_size(pos2(x - 28., top), vec2(376., 452.));
    ui.painter().rect_filled(panel, 12, PANEL);
    cube(ui, pos2(x + 22., top + 56.), 24.);
    ui.painter().text(
        pos2(x + 60., top + 49.),
        Align2::LEFT_CENTER,
        "Craftination",
        FontId::proportional(40.),
        TEXT,
    );
    ui.painter().text(
        pos2(x + 62., top + 83.),
        Align2::LEFT_CENTER,
        format!("Version {}", env!("CARGO_PKG_VERSION")),
        FontId::proportional(DETAIL),
        MUTED,
    );
    let restore = ui.data_mut(|data| data.remove_temp::<usize>(egui::Id::new("home-origin")));
    let home_id = ui.id().with("home");
    ui.memory_mut(|memory| {
        if restore.is_some() || memory.focused().is_none() {
            memory.request_focus(home_id.with(HOME[restore.unwrap_or_default()].0));
        }
    });
    let mut y = top + 126.;
    for (i, (id, text, action)) in HOME.into_iter().enumerate() {
        let height = if i == 0 { 56. } else { 48. };
        let rect = Rect::from_min_size(pos2(x, y), vec2(320., height));
        y += height + GAP + if i == 3 { 12. } else { 0. };
        let response = ui
            .interact(rect, home_id.with(id), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, text));
        let (bg, fg) = match i {
            0 => (MINT, INK),
            4 => (Color::TRANSPARENT, MUTED),
            _ => (ROW, TEXT),
        };
        let painter = ui.painter();
        painter.rect_filled(rect, 5, bg);
        indicator(ui, &response, false);
        painter.text(
            rect.left_center() + vec2(20., 0.),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(if i == 0 { 20. } else { 18. }),
            fg,
        );
        if i != 4 {
            let center = rect.right_center() - vec2(26., 0.);
            let a = ICON / 4.;
            let stroke = Stroke::new(1.8_f32, fg);
            painter.line_segment([center - vec2(a, a), center], stroke);
            painter.line_segment([center, center + vec2(-a, a)], stroke);
        }
        if response.clicked() {
            actions.push(action);
        }
    }
}

fn panel(ui: &mut Ui, size: Vec2, heading: &str, add: impl FnOnce(&mut Ui)) {
    shade(ui, 150);
    let outer = Rect::from_center_size(
        ui.max_rect().center(),
        size.min(ui.max_rect().size() - vec2(56., 44.)),
    );
    ui.painter().rect_filled(outer, 10, PANEL);
    let inner = outer.shrink2(vec2(30., 24.));
    ui.scope_builder(UiBuilder::new().max_rect(inner).id_salt(heading), |ui| {
        ui.set_clip_rect(inner.expand(4.));
        ui.set_width(inner.width());
        ui.set_height(inner.height());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 15.;
            let (rect, _) = ui.allocate_exact_size(vec2(27., 34.), egui::Sense::hover());
            cube(ui, rect.center(), 14.);
            ui.label(RichText::new(heading).size(27.));
        });
        ui.add_space(8.);
        add(ui);
    });
}

fn body(ui: &mut Ui, id: impl std::hash::Hash, add: impl FnOnce(&mut Ui)) {
    let h = (ui.available_height() - 62.).max(64.);
    ui.allocate_ui(vec2(ui.available_width(), h), |ui| {
        ui.set_height(h);
        ScrollArea::vertical()
            .id_salt(id)
            .max_height(h)
            .auto_shrink([false, false])
            .show(ui, add);
    });
}

fn footer(ui: &mut Ui, actions: &mut Vec<Action>, back: &str, next: Option<(&str, Action)>) {
    ui.add_space(6.);
    ui.horizontal(|ui| {
        if control(ui, back, Style::Secondary) {
            actions.push(if back == "Cancel" {
                Action::Cancel
            } else {
                Action::Back
            });
        }
        if let Some((title, action)) = next {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if control(ui, title, Style::Primary) {
                    actions.push(action);
                }
            });
        }
    });
}

fn option(ui: &mut Ui, title: &str, detail: &str, selected: bool) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 60.), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 5, if selected { SELECT } else { ROW });
        indicator(ui, &response, selected);
        painter.text(
            rect.min + vec2(17., 8.),
            Align2::LEFT_TOP,
            title,
            FontId::proportional(17.),
            if selected { MINT } else { TEXT },
        );
        painter.text(
            rect.min + vec2(17., 33.),
            Align2::LEFT_TOP,
            detail,
            FontId::proportional(14.),
            MUTED,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, title));
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn name_error(value: &str) -> Option<String> {
    super::name(value).err().map(|error| error.to_string())
}

fn line_edit(
    ui: &mut Ui,
    id: &str,
    value: &str,
    hint: &str,
    validate: impl FnOnce(&str) -> Option<String>,
) -> (egui::Response, String) {
    let mut text = value.to_owned();
    let response = ui.add(
        TextEdit::singleline(&mut text)
            .id_salt(id)
            .hint_text(hint)
            .font(FontId::proportional(17.))
            .margin(Margin::symmetric(12, 10))
            .char_limit(64)
            .desired_width(f32::INFINITY),
    );
    indicator(ui, &response, false);
    if let Some(message) = validate(&text) {
        let inner = response.rect.shrink(4.);
        ui.painter()
            .hline(inner.x_range(), inner.bottom(), Stroke::new(3_f32, WARN));
        ui.label(
            RichText::new(format!("Error: {message}"))
                .size(DETAIL)
                .color(WARN),
        );
    }
    (response, text)
}

fn modal(ui: &mut Ui, dialog: &Modal, world: Option<&str>, actions: &mut Vec<Action>) {
    let (heading, confirm) = match dialog {
        Modal::Rename(_) => ("Rename world", "Rename"),
        Modal::Clear => ("Clear world library", "Delete all worlds"),
        Modal::Delete => ("Delete world", "Delete"),
        Modal::Error(_) => ("World library error", "OK"),
    };
    panel(ui, vec2(510., 270.), heading, |ui| {
        match dialog {
            Modal::Rename(text) => {
                let (resp, name) = line_edit(ui, "rename", text, "World name", name_error);
                if resp.changed() {
                    actions.push(Action::RenameText(name));
                }
            }
            Modal::Delete => label(
                ui,
                format!(
                    "Permanently delete “{}” and all its saved blocks?",
                    world.unwrap_or_default()
                ),
            ),
            Modal::Clear => label(
                ui,
                "Permanently remove every world listed in this library? This cannot be undone.",
            ),
            Modal::Error(message) => {
                ui.colored_label(WARN, format!("Error: {message}"));
            }
        }
        ui.with_layout(Layout::bottom_up(Align::RIGHT), |ui| {
            ui.horizontal(|ui| {
                let destructive = matches!(dialog, Modal::Clear | Modal::Delete);
                let error = matches!(dialog, Modal::Error(_));
                if control(
                    ui,
                    confirm,
                    if destructive {
                        Style::Danger
                    } else {
                        Style::Primary
                    },
                ) {
                    actions.push(if error {
                        Action::Cancel
                    } else {
                        Action::Confirm
                    });
                }
                if !error && control(ui, "Cancel", Style::Secondary) {
                    actions.push(Action::Cancel);
                }
            });
        });
    });
}

fn settings(ui: &mut Ui, tab: usize, rows: &[zc_rmlui::Setting], actions: &mut Vec<Action>) {
    panel(ui, vec2(890., 720.), "Settings", |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let w = (ui.available_width() - 30.) / 6.;
            for (i, name) in TABS.iter().enumerate() {
                let style = if i == tab {
                    Style::Selected
                } else {
                    Style::Secondary
                };
                if ui.add(button(*name, style, vec2(w, 38.))).clicked() {
                    actions.push(Action::Tab(i));
                }
            }
        });
        body(ui, ("settings", tab), |ui| {
            for (index, row) in rows.iter().enumerate() {
                ui.push_id(index, |ui| {
                    let (rect, _) = ui
                        .allocate_exact_size(vec2(ui.available_width(), 61.), egui::Sense::hover());
                    if !ui.is_rect_visible(rect) {
                        return;
                    }
                    let painter = ui.painter_at(rect);
                    if index % 2 == 0 {
                        painter.rect_filled(rect, 4, Color::from_rgb(29, 42, 51));
                    }
                    painter.text(
                        rect.min + vec2(12., 8.),
                        Align2::LEFT_TOP,
                        &row.title,
                        FontId::proportional(16.),
                        TEXT,
                    );
                    painter.text(
                        rect.min + vec2(12., 33.),
                        Align2::LEFT_TOP,
                        &row.detail,
                        FontId::proportional(13.),
                        MUTED,
                    );
                    let right = rect.right_center() - vec2(26., 0.);
                    let value = Rect::from_center_size(right - vec2(103., 0.), vec2(149., 38.));
                    if row.toggle {
                        let active = row.value == "On";
                        let at = Rect::from_center_size(right - vec2(28., 0.), vec2(88., 36.));
                        if ui
                            .put(
                                at,
                                button(
                                    row.value.as_str(),
                                    if active {
                                        Style::Selected
                                    } else {
                                        Style::Secondary
                                    },
                                    at.size(),
                                ),
                            )
                            .clicked()
                        {
                            actions.push(Action::Adjust(index, 1));
                        }
                    } else {
                        for (dir, x, symbol) in [(-1, -206., "−"), (1, 0., "+")] {
                            let at = Rect::from_center_size(right + vec2(x, 0.), vec2(40., 38.));
                            if ui
                                .put(at, button(symbol, Style::Secondary, at.size()))
                                .clicked()
                            {
                                actions.push(Action::Adjust(index, dir));
                            }
                        }
                        painter.with_clip_rect(value).text(
                            value.center(),
                            Align2::CENTER_CENTER,
                            &row.value,
                            FontId::proportional(15.),
                            MINT,
                        );
                    }
                });
            }
        });
        footer(ui, actions, "Cancel", Some(("Apply", Action::Apply)));
    });
}

fn contents(ui: &mut Ui, page: &Page, actions: &mut Vec<Action>) {
    use Action as A;
    if ui.input(|i| i.key_pressed(Key::Escape)) {
        actions.extend(page.escape());
        return;
    }
    match page {
        Page::Home => home(ui, actions),
        Page::Paused => panel(ui, vec2(390., 337.), "Paused", |ui| {
            for (title, style, action) in [
                ("Resume", Style::Primary, A::Resume),
                ("Settings", Style::Secondary, A::Settings),
                ("Save and quit to title", Style::Secondary, A::QuitToTitle),
            ] {
                if ui
                    .add(button(title, style, vec2(ui.available_width(), 46.)))
                    .clicked()
                {
                    actions.push(action);
                }
            }
            ui.add_space(4.);
            detail(ui, "Use Back to resume");
        }),
        Page::Settings { tab, rows } => settings(ui, *tab, rows, actions),
        Page::Library {
            worlds,
            selected,
            modal: Some(dialog),
        } => {
            modal(
                ui,
                dialog,
                selected
                    .and_then(|index| worlds.get(index))
                    .map(|w| w.name.as_str()),
                actions,
            );
        }
        Page::Library {
            worlds,
            selected,
            modal: None,
        } => panel(ui, vec2(815., 626.), "World library", |ui| {
            ui.horizontal(|ui| {
                if control(ui, "New world", Style::Primary) {
                    actions.push(A::NewWorld);
                }
                if selected.is_some() {
                    if control(ui, "Rename", Style::Secondary) {
                        actions.push(A::Rename);
                    }
                    if control(ui, "Delete", Style::Danger) {
                        actions.push(A::Delete);
                    }
                }
                if !worlds.is_empty() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if control(ui, "Clear worlds", Style::Quiet) {
                            actions.push(A::ClearWorlds);
                        }
                    });
                }
            });
            body(ui, "worlds", |ui| {
                if worlds.is_empty() {
                    ui.add_space(70.);
                    ui.vertical_centered(|ui| {
                        label(ui, "Your library is empty");
                        detail(ui, "Choose New world to start building.");
                    });
                }
                for (i, world) in worlds.iter().enumerate() {
                    let sub = format!(
                        "{}    /    Seed {}    /    {}",
                        world.terrain, world.seed, world.last_played
                    );
                    let click = option(ui, &world.name, &sub, Some(i) == *selected);
                    if click.clicked() {
                        actions.push(A::Select(i));
                    }
                    if click.double_clicked() {
                        actions.push(A::PlayWorld);
                    }
                }
            });
            footer(
                ui,
                actions,
                "Back",
                selected.map(|_| ("Play world", A::PlayWorld)),
            );
        }),
        Page::Create {
            step,
            name,
            seed,
            terrains,
            selected,
        } => {
            let heading = ["Name your world", "Choose terrain", "Review world"][*step];
            panel(ui, vec2(705., 550.), heading, |ui| {
                detail(ui, format!("Step {} of 3", step + 1));
                body(ui, ("create", step), |ui| match step {
                    0 => {
                        label(ui, "World name");
                        let (resp, name) =
                            line_edit(ui, "new-name", name, "World name", name_error);
                        if resp.changed() {
                            actions.push(A::Name(name));
                        }
                        ui.add_space(10.);
                        label(ui, "Seed");
                        let (resp, seed) = line_edit(
                            ui,
                            "new-seed",
                            seed,
                            "Leave blank for a random seed",
                            |_| None,
                        );
                        if resp.changed() {
                            actions.push(A::Seed(seed));
                        }
                        ui.horizontal(|ui| {
                            if control(ui, "Random seed", Style::Secondary) {
                                actions.push(A::RandomSeed);
                            }
                            detail(ui, "Enter a number or a word to reproduce terrain.");
                        });
                    }
                    1 => {
                        for (i, terrain) in terrains.iter().enumerate() {
                            if option(ui, &terrain.title, &terrain.detail, i == *selected).clicked()
                            {
                                actions.push(A::Select(i));
                            }
                        }
                    }
                    _ => {
                        let terrain = &terrains[*selected];
                        for (key, value) in [
                            ("World name", name),
                            ("Terrain", &terrain.title),
                            ("Seed", seed),
                        ] {
                            detail(ui, key);
                            label(ui, value);
                            ui.add_space(6.);
                        }
                    }
                });
                footer(
                    ui,
                    actions,
                    "Back",
                    Some((
                        if *step == 2 {
                            "Create and play"
                        } else {
                            "Continue"
                        },
                        A::Continue,
                    )),
                );
            });
        }
        Page::Environment {
            status,
            rows,
            selected,
        }
        | Page::ResourcePacks {
            status,
            rows,
            selected,
        } => {
            let packs = matches!(page, Page::ResourcePacks { .. });
            panel(
                ui,
                vec2(740., 588.),
                if packs {
                    "Resource packs"
                } else {
                    "Sky & lighting"
                },
                |ui| {
                    detail(ui, status);
                    body(ui, ("assets", packs), |ui| {
                        for (i, row) in rows.iter().enumerate() {
                            if option(ui, &row.title, &row.detail, Some(i) == *selected).clicked()
                                && Some(i) != *selected
                            {
                                actions.push(A::Select(i));
                            }
                        }
                        if rows.is_empty() {
                            label(ui, "No assets found");
                        }
                    });
                    footer(ui, actions, "Back", None);
                },
            );
        }
    }
}

pub fn draw(ctx: &Context, page: &Page, actions: &mut Vec<Action>) {
    // Egui may do multiple layout passes. Keep only the last pass's actions.
    actions.clear();
    if !matches!(page, Page::Home) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::new("home-origin"), page.home_origin()));
    }
    egui::CentralPanel::default()
        .frame(Frame::NONE)
        .show(ctx, |ui| contents(ui, page, actions));
    // Give focused widgets first refusal. Field changes precede a submit
    // from the same input frame, as in the native document front end.
    if ctx.input(|i| i.key_pressed(Key::Enter) && !i.key_pressed(Key::Escape))
        && actions.iter().all(|action| {
            matches!(
                action,
                Action::Name(_) | Action::Seed(_) | Action::RenameText(_)
            )
        })
        && (ctx.memory(|m| m.focused().is_none())
            || ctx.wants_keyboard_input()
                && matches!(
                    page,
                    Page::Create { step: 0, .. }
                        | Page::Library {
                            modal: Some(Modal::Rename(_)),
                            ..
                        }
                ))
    {
        actions.extend(page.enter());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_then_enter_restores_settings_after_return() {
        let ctx = Context::default();
        let frame = |page: &Page, key: Option<Key>| {
            let mut actions = vec![];
            let mut input = egui::RawInput::default();
            if let Some(key) = key {
                for pressed in [true, false] {
                    input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Default::default(),
                    });
                }
            }
            let _ = ctx.run(input, |ctx| draw(ctx, page, &mut actions));
            actions
        };
        frame(&Page::Home, None);
        frame(&Page::Home, Some(Key::Tab));
        assert_eq!(frame(&Page::Home, Some(Key::Enter)), [Action::Settings]);
        frame(
            &Page::Settings {
                tab: 0,
                rows: vec![],
            },
            None,
        );
        frame(&Page::Home, None);
        assert_eq!(frame(&Page::Home, Some(Key::Enter)), [Action::Settings]);
    }

    #[test]
    fn selected_row_and_focused_field_have_independent_markers() {
        let ctx = Context::default();
        let run = || {
            ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    option(ui, "Overworld", "Terrain", true);
                    line_edit(ui, "name", "", "Name", name_error)
                        .0
                        .request_focus();
                    ui.add_enabled(false, button("Delete", Style::Danger, vec2(100., TARGET)));
                });
            })
        };
        let _ = run();
        let output = run();
        assert!(output.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Rect(r) if r.fill == MINT && r.rect.width() == 4.)
        ));
        assert!(output.shapes.iter().any(
            |s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke == Stroke::new(2_f32, TEXT))
        ));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment {stroke, ..} if *stroke == Stroke::new(3_f32, WARN))));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == "Error: Enter a world name")));
        assert!(output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::LineSegment {points, ..} if points[0].x < points[1].x && points[0].y > points[1].y)));
    }

    #[test]
    fn click_play_at_multiple_resolutions() {
        let ctx = Context::default();
        let mut actions = Vec::new();
        for [w, h] in [[760., 490.], [1280., 720.], [1920., 1080.], [3440., 1440.]] {
            let pos = pos2(w * 0.06 + 188., h / 2. - 72.);
            for pressed in [None, Some(true), Some(false)] {
                let mut events = vec![egui::Event::PointerMoved(pos)];
                if let Some(pressed) = pressed {
                    events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    });
                }
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| draw(ctx, &Page::Home, &mut actions));
            }
            assert_eq!(actions, [Action::Play]);
        }
    }
}
