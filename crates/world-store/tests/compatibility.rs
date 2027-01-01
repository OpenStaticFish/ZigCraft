use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use tempfile::tempdir;
use zc_voxel::{Biome, BlockId, Chunk, ChunkPos, GeneratorId, PackedLight};
use zc_world_store::{Catalog, Error, Level, SaveJob, SaveWorker, codec, region};

const FIRST: ChunkPos = ChunkPos::new(-32, 32);
const LAST: ChunkPos = ChunkPos::new(-1, 63);
const ZIG_FILE: &[u8] = include_bytes!("fixtures/r.-1.1.mca");

#[test]
fn continents_requires_its_own_revision_bounds_and_codec_before_writing() {
    let dir = tempdir().unwrap();
    let level = Level::new("Inlet", 42, GeneratorId::Continents);
    drop(SaveWorker::open(dir.path(), level.clone()).unwrap());
    let path = dir.path().join("level.dat");
    let good: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(good["craftination_v3"]["generator_revision"], 1);
    assert_eq!(good["craftination_v3"]["level"]["generator_index"], 4);
    for (k, v) in [
        ("min_y", 0),
        ("max_y_exclusive", 256),
        ("chunk_codec", 3),
        ("generator_revision", 2),
    ] {
        let mut bad = good.clone();
        bad["craftination_v3"][k] = v.into();
        let bytes = serde_json::to_vec(&bad).unwrap();
        fs::write(&path, &bytes).unwrap();
        assert!(SaveWorker::open(dir.path(), level.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    fs::write(&path, br#"{"seed":42,"generator_index":4}"#).unwrap();
    assert!(Level::read(dir.path()).is_err());
}

#[test]
fn continents_noclip_requires_explicit_creative_flight() {
    use zc_world_store::PlayerMode;
    let dir = tempdir().unwrap();
    let mut level = Level::new("Inlet", 42, GeneratorId::Continents);
    let feet = [705.5, -20., -7.5];
    for (flying, creative) in [(false, true), (true, false), (true, true)] {
        level.record_position(
            feet,
            PlayerMode {
                flying,
                creative,
                noclip: true,
            },
        );
        assert_eq!(level.player_noclip, flying && creative);
    }
    drop(SaveWorker::open(dir.path(), level).unwrap());
    let path = dir.path().join("level.dat");
    let good: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(Level::read(dir.path()).unwrap().player_noclip);
    for field in ["player_creative", "player_flying", "player_noclip"] {
        let mut edited = good.clone();
        edited["craftination_v3"][field] = false.into();
        fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
        assert!(!Level::read(dir.path()).unwrap().player_noclip);
        edited["craftination_v3"]
            .as_object_mut()
            .unwrap()
            .remove(field);
        fs::write(&path, serde_json::to_vec(&edited).unwrap()).unwrap();
        let old = Level::read(dir.path()).unwrap();
        assert_eq!(old.player_position, Some(feet));
        assert!(!old.player_noclip);
    }
}

#[test]
fn tall_dense_and_uniform_sections_survive_region_replacement() {
    use zc_voxel::{SECTION_VOLUME, WorldBounds};
    let dir = tempdir().unwrap();
    let path = dir.path().join(region::filename(FIRST));
    let mut c = Chunk::with_bounds(FIRST, WorldBounds::Tall);
    let mut bits = 42u32;
    for (block, light) in c.blocks.iter_mut().zip(c.light.iter_mut()) {
        bits ^= bits << 13;
        bits ^= bits >> 17;
        bits ^= bits << 5;
        *block = BlockId(bits as u8);
        *light = PackedLight((bits >> 8) as u16);
    }
    c.heightmap[..5].copy_from_slice(&[-65, -64, -1, 256, 319]);
    c.biomes[255] = Biome::FrozenPeaks;
    assert_eq!(codec::encode(&c, true).len(), codec::MAX_SIZE);
    region::write(&path, &c, true).unwrap();
    assert!(path.metadata().unwrap().len() > 288 * 1024);
    let saved = region::read(&path, FIRST).unwrap().unwrap();
    assert!(saved.lighting_current);
    assert_eq!(saved.chunk, c);
    assert!(matches!(
        region::write(&path, &Chunk::new(FIRST), true),
        Err(Error::Layout)
    ));
    c.blocks.fill(BlockId::AIR);
    c.light.fill(PackedLight::DARK);
    c.light[23 * SECTION_VOLUME..].fill(PackedLight::DAYLIGHT);
    c.blocks[..SECTION_VOLUME].fill(BlockId::BEDROCK);
    region::write(&path, &c, false).unwrap();
    let saved = region::read(&path, FIRST).unwrap().unwrap();
    assert!(!saved.lighting_current);
    assert_eq!(saved.chunk, c);
    assert!(codec::encode(&c, false).len() < 1024);
}

#[test]
fn zig_region_decodes_and_rewrites_both_slots() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(region::filename(FIRST));
    assert_eq!(path.file_name().unwrap(), "r.-1.1.mca");
    fs::write(&path, ZIG_FILE).unwrap();
    let a = region::read(&path, FIRST).unwrap().unwrap();
    let b = region::read(&path, LAST).unwrap().unwrap();
    assert!(a.lighting_current && !b.lighting_current);
    assert_eq!(a.chunk.block(0, 0, 0), BlockId::BEDROCK);
    assert_eq!(a.chunk.block(15, 255, 15), BlockId(251));
    assert_eq!(a.chunk.block(3, 100, 7), BlockId::GLOWSTONE);
    assert_eq!(a.chunk.light_at(3, 100, 7), PackedLight::new(12, 2, 13, 4));
    assert_eq!(a.chunk.biome(3, 7), Biome::Taiga);
    assert_eq!(a.chunk.heightmap[5 + 16], -7);
    assert_eq!(b.chunk.block(11, 94, 2), BlockId::STONE_STAIRS);
    assert!(
        region::read(&path, ChunkPos::new(-30, 32))
            .unwrap()
            .is_none()
    );
    let rust = dir.path().join("rust.mca");
    region::write(&rust, &b.chunk, false).unwrap();
    region::write(&rust, &a.chunk, true).unwrap();
    assert_eq!(region::read(&rust, FIRST).unwrap().unwrap().chunk, a.chunk);
    assert_eq!(region::read(&rust, LAST).unwrap().unwrap().chunk, b.chunk);
    // Both writers can choose different zlib levels. Compare the complete
    // uncompressed records, including the wire header, independently of the
    // Rust chunk decoder.
    let bytes = fs::read(&rust).unwrap();
    for slot in [0, 1023] {
        assert_eq!(raw_record(&bytes, slot), raw_record(ZIG_FILE, slot));
    }
    region::delete(&rust, FIRST).unwrap();
    assert!(region::read(&rust, FIRST).unwrap().is_none());
    assert_eq!(region::read(&rust, LAST).unwrap().unwrap().chunk, b.chunk);
}

fn raw_record(region: &[u8], slot: usize) -> Vec<u8> {
    let i = slot * 4;
    let location = u32::from_be_bytes(region[i..i + 4].try_into().unwrap());
    let start = (location >> 8) as usize * 4096;
    let size = u32::from_be_bytes(region[start..start + 4].try_into().unwrap()) as usize;
    assert_eq!(region[start + 4], 2);
    let mut bytes = Vec::new();
    flate2::read::ZlibDecoder::new(&region[start + 5..start + 4 + size])
        .read_to_end(&mut bytes)
        .unwrap();
    bytes
}

#[test]
fn rejects_oversized_and_trailing_compressed_streams() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(region::filename(FIRST));
    for extra in [false, true] {
        let raw = if extra {
            codec::encode(&Chunk::new(FIRST), true)
        } else {
            vec![0; codec::MAX_SIZE * 2]
        };
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&raw).unwrap();
        let mut compressed = encoder.finish().unwrap();
        if extra {
            compressed.push(0);
        }
        let mut bytes = vec![0; 8192];
        bytes[0..4].copy_from_slice(&[0, 0, 1, 1]);
        bytes[4096..4100].copy_from_slice(&((compressed.len() + 1) as u32).to_be_bytes());
        bytes[4100] = 2;
        bytes[4101..4101 + compressed.len()].copy_from_slice(&compressed);
        fs::write(&path, &bytes).unwrap();
        assert!(region::read(&path, FIRST).is_err());
        assert!(region::write(&path, &Chunk::new(FIRST), true).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}

#[test]
fn catalog_operations_do_not_modify_foreign_or_linked_directories() {
    let root = tempdir().unwrap();
    let catalog = Catalog::new(root.path());
    let unrelated = root.path().join("photos");
    fs::create_dir(&unrelated).unwrap();
    assert!(catalog.rename(&unrelated, "unknown").is_err());
    assert!(catalog.delete(&unrelated).is_err());
    assert_eq!(unrelated.read_dir().unwrap().count(), 0);
    #[cfg(unix)]
    {
        let real = catalog.create("real", 7, GeneratorId::Flat).unwrap();
        let link = root.path().join("shortcut");
        std::os::unix::fs::symlink(&real.dir, &link).unwrap();
        assert!(catalog.delete(&link).is_err());
        assert!(catalog.rename(&link, "other").is_err());
        assert_eq!(Level::read(&real.dir).unwrap(), real.level);
    }
}
#[test]
fn fixture_from_first_save_format() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("level.dat"),
        include_bytes!("fixtures/level-v0.1.dat"),
    )
    .unwrap();
    let level = Level::read(dir.path()).unwrap();
    assert_eq!(level.seed, 881882);
    assert_eq!(level.generator, GeneratorId::Overworld);
    assert_eq!(level.spawn_x, 8);
    assert_eq!(level.lighting_algorithm_version, 0);
}

#[test]
fn all_optional_sections_and_legacy_lighting() {
    for flags in 0..=15 {
        let mut payload = vec![0u8; 18 + 65536];
        payload[0..4].copy_from_slice(&[0, 0x4b, 0x43, 0x5a]);
        payload[4] = 2;
        payload[5] = flags;
        if flags & 1 != 0 {
            payload.extend([0x59, 0x0a].into_iter().cycle().take(131072));
        }
        if flags & 2 != 0 {
            payload.extend([Biome::Desert as u8; 256]);
        }
        if flags & 4 != 0 {
            payload.extend([0xff; 512]);
        }
        checksum(&mut payload);
        let v2 = codec::decode(&payload, None).unwrap();
        assert!(!v2.lighting_current);
        assert_eq!(
            v2.chunk.light[0],
            if flags & 1 != 0 {
                PackedLight(0xa59)
            } else {
                PackedLight::DARK
            }
        );
        assert_eq!(
            v2.chunk.biomes[0],
            if flags & 2 != 0 {
                Biome::Desert
            } else {
                Biome::Plains
            }
        );
        assert_eq!(v2.chunk.heightmap[0], if flags & 4 != 0 { -1 } else { 0 });
        payload[4] = 3;
        assert_eq!(
            codec::decode(&payload, None).unwrap().lighting_current,
            flags & 8 != 0
        );
    }
}

fn checksum(bytes: &mut [u8]) {
    let hash = crc32fast::hash(&bytes[18..]);
    bytes[6..10].copy_from_slice(&hash.to_le_bytes());
}

#[test]
fn reject_corruption_before_exposing_any_data() {
    let good = codec::encode(&Chunk::new(FIRST), true);
    for len in [0, 1, 17, 18, good.len() - 1] {
        assert!(codec::decode(&good[..len], None).is_err());
    }
    assert!(matches!(
        codec::decode(&good, Some(LAST)),
        Err(Error::Coordinates { .. })
    ));
    let mut bytes = good.clone();
    bytes[4] = 5;
    assert!(matches!(
        codec::decode(&bytes, None),
        Err(Error::Version(5))
    ));
    bytes[4] = 3;
    bytes[18 + 65536] = 255;
    assert!(matches!(codec::decode(&bytes, None), Err(Error::Checksum)));
    checksum(&mut bytes);
    assert!(matches!(
        codec::decode(&bytes, None),
        Err(Error::Biome(255))
    ));
    bytes.push(0);
    checksum(&mut bytes);
    assert!(matches!(codec::decode(&bytes, None), Err(Error::Length)));
}

#[test]
fn bad_records_are_never_treated_as_absent_or_overwritten() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(region::filename(FIRST));
    for (offset, value) in [(3, 0), (2, 2), (4099, 0), (4096, 1), (4100, 3), (4101, 0)] {
        let mut damaged = ZIG_FILE.to_vec();
        damaged[offset] = value;
        fs::write(&path, &damaged).unwrap();
        assert!(region::read(&path, FIRST).is_err(), "offset {offset}");
        assert!(region::write(&path, &Chunk::new(FIRST), true).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
    }
}

#[test]
fn catalog_import_preserves_extensions_and_uses_directory_identity() {
    let dir = tempdir().unwrap();
    let catalog = Catalog::new(dir.path());
    let legacy = dir.path().join("old");
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("level.dat"),r#"{"name":"old","seed":18446744073709551615,"generator_index":1,"last_played":7,"custom":{"n":2}}"#).unwrap();
    let copy = catalog.create("old", u64::MAX, GeneratorId::Flat).unwrap();
    catalog.rename(&legacy, "名").unwrap();
    let list = catalog.scan().unwrap();
    assert_eq!(list[0].dir, copy.dir);
    assert_eq!(list[1].level.extra["custom"]["n"], 2);
    assert_eq!(list[1].level.name, "名");
    let _worker = SaveWorker::open(&legacy, list[1].level.clone()).unwrap();
    assert!(matches!(catalog.delete(&legacy), Err(Error::Busy)));
    assert!(catalog.delete(Path::new("..")).is_err());
    catalog.delete(&copy.dir).unwrap();
    assert!(legacy.exists());
    assert!(!copy.dir.exists());
}

#[test]
fn legacy_extensions_named_like_the_envelope_survive_rewrites() {
    for (value, plugin_revision) in [
        (serde_json::json!("custom"), serde_json::json!(3)),
        (
            serde_json::json!({"seed": 7, "map": true}),
            serde_json::Value::Null,
        ),
        (
            serde_json::json!({"seed": 7, "generator_index": 0, "overworld_revision": "plugin-schema"}),
            serde_json::json!("plugin-schema"),
        ),
        (
            serde_json::json!({"seed": 7, "generator_index": 0, "overworld_revision": 4}),
            serde_json::json!(4),
        ),
    ] {
        let dir = tempdir().unwrap();
        let original = serde_json::json!({"seed": 42, "generator_index": 0, "craftination_v2": value, "overworld_revision": plugin_revision});
        fs::write(dir.path().join("level.dat"), original.to_string()).unwrap();
        let level = Level::read(dir.path()).unwrap();
        assert_eq!(level.extra["craftination_v2"], value);
        SaveWorker::open(dir.path(), level)
            .unwrap()
            .save_metadata()
            .unwrap();
        let saved = Level::read(dir.path()).unwrap();
        assert_eq!(saved.seed, 42);
        assert_eq!(saved.overworld_revision, zc_voxel::OverworldRevision::V3);
        assert_eq!(saved.extra["craftination_v2"], value);
        assert_eq!(saved.extra["overworld_revision"], plugin_revision);
    }
}

#[test]
fn original_overworld_keeps_its_full_extension_budget() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("level.dat");
    let requested = Level::new("old", 42, GeneratorId::Overworld);
    fs::write(
        &file,
        r#"{"name":"old","seed":42,"generator_id":"normal","extension":"PAD"}"#,
    )
    .unwrap();
    SaveWorker::open(dir.path(), requested.clone())
        .unwrap()
        .save_metadata()
        .unwrap();
    let original = fs::read_to_string(&file).unwrap();
    assert!(!original.contains("overworld_revision"));
    let padding = "x".repeat(4096 - original.len() + 3);
    fs::write(&file, original.replace("PAD", &padding)).unwrap();
    SaveWorker::open(dir.path(), requested)
        .unwrap()
        .save_metadata()
        .unwrap();
    let level = Level::read(dir.path()).unwrap();
    assert_eq!(level.extra["extension"], padding);
    assert_eq!(level.overworld_revision, zc_voxel::OverworldRevision::V3);
}

