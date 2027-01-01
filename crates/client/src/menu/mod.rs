//! Menu flow is independent of the renderer. Both front ends receive the same
//! snapshot and can only mutate state through actions accepted on that page.
mod immediate;
mod preferences;

use crate::{Paths, Presets, Settings, bindings::Bindings};
use anyhow::{Context, Result};
pub use immediate::draw;
pub use preferences::{Preferences, TABS};
use std::time::{SystemTime, UNIX_EPOCH};
use zc_assets::Assets;
use zc_platform::{ButtonId, InputEvent, InputFrame, PadButton};
pub use zc_rmlui::{Action, Modal, Page, Row, WorldRow};
use zc_voxel::GeneratorId;
use zc_world::WorldConfig;
use zc_world_store::{Catalog, Entry};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    #[default]
    Home,
    Library,
    Create,
    Settings,
    ResourcePacks,
    Environment,
    Playing,
    Paused,
    Inventory,
    Map,
}

impl Screen {
    pub fn in_world(self) -> bool {
        matches!(self, Self::Playing | Self::Inventory | Self::Map)
    }
}

#[derive(Debug)]
pub enum Transition {
    None,
    Forward,
    Back,
    Open(OpenRequest),
    Title,
    Apply,
    Exit,
}

#[derive(Debug)]
pub struct OpenRequest {
    pub config: WorldConfig,
    create_in: Option<Catalog>,
}

impl From<WorldConfig> for OpenRequest {
    fn from(config: WorldConfig) -> Self {
        Self {
            config,
            create_in: None,
        }
    }
}

impl OpenRequest {
    fn existing(entry: Entry) -> Self {
        WorldConfig {
            seed: entry.level.seed,
            generator: entry.level.generator,
            name: entry.level.name,
            save_dir: Some(entry.dir),
            ..Default::default()
        }
        .into()
    }

    pub fn open(self, settings: &Settings, tiles: zc_meshing::Tiles) -> Result<crate::Play> {
        let mut play = crate::Play::open(self.config, settings, tiles, None)?;
        if let Some(catalog) = self.create_in {
            play.world.publish_start(
                zc_world::NewSave::Library(&catalog),
                play.game.player.position.to_array(),
            )?;
        }
        Ok(play)
    }
}

pub struct Menu {
    pub screen: Screen,
    pub bindings: Bindings,
    pub draft: Preferences,
    active: Preferences,
    feedback: Option<(&'static str, f64)>,
    parent: Screen,
    catalog: Catalog,
    worlds: Vec<Entry>,
    selected: Option<usize>,
    modal: Option<Modal>,
    form: Creation,
    choices: Vec<String>,
    presets: Presets,
    assets: Assets,
}

#[derive(Default)]
struct Creation {
    step: usize,
    name: String,
    seed: String,
    generator: GeneratorId,
}

fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

// Legacy saves use Unix seconds. Keep subsecond precision for current
// saves without changing the original metadata on disk.
fn played_millis(timestamp: i64) -> u64 {
    let timestamp = timestamp.max(0) as u64;
    if timestamp > 100_000_000_000 {
        timestamp
    } else {
        timestamp * 1000
    }
}

fn played(timestamp: i64) -> String {
    let millis = played_millis(timestamp);
    if millis == 0 {
        return "Unknown".into();
    }
    let age = now().as_secs().saturating_sub(millis / 1000);
    match age {
        ..60 => "Just now".into(),
        60..3600 => format!("{} min ago", age / 60),
        3600..86400 => format!("{} h ago", age / 3600),
        86400..172800 => "Yesterday".into(),
        _ => format!("{} days ago", age / 86400),
    }
}
fn random_seed() -> String {
    // SplitMix finalization decorrelates generators created on adjacent ticks.
    let mut x = now().as_nanos() as u64;
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    (x ^ (x >> 31)).to_string()
}
fn name(text: &str) -> Result<&str> {
    zc_rmlui::world_name(text).map_err(anyhow::Error::msg)
}

fn terrain(id: GeneratorId) -> Row {
    let detail = match id {
        GeneratorId::Overworld => "Forests, rivers, caves and mountain ranges",
        GeneratorId::Flat => "An open building surface with a level horizon",
        GeneratorId::ShadowTest => "A small scene for exploring light and shadow",
        GeneratorId::OverworldV2 => "Varied climate zones and expansive terrain",
        GeneratorId::Continents => "Large islands, mountain lakes and deep oceans",
    };
    Row {
        title: id.name().into(),
        detail: detail.into(),
    }
}

impl Menu {
    pub fn new(
        assets: &Assets,
        paths: &Paths,
        presets: &Presets,
        settings: &Settings,
        bindings: Bindings,
        direct: bool,
    ) -> Self {
        Self {
            screen: if direct {
                Screen::Playing
            } else {
                Screen::Home
            },
            draft: Preferences::new(settings, &bindings),
            active: Preferences::new(settings, &bindings),
            feedback: None,
            bindings,
            parent: Screen::Home,
            catalog: Catalog::new(&paths.saves),
            worlds: Vec::new(),
            selected: None,
            modal: None,
            form: Creation::default(),
            choices: vec![],
            presets: presets.clone(),
            assets: assets.clone(),
        }
    }

