//! Optional RmlUi presentation. The client owns all menu state and operations.
//! This crate maps a snapshot to the existing documents and returns actions.
//! Native libraries are needed only with feature `native`.
#[cfg(any(feature = "native", test))]
mod documents;

/// Shared form rule for both presentations and the client commit path.
pub fn world_name(text: &str) -> Result<&str, &'static str> {
    let text = text.trim();
    if text.is_empty() {
        Err("Enter a world name")
    } else if text.chars().count() > 64 || text.chars().any(char::is_control) {
        Err("World names must contain at most 64 printable characters")
    } else {
        Ok(text)
    }
}

/// A blank seed requests randomization. Words are deterministic; don't
/// silently interpret an overflowing decimal number as a word.
pub fn seed_help(seed: &str) -> Result<&'static str, &'static str> {
    let seed = seed.trim();
    if seed.is_empty() {
        Ok("Leave blank for a random seed, or enter a number or word.")
    } else if seed.chars().count() > 64 || seed.chars().any(char::is_control) {
        Err("Use up to 64 printable characters.")
    } else if seed.bytes().all(|c| c.is_ascii_digit()) && seed.parse::<u64>().is_err() {
        Err("Use a number up to 18446744073709551615, or a word.")
    } else {
        Ok("Use the same seed and generator to recreate this terrain.")
    }
}

pub const SETTINGS_HINTS: [&str; 6] = [
    "Choose a preset, window size and interface scale.",
    "Adjust your view, mouse speed and camera effects.",
    "Set how far you can see and how the sky, clouds and water look.",
    "Tune texture detail, smoothing, shadows and lighting.",
    "Balance the overall volume and individual channels.",
    "Choose + for a primary key or − for an alternate. Backspace clears a binding.",
];

pub fn draft_status(dirty: bool) -> &'static str {
    if dirty {
        "Unsaved changes   ·   Cancel to discard"
    } else {
        "Showing active settings"
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldRow {
    pub name: String,
    pub terrain: String,
    pub seed: u64,
    pub last_played: String,
}

impl WorldRow {
    pub fn summary(&self, first: bool) -> String {
        let prefix = if first && self.last_played != "Unknown" {
            "Last played   ·   "
        } else {
            ""
        };
        format!("{prefix}{}   ·   {}", self.terrain, self.last_played)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Setting {
    pub title: String,
    pub detail: String,
    pub value: String,
    pub toggle: bool,
    pub active: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Modal {
    Rename(String),
    Delete,
    Clear,
    Error(String),
}

/// All indices are zero-based. Text is plain UTF-8, never raw markup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Paused,
    Library {
        worlds: Vec<WorldRow>,
        selected: Option<usize>,
        modal: Option<Modal>,
    },
    Create {
        step: usize,
        name: String,
        seed: String,
        terrains: Vec<Row>,
        selected: usize,
    },
    Settings {
        tab: usize,
        rows: Vec<Setting>,
        dirty: bool,
    },
    ResourcePacks {
        status: String,
        rows: Vec<Row>,
        selected: Option<usize>,
    },
    Environment {
        status: String,
        rows: Vec<Row>,
        selected: Option<usize>,
    },
}

/// Document id, accessible label and activation in keyboard traversal order.
pub const HOME: [(&str, &str, Action); 5] = [
    ("play", "Play", Action::Play),
    ("settings", "Settings", Action::Settings),
    ("resource-packs", "Resource packs", Action::ResourcePacks),
    ("environment", "Sky & lighting", Action::Environment),
    ("exit", "Quit game", Action::Exit),
];

impl Page {
    pub fn home_origin(&self) -> usize {
        match self {
            Self::Settings { .. } => 1,
            Self::ResourcePacks { .. } => 2,
            Self::Environment { .. } => 3,
            _ => 0,
        }
    }

    /// Shared keyboard and controller actions. Destructive dialogs always
    /// require an explicit choice, never the default confirm shortcut.
    pub fn escape(&self) -> Option<Action> {
        Some(match self {
            Self::Home => return None,
            Self::Paused => Action::Resume,
            Self::Settings { .. } | Self::Library { modal: Some(_), .. } => Action::Cancel,
            _ => Action::Back,
        })
    }

    pub fn enter(&self) -> Option<Action> {
        match self {
            Self::Home => Some(Action::Play),
            Self::Paused => Some(Action::Resume),
            Self::Library {
                modal: None,
                worlds,
                ..
            } if worlds.is_empty() => Some(Action::NewWorld),
            Self::Library {
                modal: None,
                selected: Some(_),
                ..
            } => Some(Action::PlayWorld),
            Self::Create { .. } => Some(Action::Continue),
            Self::Library {
                modal: Some(Modal::Rename(_)),
                ..
            } => Some(Action::Confirm),
            Self::Library {
                modal: Some(Modal::Error(_)),
                ..
            } => Some(Action::Cancel),
            _ => None,
        }
    }
}

/// Returned in event order. Text fields report their complete edited value.
/// Adjust carries the setting index and a direction of +1 or -1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    ResourcePacks,
    Environment,
    Settings,
    Exit,
    Resume,
    QuitToTitle,
    Back,
    NewWorld,
    ClearWorlds,
    Select(usize),
    PlayWorld,
    Rename,
    Delete,
    Confirm,
    Cancel,
    Name(String),
    Seed(String),
    RenameText(String),
    RandomSeed,
    QuickCreate,
    Continue,
    Tab(usize),
    Adjust(usize, i32),
    Apply,
}

#[cfg(feature = "native")]
#[allow(unsafe_code)]
mod bridge;
#[cfg(feature = "native")]
mod drawing;
#[cfg(feature = "native")]
mod runtime;
#[cfg(feature = "native")]
pub use runtime::RmlUi;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_action_never_approves_deletion() {
        let mut page = Page::Library {
            worlds: vec![],
            selected: None,
            modal: None,
        };
        assert_eq!(page.enter(), Some(Action::NewWorld));
        for modal in [Modal::Clear, Modal::Delete] {
            if let Page::Library { modal: current, .. } = &mut page {
                *current = Some(modal);
            }
            assert_eq!(page.enter(), None);
            assert_eq!(page.escape(), Some(Action::Cancel));
        }
        assert_eq!(Page::Home.enter(), Some(Action::Play));
        assert_eq!(Page::Paused.enter(), Some(Action::Resume));
    }
}