#[test]
fn new_overworld_fails_the_pre_revision_writer_metadata_check() {
    // The previous Level::load requires this field before SaveWorker::open
    // can check identity or create regions. Other fields were optional.
    #[derive(serde::Deserialize)]
    struct PreviousMetadata {
        seed: u64,
    }
    let old = br#"{"seed":42,"generator_index":0}"#;
    assert_eq!(
        serde_json::from_slice::<PreviousMetadata>(old)
            .unwrap()
            .seed,
        42
    );
    let root = tempdir().unwrap();
    let catalog = Catalog::new(root.path());
    let entry = catalog.create("new", 42, GeneratorId::Overworld).unwrap();
    catalog.rename(&entry.dir, "renamed").unwrap();
    let bytes = fs::read(entry.dir.join("level.dat")).unwrap();
    assert!(serde_json::from_slice::<PreviousMetadata>(&bytes).is_err());
    let level = Level::read(&entry.dir).unwrap();
    assert_eq!(level.name, "renamed");
    assert_eq!(level.seed, 42);
    assert_eq!(level.generator, GeneratorId::Overworld);
    assert_eq!(level.overworld_revision, zc_voxel::OverworldRevision::V5);
    assert_eq!(level.overworld_revision as u32, level.generator.version());
}

#[test]
fn malformed_overworld_revisions_cannot_open_a_writer() {
    let root = tempdir().unwrap();
    let file = root.path().join("level.dat");
    for text in [
        r#"{"craftination_v2":{"seed":42,"generator_index":0}}"#,
        r#"{"craftination_v2":{"seed":42,"generator_index":0,"overworld_revision":null}}"#,
        r#"{"craftination_v2":{"seed":42,"generator_index":0,"overworld_revision":3}}"#,
        r#"{"craftination_v2":{"seed":42,"generator_index":0,"overworld_revision":"plugin-schema"}}"#,
        r#"{"craftination_v2":{"seed":42,"generator_index":0,"overworld_revision":4},"seed":42}"#,
    ] {
        fs::write(&file, text).unwrap();
        assert!(
            SaveWorker::open(root.path(), Level::new("test", 42, GeneratorId::Overworld)).is_err(),
            "{text}"
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), text);
    }
}