    fn library(&mut self) -> Result<()> {
        self.screen = Screen::Library;
        self.modal = None;
        let previous = self
            .selected
            .and_then(|i| self.worlds.get(i))
            .map(|w| w.dir.clone());
        self.worlds.clear();
        self.selected = None;
        self.worlds = self.catalog.scan()?;
        self.worlds
            .sort_by_key(|entry| std::cmp::Reverse(played_millis(entry.level.last_played)));
        self.selected = self
            .worlds
            .iter()
            .position(|w| Some(&w.dir) == previous.as_ref())
            .or_else(|| (!self.worlds.is_empty()).then_some(0));
        Ok(())
    }

    fn selection(&self) -> Result<&Entry> {
        self.selected
            .and_then(|i| self.worlds.get(i))
            .context("Select a world first")
    }

    pub(crate) fn route_input(&mut self, frame: &mut InputFrame, editing: bool) {
        self.bindings.route_menu(frame, editing);
        if self.screen != Screen::Library || self.modal.is_some() || self.worlds.is_empty() {
            return;
        }
        let len = self.worlds.len();
        // Up/Down browse saves. Keep horizontal traversal on the same focus
        // path as Tab/Shift+Tab, including the detail pane and footer.
        frame.events.retain_mut(|event| {
            let InputEvent::Button {
                button,
                down,
                modifiers,
                ..
            } = event
            else {
                return true;
            };
            let direction = match button {
                ButtonId::Pad(PadButton::Left | PadButton::Right) => {
                    modifiers.shift = *button == ButtonId::Pad(PadButton::Left);
                    *button = ButtonId::Key(9);
                    return true;
                }
                ButtonId::Key(0x40000052) | ButtonId::Pad(PadButton::Up) => len - 1,
                ButtonId::Key(0x40000051) | ButtonId::Pad(PadButton::Down) => 1,
                _ => return true,
            };
            if *down {
                self.selected = Some((self.selected.unwrap_or_default() + direction) % len);
            }
            false
        });
    }

