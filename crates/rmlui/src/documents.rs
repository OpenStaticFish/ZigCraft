//! Keep markup generation independent of the native runtime. Only trusted
//! template fragments and integer row identities become markup. User labels,
//! seeds, pack metadata, and diagnostics always cross the escaping boundary.
use crate::{Action, Modal, Page, Row, Setting, WorldRow};
use std::fmt::Write;

pub(super) const TABS: [&str; 6] = [
    "tab-display",
    "tab-camera",
    "tab-world",
    "tab-rendering",
    "tab-audio",
    "tab-controls",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Update {
    Inner(&'static str, String),
    Value(&'static str, String),
    Class(&'static str, &'static str, bool),
    Disabled(&'static str, bool),
}

use Update::*;

#[derive(Default, Debug)]
pub(super) struct Layout {
    pub updates: Vec<Update>,
    pub focus: Option<&'static str>,
}

fn escaped(text: &str) -> String {
    let mut html = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\'' => html.push_str("&#39;"),
            '\0' => html.push('\u{fffd}'),
            _ => html.push(c),
        }
    }
    html
}

fn row(html: &mut String, i: usize, selected: bool, title: &str, detail: &str) {
    let class = if selected { "row selected" } else { "row" };
    write!(
        html,
        r#"<button id="select-{i}" class="{class}"><strong>{}</strong><span>{}</span></button>"#,
        escaped(title),
        escaped(detail)
    )
    .unwrap();
}

fn rows(list: &[Row], selected: Option<usize>) -> String {
    if list.is_empty() {
        return r#"<div class="empty">No options available.</div>"#.into();
    }
    let mut html = String::new();
    for (i, item) in list.iter().enumerate() {
        row(&mut html, i, selected == Some(i), &item.title, &item.detail);
    }
    html
}

fn settings(rows: &[Setting]) -> String {
    let mut html = String::new();
    for (i, item) in rows.iter().enumerate() {
        write!(html,
            r#"<div class="setting-row"><div class="setting-copy"><strong>{}</strong><span>{}</span></div><div class="setting-control">"#,
            escaped(&item.title), escaped(&item.detail)).unwrap();
        let value = escaped(&item.value);
        if item.toggle {
            write!(
                html,
                r#"<button class="retain-focus" id="next-{i}">{value}</button>"#
            )
            .unwrap();
        } else {
            write!(html,
                r#"<button class="retain-focus" id="prev-{i}">-</button><span class="setting-value">{value}</span><button class="retain-focus" id="next-{i}">+</button>"#).unwrap();
        }
        html.push_str("</div></div>");
    }
    html
}

fn details(selected: Option<&WorldRow>) -> String {
    let Some(world) = selected else {
        return r#"<div class="empty">Select a world to see its details.</div>"#.into();
    };
    format!(
        r#"<h2>{}</h2>
        <span class="detail-label">TERRAIN</span><span class="detail-value">{}</span>
        <span class="detail-label">SEED</span><span class="detail-value">{}</span>
        <span class="detail-label">LAST PLAYED</span><span class="detail-value">{}</span>
        <div class="detail-actions">
            <button id="detail-play" class="primary">PLAY WORLD</button>
            <div class="action-pair"><button id="detail-rename">RENAME</button>
            <button id="detail-delete" class="danger">DELETE</button></div>
        </div>"#,
        escaped(&world.name),
        escaped(&world.terrain),
        world.seed,
        escaped(&world.last_played)
    )
}

impl Layout {
    fn name_field(&mut self, id: &'static str, name: &str) {
        let error = crate::world_name(name).err();
        self.updates.extend([
            Value(id, name.to_owned()),
            Class(id, "error", error.is_some()),
            Inner(
                "name-error",
                error.map_or_else(String::new, |message| {
                    format!("Error: {}", escaped(message))
                }),
            ),
        ]);
    }

    fn library(&mut self, worlds: &[WorldRow], selected: Option<usize>, modal: Option<&Modal>) {
        let mut list = String::new();
        for (i, world) in worlds.iter().enumerate() {
            row(
                &mut list,
                i,
                selected == Some(i),
                &world.name,
                &format!("{} · {}", world.terrain, world.last_played),
            );
        }
        if worlds.is_empty() {
            list.push_str(
                r#"<div class="empty">No saved worlds yet.<br/>Create a world to begin.</div>"#,
            );
        }
        let selected = selected.and_then(|i| worlds.get(i));
        let n = worlds.len();
        self.updates.extend([
            Inner(
                "world-count",
                if n == 1 {
                    "1 WORLD".to_owned()
                } else {
                    format!("{n} WORLDS")
                },
            ),
            Inner("world-list", list),
            Inner("world-detail", details(selected)),
            Disabled("clear-worlds", worlds.is_empty()),
            Class("library-page", "covered", modal.is_some()),
            Class("modal-layer", "visible", modal.is_some()),
        ]);
        let Some(modal) = modal else {
            return;
        };
        let (title, text, submit) = match modal {
            Modal::Rename(_) => (
                "Rename world",
                "Choose a new name for this world.",
                "RENAME",
            ),
            Modal::Delete => (
                "Delete world?",
                "This permanently deletes the selected world and its saves.",
                "DELETE",
            ),
            Modal::Clear => (
                "Delete all worlds?",
                "This permanently deletes all worlds in this library.",
                "DELETE ALL",
            ),
            Modal::Error(message) => ("World library error", message.as_str(), "CLOSE"),
        };
        let body = match modal {
            Modal::Rename(_) => r#"<label for="rename-input">NEW NAME</label><input id="rename-input" type="text" maxlength="64" /><div id="name-error" class="field-error"></div>"#.into(),
            Modal::Delete => selected.map_or_else(String::new, |world| format!("<p>{}</p>", escaped(&world.name))),
            _ => String::new(),
        };
        self.updates.extend([
            Inner("modal-title", title.into()),
            Class("modal-title", "error", matches!(modal, Modal::Error(_))),
            Inner("modal-copy", escaped(text)),
            Inner("modal-body", body),
            Inner("modal-confirm", submit.into()),
            Class("modal-cancel", "hidden", matches!(modal, Modal::Error(_))),
            Class(
                "modal-confirm",
                "danger",
                matches!(modal, Modal::Delete | Modal::Clear),
            ),
        ]);
        if let Modal::Rename(name) = modal {
            self.name_field("rename-input", name);
            self.focus = Some("rename-input");
        } else if matches!(modal, Modal::Error(_)) {
            self.focus = Some("modal-confirm");
        } else {
            self.focus = Some("modal-cancel");
        }
    }

    fn create(&mut self, step: usize, name: &str, seed: &str, terrains: &[Row], selected: usize) {
        let step = step.min(2);
        for (i, (panel, button)) in [
            ("details-page", "step-details"),
            ("terrain-page", "step-terrain"),
            ("review-page", "step-review"),
        ]
        .into_iter()
        .enumerate()
        {
            self.updates.extend([
                Class(panel, "active", step == i),
                Class(button, "active", step == i),
                Class(button, "complete", step > i),
            ]);
        }
        let subtitle = [
            "Name the world and choose how its seed is generated.",
            "Choose a terrain generator for this world.",
            "Review your choices before creating the world.",
        ][step];
        let mut review = String::new();
        for (label, value) in [
            ("WORLD NAME", name),
            ("SEED", if seed.is_empty() { "Random" } else { seed }),
            (
                "TERRAIN",
                terrains
                    .get(selected)
                    .map_or("Unavailable", |t| t.title.as_str()),
            ),
        ] {
            write!(
                review,
                r#"<div class="summary-item"><strong>{label}</strong><span>{}</span></div>"#,
                escaped(value)
            )
            .unwrap();
        }
        self.updates.extend([
            Inner("wizard-subtitle", subtitle.into()),
            Inner(
                "wizard-back",
                if step == 0 { "CANCEL" } else { "BACK" }.into(),
            ),
            Inner(
                "wizard-continue",
                if step == 2 {
                    "CREATE WORLD"
                } else {
                    "CONTINUE"
                }
                .into(),
            ),
            Value("world-seed", seed.to_owned()),
            Inner("terrain-rows", rows(terrains, Some(selected))),
            Inner("review-summary", review),
        ]);
        self.name_field("world-name", name);
        if step == 0 {
            self.focus = Some("world-name");
        }
    }
}

impl Page {
    pub(super) fn document(&self) -> &'static str {
        match self {
            Self::Home => "home.rml",
            Self::Paused => "paused.rml",
            Self::Create { .. } => "create_world.rml",
            Self::Library { .. } => "world_library.rml",
            Self::ResourcePacks { .. } => "resource_packs.rml",
            Self::Environment { .. } => "environment.rml",
            Self::Settings { .. } => "settings.rml",
        }
    }

    pub(super) fn layout(&self) -> Layout {
        let mut view = Layout::default();
        match self {
            Self::Home => view.updates.push(Inner(
                "version",
                format!("Version {}", env!("CARGO_PKG_VERSION")),
            )),
            Self::Paused => {}
            Self::Library {
                worlds,
                selected,
                modal,
            } => view.library(worlds, *selected, modal.as_ref()),
            Self::Create {
                step,
                name,
                seed,
                terrains,
                selected,
            } => view.create(*step, name, seed, terrains, *selected),
            Self::Settings { tab, rows } => {
                view.updates.push(Inner("settings-list", settings(rows)));
                for (i, id) in TABS.iter().enumerate() {
                    view.updates.push(Class(id, "active", *tab == i));
                }
            }
            Self::ResourcePacks {
                status,
                rows: list,
                selected,
            }
            | Self::Environment {
                status,
                rows: list,
                selected,
            } => {
                let id = if matches!(self, Self::Environment { .. }) {
                    "environment-list"
                } else {
                    "pack-list"
                };
                view.updates.extend([
                    Inner("status", escaped(status)),
                    Inner(id, rows(list, *selected)),
                ]);
            }
        }
        view
    }

    #[cfg(feature = "native")]
    pub(super) fn confirm_row(&self, index: usize, pending: &[Action]) -> Action {
        let (selected, submit) = match self {
            Self::Library {
                selected,
                modal: None,
                ..
            } => (*selected, Action::PlayWorld),
            Self::Create {
                step: 1, selected, ..
            } => (Some(*selected), Action::Continue),
            _ => return Action::Select(index),
        };
        let latest = pending.iter().rev().find_map(|action| match action {
            Action::Select(i) => Some(*i),
            _ => None,
        });
        if latest.or(selected) == Some(index) {
            submit
        } else {
            Action::Select(index)
        }
    }

    pub(super) fn click(&self, id: &str) -> Option<Action> {
        use Action::*;
        let index = |prefix: &str, len: usize| {
            id.strip_prefix(prefix)?
                .parse::<usize>()
                .ok()
                .filter(|&i| i < len)
        };
        Some(match self {
            Self::Home => {
                return crate::HOME
                    .into_iter()
                    .find(|item| item.0 == id)
                    .map(|item| item.2);
            }
            Self::Paused => match id {
                "resume" => Resume,
                "quit-to-title" => QuitToTitle,
                "settings" => Settings,
                _ => return None,
            },
            Self::Library {
                modal: Some(modal), ..
            } => match id {
                "modal-confirm" if matches!(modal, Modal::Error(_)) => Cancel,
                "modal-confirm" => Confirm,
                "modal-cancel" => Cancel,
                _ => return None,
            },
            Self::Library {
                worlds, selected, ..
            } => match id {
                "new-world" => NewWorld,
                "clear-worlds" if !worlds.is_empty() => ClearWorlds,
                "library-back" => Back,
                "detail-play" if selected.is_some_and(|i| i < worlds.len()) => PlayWorld,
                "detail-rename" if selected.is_some_and(|i| i < worlds.len()) => Rename,
                "detail-delete" if selected.is_some_and(|i| i < worlds.len()) => Delete,
                _ => Select(index("select-", worlds.len())?),
            },
            Self::Create { terrains, step, .. } => match id {
                "wizard-back" => Back,
                "wizard-continue" => Continue,
                "random-seed" if *step == 0 => RandomSeed,
                _ if *step == 1 => Select(index("select-", terrains.len())?),
                _ => return None,
            },
            Self::Settings { rows, .. } => match id {
                "apply" => Apply,
                "cancel" => Cancel,
                _ => {
                    if let Some(i) = TABS.iter().position(|&tab| tab == id) {
                        Tab(i)
                    } else if let Some(i) = index("next-", rows.len()) {
                        Adjust(i, 1)
                    } else {
                        Adjust(index("prev-", rows.len())?, -1)
                    }
                }
            },
            Self::Environment { rows, .. } | Self::ResourcePacks { rows, .. } => match id {
                "back" => Back,
                _ => Select(index("select-", rows.len())?),
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_are_not_markup_and_modal_focus_blocks_underlying_actions() {
        let page = Page::Library {
            worlds: vec![WorldRow {
                name: "<button id=\"exit\">&".into(),
                terrain: "Custom".into(),
                seed: u64::MAX,
                last_played: "now".into(),
            }],
            selected: Some(0),
            modal: Some(Modal::Rename("abc".into())),
        };
        assert_eq!(page.document(), "world_library.rml");
        let layout = page.layout();
        assert_eq!(layout.focus, Some("rename-input"));
        assert!(layout.updates.iter().any(|u| matches!(u, Inner("world-detail", markup) if markup.contains("&lt;button id=&quot;exit&quot;&gt;&amp;"))));
        assert_eq!(page.click("detail-delete"), None);
        assert_eq!(page.click("select-0"), None);
        assert_eq!(page.click("modal-confirm"), Some(Action::Confirm));
        assert_eq!(page.escape(), Some(Action::Cancel));
        assert_eq!(page.enter(), Some(Action::Confirm));
    }

    #[test]
    fn selection_and_setting_actions_stay_within_their_page() {
        let page = Page::Settings {
            tab: 5,
            rows: vec![Setting {
                title: "Jump".into(),
                detail: "Choose a key".into(),
                value: "Space".into(),
                toggle: false,
            }],
        };
        assert_eq!(page.click("next-0"), Some(Action::Adjust(0, 1)));
        assert_eq!(page.click("prev-0"), Some(Action::Adjust(0, -1)));
        assert_eq!(page.click("next-1"), None);
        assert_eq!(page.click("tab-controls"), Some(Action::Tab(5)));
        assert_eq!(page.click("tab-audio"), Some(Action::Tab(4)));
        assert_eq!(page.click("apply"), Some(Action::Apply));
        assert_eq!(page.click("cancel"), Some(Action::Cancel));
        assert_eq!(page.click("exit"), None);
        assert!(page.layout().updates.iter().any(
            |u| matches!(u, Inner("settings-list", markup) if markup.contains("Choose a key") && markup.contains("prev-0") && markup.contains("next-0"))
        ));
    }
}