#[test]
fn future_overworld_revision_is_not_reinterpreted_as_legacy() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("level.dat");
    let future = br#"{"craftination_v2":{"seed":42,"generator_id":"zigcraft:overworld","overworld_revision":6}}"#;
    fs::write(&file, future).unwrap();
    assert!(matches!(Level::read(dir.path()), Err(Error::Metadata(_))));
    assert_eq!(fs::read(file).unwrap(), future);
}

#[test]
fn mismatched_or_malformed_world_metadata_stays_untouched() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("level.dat");
    for input in [
        r#"{"seed":4,"generator_id":"normal","generator_index":1}"#,
        r#"{"seed":4,"generator_id":"custom:flat"}"#,
        r#"{"seed":5,"generator_id":"zigcraft:flat"}"#,
        r#"{"seed":4,"generator_id":"normal"}"#,
        r#"{"seed":4,"generator_index":777}"#,
        r#"{"seed":4}"#,
        r#"{"seed":"#,
    ] {
        fs::write(&path, input).unwrap();
        assert!(SaveWorker::open(dir.path(), Level::new("hi", 4, GeneratorId::Flat)).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
    }
}

#[test]
fn worker_persists_only_the_supplied_snapshot() {
    let dir = tempdir().unwrap();
    let mut writer = SaveWorker::open(dir.path(), Level::new("a", 1, GeneratorId::Flat)).unwrap();
    let mut chunk = Arc::new(Chunk::new(FIRST));
    Arc::make_mut(&mut chunk).light[1] = PackedLight(0xbeef);
    assert!(
        writer
            .submit(SaveJob {
                chunk: chunk.clone(),
                revision: 1,
                lighting_current: false
            })
            .unwrap()
    );
    Arc::make_mut(&mut chunk).blocks[2] = BlockId::DIRT;
    let ack = writer.wait().unwrap().unwrap();
    ack.result.unwrap();
    assert_eq!(ack.revision, 1);
    let record = writer.reader().load(FIRST).unwrap().unwrap();
    assert!(!record.lighting_current);
    assert_eq!(record.chunk.blocks[2], BlockId::AIR);
    assert_eq!(record.chunk.light[1], PackedLight::DARK);
    assert!(
        writer
            .submit(SaveJob {
                chunk: chunk.clone(),
                revision: 2,
                lighting_current: true
            })
            .unwrap()
    );
    drop(writer);
    let reader = zc_world_store::Reader::new(dir.path());
    assert_eq!(reader.load(FIRST).unwrap().unwrap().chunk, *chunk);
}