    pub fn page(&mut self) -> Result<Option<Page>> {
        Ok(Some(match self.screen {
            Screen::Home => Page::Home,
            Screen::Paused => Page::Paused,
            Screen::Library => Page::Library {
                worlds: self
                    .worlds
                    .iter()
                    .map(|w| WorldRow {
                        name: w.level.name.clone(),
                        terrain: w.level.generator.name().into(),
                        seed: w.level.seed,
                        last_played: played(w.level.last_played),
                    })
                    .collect(),
                selected: self.selected,
                modal: self.modal.clone(),
            },
            Screen::Create => Page::Create {
                step: self.form.step,
                name: self.form.name.clone(),
                seed: self.form.seed.clone(),
                terrains: GeneratorId::ALL.into_iter().map(terrain).collect(),
                selected: self.form.generator.index(),
            },
            Screen::Settings => {
                let dirty = self.changed();
                let mut rows = self.draft.rows(&self.presets, None)?;
                if dirty {
                    self.active.tab = self.draft.tab;
                    for (i, (row, original)) in rows
                        .iter_mut()
                        .zip(self.active.rows(&self.presets, None)?)
                        .enumerate()
                    {
                        let recording = self.draft.tab == 5
                            && self.draft.capture.is_some_and(|(action, _)| {
                                crate::bindings::Action::ALL.get(i) == Some(&action)
                            });
                        if row.value != original.value && !recording {
                            row.active = Some(original.value);
                        }
                    }
                }
                Page::Settings {
                    tab: self.draft.tab,
                    rows,
                    dirty,
                }
            }
            Screen::ResourcePacks | Screen::Environment => {
                let packs = self.screen == Screen::ResourcePacks;
                let active = if packs {
                    &self.draft.settings.texture_pack
                } else {
                    &self.draft.settings.environment_map
                };
                let selected = self.choices.iter().position(|s| s == active);
                let status = format!("Active: {active}");
                let rows = self
                    .choices
                    .iter()
                    .map(|s| Row {
                        title: s.clone(),
                        detail: if packs {
                            "Block textures and material maps"
                        } else if s == "default" {
                            "Neutral environment"
                        } else {
                            "High dynamic range environment"
                        }
                        .into(),
                    })
                    .collect();
                if packs {
                    Page::ResourcePacks {
                        status,
                        rows,
                        selected,
                    }
                } else {
                    Page::Environment {
                        status,
                        rows,
                        selected,
                    }
                }
            }
            _ => return Ok(None),
        }))
    }

    /// A failed load or catalog mutation returns to a usable menu. The selected
    /// directory never comes from a text input or a pending row index.
    pub fn library_error(&mut self, error: &anyhow::Error) {
        let _ = self.library();
        self.modal = Some(Modal::Error(format!("{error:#}")));
    }

    pub fn applied(&mut self) {
        self.bindings.clone_from(&self.draft.bindings);
        if self.screen == Screen::Settings {
            if self.changed() {
                self.feedback = Some(("Settings applied", 2.5));
            }
            self.screen = self.parent;
        }
    }

    fn changed(&self) -> bool {
        self.draft.settings != self.active.settings || self.draft.bindings != self.active.bindings
    }

    pub(crate) fn feedback(&mut self, dt: f64) -> Option<&'static str> {
        let (message, remaining) = self.feedback?;
        if remaining <= dt || !matches!(self.screen, Screen::Home | Screen::Paused) {
            self.feedback = None;
            return None;
        }
        self.feedback = Some((message, remaining - dt));
        Some(message)
    }

    fn confirm(&mut self) -> Result<()> {
        match &self.modal {
            Some(Modal::Rename(text)) => {
                // A bad draft already has inline feedback. Preserve the field,
                // selection and caret instead of rescanning the catalog.
                let Ok(valid) = name(text) else { return Ok(()) };
                self.catalog.rename(&self.selection()?.dir, valid)?
            }
            Some(Modal::Delete) => self.catalog.delete(&self.selection()?.dir)?,
            Some(Modal::Clear) => {
                for entry in &self.worlds {
                    self.catalog.delete(&entry.dir)?;
                }
            }
            _ => {
                self.modal = None;
                return Ok(());
            }
        }
        self.library()
    }

