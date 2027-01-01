//! On-disk generator identities, shared with the world catalog even when no
//! generator implementations are linked.
use serde::{Deserialize, Serialize};

/// Revision 3 is the only Overworld format predating revision metadata.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum OverworldRevision {
    V3 = 3,
    V4 = 4,
    #[default]
    V5 = 5,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum GeneratorId {
    #[default]
    #[serde(rename = "zigcraft:overworld")]
    Overworld,
    #[serde(rename = "zigcraft:flat")]
    Flat,
    #[serde(rename = "zigcraft:shadow-test")]
    ShadowTest,
    #[serde(rename = "zigcraft:overworld-v2")]
    OverworldV2,
    #[serde(rename = "zigcraft:continents")]
    Continents,
}

impl GeneratorId {
    pub const fn bounds(self) -> crate::WorldBounds {
        match self {
            Self::Continents => crate::WorldBounds::Tall,
            _ => crate::WorldBounds::Legacy,
        }
    }
    /// Legacy menu indices are persisted. Only append new entries.
    pub const ALL: [Self; 5] = [
        Self::Overworld,
        Self::Flat,
        Self::ShadowTest,
        Self::OverworldV2,
        Self::Continents,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overworld => "zigcraft:overworld",
            Self::Flat => "zigcraft:flat",
            Self::ShadowTest => "zigcraft:shadow-test",
            Self::OverworldV2 => "zigcraft:overworld-v2",
            Self::Continents => "zigcraft:continents",
        }
    }

    pub const fn id(self) -> &'static str {
        self.as_str()
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Overworld => "Overworld",
            Self::Flat => "Flat World",
            Self::ShadowTest => "Shadow Test Scene",
            Self::OverworldV2 => "Overworld V2",
            Self::Continents => "Continents",
        }
    }

    pub const fn version(self) -> u32 {
        match self {
            Self::Overworld => OverworldRevision::V5 as u32,
            Self::OverworldV2 => 3,
            Self::Flat | Self::ShadowTest | Self::Continents => 1,
        }
    }

    pub const fn aliases(self) -> &'static [&'static str] {
        match self {
            Self::Overworld => &["normal", "overworld"],
            Self::Flat => &["flat"],
            Self::ShadowTest => &["test", "shadow-test", "lighting-test"],
            Self::OverworldV2 => &["overworld-v2", "v2", "v7"],
            Self::Continents => &["continents"],
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| {
            id.as_str().eq_ignore_ascii_case(text)
                || id.name().eq_ignore_ascii_case(text)
                || id
                    .aliases()
                    .iter()
                    .any(|alias| alias.eq_ignore_ascii_case(text))
        })
    }
}

impl std::fmt::Display for GeneratorId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_save_schemas_resolve_legacy_generators() {
        for id in GeneratorId::ALL {
            assert_eq!(GeneratorId::parse(id.name()), Some(id));
            assert_eq!(GeneratorId::parse(id.as_str()), Some(id));
            assert_eq!(GeneratorId::from_index(id.index()), Some(id));
            for alias in id.aliases() {
                assert_eq!(GeneratorId::parse(&alias.to_uppercase()), Some(id));
            }
        }
        assert_eq!(GeneratorId::from_index(4), Some(GeneratorId::Continents));
        assert_eq!(GeneratorId::from_index(5), None);
        assert_eq!(GeneratorId::parse("normal"), Some(GeneratorId::Overworld));
        assert_eq!(GeneratorId::parse("zigcraft:overworld-v3"), None);
    }
}