const LEGACY: &[u8] = include_bytes!("fixtures/level-v0.1.dat");

#[test]
fn imports_back_up_only_legacy_metadata_and_preserve_nested_extensions() {
    let root = tempdir().unwrap();
    let catalog = Catalog::new(root.path());
    let current = catalog.create("current", 4, GeneratorId::Flat).unwrap();
    catalog.rename(&current.dir, "renamed").unwrap();
    assert!(!current.dir.join("level.dat.legacy").exists());
    let menu = br#"{"seed":4,"generator_index":1,"name":"A","custom":{"seed":999}}"#;
    for (file, source) in [("v0.1", LEGACY), ("menu", menu.as_slice())] {
        let dir = root.path().join(file);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("level.dat"), source).unwrap();
        let old = Level::read(&dir).unwrap();
        let backup = dir.join("level.dat.legacy");
        assert!(!backup.exists());
        catalog.rename(&dir, "new").unwrap();
        assert_eq!(fs::read(&backup).unwrap(), source);
        let mut writer = SaveWorker::open(&dir, old.clone()).unwrap();
        writer.save_metadata().unwrap();
        writer.save_metadata().unwrap();
        assert_eq!(fs::read(backup).unwrap(), source);
        let updated = Level::read(&dir).unwrap();
        assert_eq!(updated.name, "new");
        assert_eq!(updated.seed, old.seed);
        assert_eq!(updated.extra, old.extra);
        assert_eq!(updated.spawn_x, old.spawn_x);
        assert_eq!(updated.created_timestamp, old.created_timestamp);
        let text = fs::read_to_string(dir.join("level.dat")).unwrap();
        assert_eq!(
            text.lines()
                .filter(|l| l.trim_start().starts_with("\"seed\":"))
                .count(),
            1
        );
    }
}