    pub fn act(&mut self, action: Action, settings: &Settings) -> Result<Transition> {
        use Action as A;
        use Screen as S;
        if self.modal.is_some() {
            match action {
                A::Cancel | A::Back => {
                    self.modal = None;
                    return Ok(Transition::Back);
                }
                A::Confirm => {
                    self.confirm()?;
                    if self.modal.is_none() {
                        return Ok(Transition::Forward);
                    }
                }
                A::RenameText(text) if matches!(self.modal, Some(Modal::Rename(_))) => {
                    self.modal = Some(Modal::Rename(text))
                }
                _ => {}
            }
            return Ok(Transition::None);
        }
        let before = (self.screen, self.form.step);
        let back = matches!(action, A::Back | A::Cancel | A::Resume);
        match (self.screen, action) {
            (S::Home, A::Play) => self.library()?,
            (S::Home, A::Exit) => return Ok(Transition::Exit),
            (S::Paused, A::Resume | A::Back) => self.screen = S::Playing,
            (S::Paused, A::QuitToTitle) => return Ok(Transition::Title),
            (S::Home | S::Paused, A::Settings) => {
                self.draft = Preferences::new(settings, &self.bindings);
                self.active = Preferences::new(settings, &self.bindings);
                self.parent = self.screen;
                self.screen = S::Settings;
            }
            (S::Home, a @ (A::ResourcePacks | A::Environment)) => {
                self.draft = Preferences::new(settings, &self.bindings);
                if a == A::ResourcePacks {
                    self.choices = self.assets.packs()?;
                    self.screen = S::ResourcePacks;
                } else {
                    self.choices = self.assets.environments()?;
                    self.choices.insert(0, "default".into());
                    self.screen = S::Environment;
                }
            }
            (S::Library | S::ResourcePacks | S::Environment, A::Back) => self.screen = S::Home,
            (S::ResourcePacks | S::Environment, A::Select(i)) => {
                if let Some(choice) = self.choices.get(i) {
                    if self.screen == S::ResourcePacks {
                        self.draft.settings.texture_pack.clone_from(choice);
                    } else {
                        self.draft.settings.environment_map.clone_from(choice);
                    }
                    return Ok(Transition::Apply);
                }
            }
            (S::Settings, A::Cancel | A::Back) => {
                if self.changed() {
                    self.feedback = Some(("Changes discarded", 2.5));
                }
                self.screen = self.parent;
            }
            (S::Settings, A::Tab(i)) if i < TABS.len() => self.draft.tab = i,
            (S::Settings, A::Adjust(i, dir)) => {
                self.draft.rows_with_active(
                    &self.presets,
                    Some((i, dir)),
                    Some(&self.active.settings),
                )?;
            }
            (S::Settings, A::Apply) => return Ok(Transition::Apply),
            (S::Library, A::NewWorld) => {
                self.form = Creation {
                    name: format!("World {}", self.worlds.len() + 1),
                    ..Creation::default()
                };
                self.screen = S::Create;
            }
            (S::Library, A::Select(i)) if i < self.worlds.len() => self.selected = Some(i),
            (S::Library, A::PlayWorld) => {
                return Ok(Transition::Open(OpenRequest::existing(
                    self.selection()?.clone(),
                )));
            }
            (S::Library, A::Rename) => {
                self.modal = Some(Modal::Rename(self.selection()?.level.name.clone()))
            }
            (S::Library, A::Delete) if self.selected.is_some() => self.modal = Some(Modal::Delete),
            (S::Library, A::ClearWorlds) if !self.worlds.is_empty() => {
                self.modal = Some(Modal::Clear)
            }
            (S::Create, A::Back) if self.form.step > 0 => self.form.step -= 1,
            (S::Create, A::Back) => self.screen = S::Library,
            (S::Create, A::Name(text)) if self.form.step == 0 => self.form.name = text,
            (S::Create, A::Seed(text)) if self.form.step == 0 => self.form.seed = text,
            (S::Create, A::RandomSeed) if self.form.step == 0 => self.form.seed = random_seed(),
            (S::Create, A::Select(i)) if self.form.step == 1 => {
                if let Some(generator) = GeneratorId::from_index(i) {
                    self.form.generator = generator;
                }
            }
            (S::Create, action @ (A::Continue | A::QuickCreate))
                if self.form.step == 0 || action == A::Continue =>
            {
                let Ok(name) = name(&self.form.name) else {
                    return Ok(Transition::None);
                };
                if zc_rmlui::seed_help(&self.form.seed).is_err() {
                    return Ok(Transition::None);
                }
                if self.form.seed.trim().is_empty() {
                    self.form.seed = random_seed();
                }
                if self.form.step < 2 && action == A::Continue {
                    self.form.step += 1;
                } else {
                    let seed = zc_worldgen::parse_seed(self.form.seed.trim());
                    let generator = self.form.generator;
                    let request = if generator == GeneratorId::Continents {
                        // Validate the generated blocks in memory before creating
                        // a library entry. No cleanup can affect an existing save.
                        OpenRequest {
                            config: WorldConfig {
                                name: name.to_owned(),
                                seed,
                                generator,
                                ..Default::default()
                            },
                            create_in: Some(self.catalog.clone()),
                        }
                    } else {
                        OpenRequest::existing(self.catalog.create(name, seed, generator)?)
                    };
                    // A new world supersedes any older library selection.
                    self.selected = None;
                    return Ok(Transition::Open(request));
                }
            }
            _ => {}
        }
        Ok(
            if before == (self.screen, self.form.step) && self.modal.is_none() {
                Transition::None
            } else if back {
                Transition::Back
            } else {
                Transition::Forward
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(root: &std::path::Path) -> Menu {
        Menu::new(
            &Assets::new(root),
            &Paths::discover(Some(root)),
            &Presets::default(),
            &Settings::default(),
            Bindings::default(),
            false,
        )
    }

    #[test]
    fn catalog_lifecycle_guards_pending_deletions_and_unknown_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        let damaged = m.catalog.root().join("unrecognized");
        std::fs::create_dir_all(&damaged)?;
        std::fs::write(damaged.join("level.dat"), "invalid")?;
        use Action::*;
        for action in [
            Play,
            NewWorld,
            Name("  南島  ".into()),
            Seed("abc".into()),
            Continue,
            Select(3),
            Continue,
        ] {
            m.act(action, &s)?;
        }
        let Transition::Open(entry) = m.act(Continue, &s)? else {
            panic!()
        };
        assert_eq!(entry.config.seed, zc_worldgen::parse_seed("abc"));
        assert_eq!(entry.config.generator, GeneratorId::OverworldV2);
        assert_eq!(entry.config.name, "南島");
        let created = entry.config.save_dir.unwrap();
        let keep = m.catalog.create("Keep", 0, GeneratorId::Flat)?;
        m.library()?;
        let index = m.worlds.iter().position(|w| w.dir == created).unwrap();
        for action in [
            Select(index),
            Rename,
            RenameText("moved".into()),
            Confirm,
            Delete,
            Select(1 - index),
            Confirm,
        ] {
            m.act(action, &s)?;
        }
        assert!(keep.dir.is_dir() && !created.exists());
        m.act(ClearWorlds, &s)?;
        m.act(Cancel, &s)?;
        assert!(keep.dir.is_dir());
        m.act(ClearWorlds, &s)?;
        m.act(Confirm, &s)?;
        assert!(damaged.is_dir() && !keep.dir.is_dir());
        Ok(())
    }

    #[test]
    fn continents_publishes_only_after_spawn_load_and_keeps_failed_reopens() -> Result<()> {
        use Action::*;
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let settings = crate::Settings::default();
        let tiles = [[0; 3]; 256];
        for action in [
            Play,
            NewWorld,
            Seed("42".into()),
            Continue,
            Select(4),
            Continue,
        ] {
            m.act(action, &settings)?;
        }
        let Transition::Open(mut request) = m.act(Continue, &settings)? else {
            panic!()
        };
        // Fail while loading the blocks needed for spawn validation.
        request.config.memory_budget_bytes = 1;
        assert!(request.open(&settings, tiles).is_err());
        assert!(m.catalog.scan()?.is_empty());
        assert!(
            !m.catalog.root().exists() || std::fs::read_dir(m.catalog.root())?.next().is_none()
        );

        let Transition::Open(request) = m.act(Continue, &settings)? else {
            panic!()
        };
        let mut play = request.open(&settings, tiles)?;
        let entries = m.catalog.scan()?;
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].level.player_position, Some([705.5, 87., -7.5]));
        assert_eq!(entries[0].level.player_flying, Some(false));
        play.world
            .set_block(705, 88, -8, zc_voxel::BlockId::GLASS)?;
        play.world.flush()?;
        play.world
            .load_square(zc_voxel::ChunkPos::new(-100, 100), 0)?;
        play.world.load_square(play.game.center(), 0)?;
        assert_eq!(play.world.block(705, 88, -8), zc_voxel::BlockId::GLASS);
        play.prepare_close()?;
        drop(play);

        m.library()?;
        let Transition::Open(mut request) = m.act(PlayWorld, &settings)? else {
            panic!()
        };
        let path = entries[0].dir.join("level.dat");
        let before = std::fs::read(&path)?;
        request.config.memory_budget_bytes = 1;
        assert!(request.open(&settings, tiles).is_err());
        assert_eq!(std::fs::read(path)?, before);
        assert_eq!(m.catalog.scan()?.len(), 1);
        Ok(())
    }

