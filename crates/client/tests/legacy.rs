//! Defaults extracted from Zig revision 6346dc24 (GameAction,
//! DEFAULT_BINDINGS and Settings). The compact control rows contain the
//! name, primary and alternate binding in historical enum order. Build both
//! disk representations from these rows without consulting Rust defaults.
use anyhow::Result;
use serde_json::{Map, Value, json};
use zc_client::{
    Settings,
    bindings::{Action, Bindings},
};

#[test]
fn original_control_names_order_and_defaults_migrate_all_three_versions() -> Result<()> {
    let rows: Vec<(&str, Value, Value)> =
        serde_json::from_str(include_str!("legacy/controls.json"))?;
    assert_eq!(rows.len(), 46);
    let mut named = Map::new();
    let mut indexed = Vec::new();
    for (i, (name, primary, alternate)) in rows.into_iter().enumerate() {
        assert_eq!(Action::ALL[i].name(), name);
        let binding = json!({"primary": primary, "alternate": alternate});
        assert!(named.insert(name.to_owned(), binding.clone()).is_none());
        indexed.push(binding);
    }
    // The obsolete LOD shortcut occupied position 40 before v3.
    indexed.insert(40, json!({"primary":{"key":"f6"},"alternate":{"none":{}}}));
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("bindings.json");
    for data in [
        json!({"bindings": indexed}),
        json!({"version": 2, "bindings": indexed}),
        json!({"version": 3, "bindings": named}),
    ] {
        let bindings = Bindings::parse(&data)?;
        assert_eq!(bindings, Bindings::default());
        bindings.save(&path)?;
        assert_eq!(Bindings::load(&path)?, bindings);
    }
    Ok(())
}

#[test]
fn every_original_graphics_field_is_typed_and_survives_a_save() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("settings.json");
    let source = include_str!("legacy/settings.json");
    let original: Map<String, Value> = serde_json::from_str(source)?;
    assert_eq!(original.len(), 72);
    std::fs::write(&path, source)?;
    let settings = Settings::load(&path)?;
    assert!(settings.extensions.is_empty());
    // The old settings file persisted 45 even though a fresh game camera
    // used 70. An explicit saved field must take precedence over defaults.
    assert_eq!(settings.fov, 45.);
    settings.save(&path)?;
    let saved: Map<String, Value> = serde_json::from_slice(&std::fs::read(&path)?)?;
    for (name, value) in original {
        assert_eq!(saved.get(&name), Some(&value), "{name}");
    }
    assert_eq!(Settings::load(&path)?, settings);
    Ok(())
}