#[test]
fn backup_collisions_and_external_replacements_do_not_overwrite_either_file() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let level = dir.join("level.dat");
    let backup = dir.join("level.dat.legacy");
    fs::write(&level, LEGACY).unwrap();
    fs::write(&backup, b"another backup").unwrap();
    let request = Level::read(dir).unwrap();
    assert!(SaveWorker::open(dir, request.clone()).is_err());
    assert_eq!(fs::read(&backup).unwrap(), b"another backup");
    assert_eq!(fs::read(&level).unwrap(), LEGACY);
    assert!(!dir.join("regions").exists());
    #[cfg(unix)]
    {
        fs::remove_file(&backup).unwrap();
        std::os::unix::fs::symlink(&level, &backup).unwrap();
        assert!(SaveWorker::open(dir, request.clone()).is_err());
        assert!(backup.is_symlink());
        fs::remove_file(&backup).unwrap();
    }
    // Simulate a stop between creating the backup and committing metadata.
    fs::write(&backup, LEGACY).unwrap();
    let mut writer = SaveWorker::open(dir, request.clone()).unwrap();
    writer.save_metadata().unwrap();
    fs::write(&level, b"changed by another process").unwrap();
    assert!(writer.save_metadata().is_err());
    assert_eq!(fs::read(&level).unwrap(), b"changed by another process");
    assert_eq!(fs::read(&backup).unwrap(), LEGACY);
    drop(writer);
    fs::remove_file(&level).unwrap();
    assert!(SaveWorker::open(dir, request).is_err());
    assert!(!level.exists());
}