    #[test]
    fn mixed_timestamp_units_select_the_most_recent_save_without_rewriting_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        for (name, timestamp) in [("Older", 1_700_000_000_999_i64), ("Latest", 1_700_000_001)] {
            let save = m.catalog.root().join(name);
            std::fs::create_dir_all(&save)?;
            std::fs::write(
                save.join("level.dat"),
                serde_json::to_vec(&serde_json::json!({
                    "name": name, "seed": 42, "generator_name": "Flat World", "last_played": timestamp
                }))?,
            )?;
        }
        m.library()?;
        assert_eq!(m.selection()?.level.name, "Latest");
        let Some(Page::Library {
            worlds,
            selected: Some(0),
            ..
        }) = m.page()?
        else {
            panic!()
        };
        assert_eq!(worlds[0].name, "Latest");
        assert!(worlds[0].summary(true).starts_with("Last played"));
        assert_eq!(
            zc_world_store::Level::read(&m.selection()?.dir)?.last_played,
            1_700_000_001
        );
        Ok(())
    }

    #[test]
    fn pasted_decimal_seed_keeps_its_numeric_identity() -> Result<()> {
        use Action::*;
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        for action in [
            Play,
            NewWorld,
            Seed("\u{2003}4242\u{a0}".into()),
            QuickCreate,
        ] {
            m.act(action, &s)?;
        }
        assert_eq!(m.catalog.scan()?[0].level.seed, 4242);
        Ok(())
    }

    #[test]
    fn default_creation_and_invalid_submissions_preserve_the_draft() -> Result<()> {
        use Action::*;
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        m.act(Play, &s)?;
        m.act(NewWorld, &s)?;
        for action in [Seed("18446744073709551616".into()), Continue, QuickCreate] {
            assert!(matches!(m.act(action, &s)?, Transition::None));
        }
        assert_eq!(m.form.step, 0);
        assert!(m.catalog.scan()?.is_empty());
        m.act(Seed(String::new()), &s)?;
        let Transition::Open(entry) = m.act(QuickCreate, &s)? else {
            panic!()
        };
        assert_eq!(entry.config.generator, GeneratorId::default());
        assert_eq!(entry.config.seed.to_string(), m.form.seed);
        m.library()?;
        m.act(Rename, &s)?;
        m.act(RenameText("   ".into()), &s)?;
        assert!(matches!(m.act(Confirm, &s)?, Transition::None));
        assert_eq!(m.modal, Some(Modal::Rename("   ".into())));
        assert_eq!(m.catalog.scan()?[0].level.name, "World 1");
        let long = "W".repeat(64);
        m.act(RenameText(long.clone()), &s)?;
        assert!(matches!(m.act(Confirm, &s)?, Transition::Forward));
        assert_eq!(m.selection()?.level.name, long);
        assert_eq!(m.selection()?.dir, entry.config.save_dir.unwrap());
        Ok(())
    }

    #[test]
    fn controller_reaches_egui_library_actions() -> Result<()> {
        let ctx = egui::Context::default();
        controller_library_actions(3, 2, |page, frame| {
            let mut actions = vec![];
            let input = crate::gui::events(frame, 1., &mut false, || None);
            let _ = ctx.run(input, |ctx| draw(ctx, page, &mut actions));
            Ok(actions)
        })
    }

    #[cfg(feature = "rmlui")]
    #[test]
    fn controller_reaches_native_library_actions() -> Result<()> {
        use zc_renderer::{Renderer, Ui, recording::Recorder};
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
        let mut runtime = zc_rmlui::RmlUi::new(&assets)?;
        let mut renderer = Renderer::new(Recorder {
            size: [1280, 720],
            ..Default::default()
        });
        let result = controller_library_actions(5, 1, |page, frame| {
            runtime.render(page, frame, None, &mut renderer, &mut Ui::default())
        });
        runtime.shutdown(&mut renderer);
        result
    }

    fn controller_library_actions(
        right_to_delete: usize,
        left_to_new_world: usize,
        mut render: impl FnMut(&Page, &InputFrame) -> Result<Vec<Action>>,
    ) -> Result<()> {
        use PadButton::{Down, East, Left, Right, South};
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let settings = crate::Settings::default();
        m.catalog.create("Keep", 42, GeneratorId::Flat)?;
        m.catalog.create("Keep too", 43, GeneratorId::Flat)?;
        m.library()?;
        let mut press = |m: &mut Menu, pad: Option<PadButton>| -> Result<()> {
            let mut frame = InputFrame::default();
            if let Some(key) = pad {
                frame.button(ButtonId::Pad(key), true);
                frame.button(ButtonId::Pad(key), false);
            }
            m.route_input(&mut frame, false);
            for action in render(&m.page()?.unwrap(), &frame)? {
                let transition = m.act(action, &settings)?;
                assert!(matches!(
                    (pad, transition),
                    (Some(South), Transition::Forward) | (Some(East), Transition::Back)
                ));
            }
            Ok(())
        };
        press(&mut m, None)?;
        press(&mut m, Some(Down))?;
        assert_eq!(m.selected, Some(1));
        // egui focuses the selected row; RmlUi keeps Tab traversal separate.
        for _ in 0..right_to_delete {
            press(&mut m, Some(Right))?;
        }
        press(&mut m, Some(South))?;
        assert_eq!(m.modal, Some(Modal::Delete));
        press(&mut m, None)?;
        press(&mut m, Some(East))?;
        assert_eq!(m.modal, None);
        assert_eq!(m.catalog.scan()?.len(), 2);
        press(&mut m, None)?;
        for _ in 0..left_to_new_world {
            press(&mut m, Some(Left))?;
            press(&mut m, None)?;
        }
        press(&mut m, Some(South))?;
        assert_eq!(m.screen, Screen::Create);
        assert_eq!(m.form.name, "World 3");
        Ok(())
    }

    #[test]
    fn controller_wraps_a_long_library_and_cannot_move_a_pending_deletion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        for seed in 0..24 {
            m.catalog
                .create(&format!("World {seed}"), seed, GeneratorId::Flat)?;
        }
        m.library()?;
        let mut frame = InputFrame::default();
        frame.button(ButtonId::Pad(PadButton::Up), true);
        m.route_input(&mut frame, false);
        assert_eq!(m.selected, Some(23));
        let selected = m.selection()?.dir.clone();
        m.act(Action::Delete, &s)?;
        frame.button(ButtonId::Pad(PadButton::Down), true);
        m.route_input(&mut frame, false);
        m.act(Action::Cancel, &s)?;
        m.library()?;
        assert_eq!(m.selection()?.dir, selected);
        assert_eq!(m.worlds.len(), 24);
        Ok(())
    }

    #[test]
    fn undoing_a_fractional_edit_clears_both_row_and_footer() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings {
            music_volume: 0.10,
            ..Default::default()
        };
        m.act(Action::Settings, &s)?;
        m.act(Action::Tab(4), &s)?;
        for (direction, changed) in [(1, true), (-1, false)] {
            m.act(Action::Adjust(3, direction), &s)?;
            let Some(Page::Settings { rows, dirty, .. }) = m.page()? else {
                panic!()
            };
            assert_eq!(rows[3].active.is_some(), changed);
            assert_eq!(dirty, changed);
        }
        assert_eq!(m.draft.settings, s);
        Ok(())
    }

    #[test]
    fn draft_tracks_active_values_across_tabs_and_reports_only_successful_apply() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        for a in [Action::Settings, Action::Tab(1), Action::Adjust(0, 1)] {
            m.act(a, &s)?;
        }
        let Some(Page::Settings {
            rows, dirty: true, ..
        }) = m.page()?
        else {
            panic!()
        };
        assert_eq!(rows[0].active, Some(format!("{:.0}°", s.fov)));
        assert!(rows[0].detail.contains("30–120"));
        m.act(Action::Tab(4), &s)?;
        assert!(matches!(
            m.page()?,
            Some(Page::Settings { dirty: true, .. })
        ));
        m.act(Action::Tab(1), &s)?;
        m.act(Action::Adjust(0, -1), &s)?;
        assert!(matches!(
            m.page()?,
            Some(Page::Settings { dirty: false, .. })
        ));
        m.act(Action::Adjust(0, 1), &s)?;
        assert!(matches!(m.act(Action::Apply, &s)?, Transition::Apply));
        assert_eq!(m.feedback(0.), None);
        m.applied();
        assert_eq!(m.feedback(0.), Some("Settings applied"));
        assert_eq!(m.feedback(3.), None);
        Ok(())
    }

    #[test]
    fn navigation_feedback_only_follows_accepted_actions() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut menu = menu(dir.path());
        let settings = Settings::default();
        let mut act = |a| menu.act(a, &settings);
        assert!(matches!(act(Action::Back)?, Transition::None));
        assert!(matches!(act(Action::Play)?, Transition::Forward));
        assert!(matches!(act(Action::NewWorld)?, Transition::Forward));
        assert!(matches!(act(Action::Name("".into()))?, Transition::None));
        assert!(matches!(act(Action::Continue)?, Transition::None));
        assert!(matches!(act(Action::QuickCreate)?, Transition::None));
        assert!(matches!(
            act(Action::Name("Test".into()))?,
            Transition::None
        ));
        assert!(matches!(act(Action::Continue)?, Transition::Forward));
        assert!(matches!(act(Action::Back)?, Transition::Back));
        Ok(())
    }

    #[test]
    fn changes_can_be_discarded_and_settings_return_to_pause() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut m = menu(dir.path());
        let s = crate::Settings::default();
        m.screen = Screen::Paused;
        for a in [
            Action::Settings,
            Action::Tab(1),
            Action::Adjust(0, 1),
            Action::Cancel,
        ] {
            m.act(a, &s)?;
        }
        assert_ne!(m.draft.settings, s);
        assert_eq!(m.screen, Screen::Paused);
        assert_eq!(m.feedback(0.), Some("Changes discarded"));
        m.act(Action::Settings, &s)?;
        assert_eq!(m.draft.settings, s);
        Ok(())
    }
}