#[test]
fn preflight_rejects_imports_that_cannot_fit_the_expanded_schema() {
    let root = tempdir().unwrap();
    let path = root.path().join("level.dat");
    let contents = format!(
        r#"{{"seed":4,"generator_index":1,"data":"{}"}}"#,
        "x".repeat(3900)
    );
    fs::write(&path, &contents).unwrap();
    let level = Level::read(root.path()).unwrap();
    assert!(SaveWorker::open(root.path(), level).is_err());
    assert!(!root.path().join("regions").exists());
    assert!(!root.path().join("level.dat.legacy").exists());
    assert_eq!(fs::read_to_string(path).unwrap(), contents);
}

/// Synthetic v2 fixture. The uncompressed header is outside the CRC.
fn v2_region() -> Vec<u8> {
    let mut bytes = vec![0; 3 * 4096];
    for (slot, sector) in [(0, 1), (1023, 2)] {
        let mut raw = raw_record(ZIG_FILE, slot);
        raw[4] = 2;
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&raw).unwrap();
        let data = encoder.finish().unwrap();
        assert!(data.len() + 5 <= 4096);
        bytes[slot * 4..slot * 4 + 4].copy_from_slice(&[0, 0, sector, 1]);
        let start = usize::from(sector) * 4096;
        bytes[start..start + 4].copy_from_slice(&((data.len() + 1) as u32).to_be_bytes());
        bytes[start + 4] = 2;
        bytes[start + 5..start + 5 + data.len()].copy_from_slice(&data);
    }
    bytes
}

#[test]
fn legacy_region_backup_protects_both_slots_across_separate_upgrades() {
    let root = tempdir().unwrap();
    let path = root.path().join(region::filename(FIRST));
    let backup = path.with_extension("mca.legacy");
    fs::write(&path, ZIG_FILE).unwrap();
    region::write(&path, &Chunk::new(FIRST), true).unwrap();
    assert!(!backup.exists());
    let legacy = v2_region();
    fs::write(&path, &legacy).unwrap();
    let record = region::read(&path, FIRST).unwrap().unwrap();
    assert!(!record.lighting_current);
    assert!(!backup.exists());
    fs::write(&backup, ZIG_FILE).unwrap();
    assert!(region::write(&path, &record.chunk, true).is_err());
    assert_eq!(fs::read(&path).unwrap(), legacy);
    assert_eq!(fs::read(&backup).unwrap(), ZIG_FILE);
    fs::remove_file(&backup).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&path, &backup).unwrap();
        assert!(region::write(&path, &record.chunk, true).is_err());
        assert!(backup.is_symlink());
        assert_eq!(fs::read(&path).unwrap(), legacy);
        fs::remove_file(&backup).unwrap();
    }
    for pos in [FIRST, LAST] {
        let record = region::read(&path, pos).unwrap().unwrap();
        region::write(&path, &record.chunk, true).unwrap();
        assert_eq!(fs::read(&backup).unwrap(), legacy);
        assert!(region::read(&path, pos).unwrap().unwrap().lighting_current);
    }
    fs::remove_file(&path).unwrap();
    assert!(region::read(&path, FIRST).is_err());
    assert!(region::write(&path, &record.chunk, true).is_err());
    assert!(!path.exists());
    assert_eq!(fs::read(backup).unwrap(), legacy);
}
