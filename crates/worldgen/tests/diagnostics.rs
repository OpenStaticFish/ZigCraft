use zc_worldgen::{
    OverworldRevision::V3,
    climate::{ClimateGrid, Field},
    report::{Area, TerrainReport},
};

#[test]
fn continents_stride_is_an_exact_integer() {
    let run = |step: &str| {
        std::process::Command::new(env!("CARGO_BIN_EXE_worldgen-climate-snapshot"))
            .args([
                "--generator",
                "continents",
                "--format",
                "ppm",
                "--width",
                "2",
                "--depth",
                "1",
                "--origin-x",
                "2130706431",
                "--step",
                step,
                "--output",
                "-",
            ])
            .output()
            .unwrap()
    };
    assert!(!run("1.00000001").status.success());
    // The second pixel lands exactly on i32::MAX, then one past it.
    assert!(run("16777216").status.success());
    assert!(!run("16777217").status.success());
}

#[test]
fn continents_game_map_preserves_adjacent_far_world_origins() {
    let row = |x: &str| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_worldgen-climate-snapshot"))
            .args([
                "--generator",
                "continents",
                "--format",
                "ppm",
                "--field",
                "game-map",
                "--width",
                "64",
                "--depth",
                "1",
                "--origin-x",
                x,
                "--origin-z",
                "-16777216",
                "--step",
                "1",
                "--output",
                "-",
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        output
            .stdout
            .strip_prefix(b"P6\n64 1\n255\n")
            .unwrap()
            .to_vec()
    };
    let west = row("16777220");
    let east = row("16777221");
    assert_ne!(west, east);
    assert_eq!(&west[3..], &east[..63 * 3]);
}

#[test]
fn default_climate_json_is_byte_compatible() {
    let snapshot = ClimateGrid::default().capture_revision(V3).unwrap();
    assert_eq!(snapshot.samples.len(), 128 * 128);
    let mut out = Vec::new();
    snapshot.write_json(&mut out).unwrap();
    assert_eq!(out.len(), 5194767);
    assert_eq!(crc32fast::hash(&out), 0x46ac3a47);
}

#[test]
fn fractional_step_and_negative_origin_heatmap() {
    let grid = ClimateGrid {
        origin_x: -243,
        origin_z: 512,
        width: 16,
        depth: 7,
        step: 2.5,
        reduction: 2,
        ..Default::default()
    };
    let snapshot = grid.capture_revision(V3).unwrap();
    let mut ppm = Vec::new();
    snapshot.write_ppm(&mut ppm, Field::RiverMask).unwrap();
    assert_eq!(crc32fast::hash(&ppm), 0x58f34191);
    assert_eq!(snapshot.samples[1].world_x, -240.5);
    let mut json = Vec::new();
    snapshot.write_json(&mut json).unwrap();
    let data: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert_eq!(data["samples"].as_array().unwrap().len(), 112);
    assert_eq!(data["samples"][1]["world_x"], -240.5);
    for bad in [
        ClimateGrid { step: 0., ..grid },
        ClimateGrid {
            reduction: 5,
            ..grid
        },
        ClimateGrid { depth: 0, ..grid },
        ClimateGrid {
            step: f32::NAN,
            ..grid
        },
    ] {
        assert!(bad.capture().is_err());
    }
}

#[test]
fn terrain_counts_and_role_profiles() {
    let area = Area {
        origin_x: 96,
        origin_z: 96,
        width: 129,
        depth: 4,
    };
    let report = TerrainReport::sample_revision(42, area, V3).unwrap();
    let stats = &report.statistics;
    assert_eq!(stats.biome_counts.iter().sum::<u32>(), 129 * 4);
    assert!(stats.min_height <= stats.max_height);
    assert_eq!(report.role_profiles.len(), 5);
    let mut text = Vec::new();
    report.write(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("transit: height_range=3 avg_height=66.97 avg_slope=0.13"));
    assert!(text.contains("mountain_destination: height_range=5 avg_height=69.37 avg_slope=0.20"));
    assert!(TerrainReport::sample(42, Area { width: 0, ..area }).is_err());
    assert!(
        TerrainReport::sample(
            42,
            Area {
                origin_z: i32::MAX,
                ..area
            }
        )
        .is_err()
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "use --release for full 1.3M-column survey")]
fn all_default_reports_are_byte_compatible() {
    // The full 1.3 million column survey is intentionally kept out of debug
    // builds. Debug exercises the same algorithm on a region spanning two tiles.
    let mut text = Vec::new();
    for (i, seed) in zc_worldgen::report::REPRESENTATIVE_SEEDS
        .into_iter()
        .enumerate()
    {
        if i > 0 {
            text.push(b'\n');
        }
        TerrainReport::sample_revision(seed, Area::default(), V3)
            .unwrap()
            .write(&mut text)
            .unwrap();
    }
    assert_eq!(text.len(), 5816);
    assert_eq!(crc32fast::hash(&text), 0xeca50435);
}

#[test]
fn climate_cli_covers_every_original_heatmap_field() {
    // Captured through worldgen-climate-snapshot at 6346dc24.
    for (field, expected) in [
        ("temperature", 0xf9792579),
        ("humidity", 0xc5e46a60),
        ("continentalness", 0x9327aea4),
        ("erosion", 0xe35a4e08),
        ("ruggedness", 0x67653a21),
        ("river_mask", 0xd64a2131),
        ("ridge_mask", 0xe859e70b),
        ("cave_region", 0x511dbd86),
        ("elevation", 0xa2e1ce4a),
        ("height", 0x0167cff6),
    ] {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_worldgen-climate-snapshot"))
            .arg("--legacy")
            .args([
                "--seed",
                "18446744073709551615",
                "--origin-x",
                "-812",
                "--origin-z",
                "2143",
            ])
            .args([
                "--width",
                "27",
                "--depth",
                "13",
                "--step",
                "11.25",
                "--reduction",
                "1",
            ])
            .args(["--format", "ppm", "--field", field, "--output", "-"])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{field} failed with {:?}",
            output.stderr
        );
        assert_eq!(crc32fast::hash(&output.stdout), expected, "{field}");
    }
}

#[test]
fn fractional_large_coordinates_and_reduced_octaves() {
    for (reduction, expected) in [(0, 0x2e3593c6), (1, 0x5e99f748), (2, 0xb59aadfd)] {
        let snapshot = ClimateGrid {
            seed: 1337,
            origin_x: -7000,
            origin_z: -11000,
            width: 41,
            depth: 21,
            step: 842.0833,
            reduction,
        }
        .capture_revision(V3)
        .unwrap();
        let mut json = Vec::new();
        snapshot.write_json(&mut json).unwrap();
        assert_eq!(crc32fast::hash(&json), expected, "reduction {reduction}");
    }
}

#[test]
fn report_cli_rounds_half_up_like_the_original() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_worldgen-report"))
        .arg("--legacy")
        .args([
            "--seed",
            "12345",
            "--origin-x",
            "-80",
            "--origin-z",
            "-40",
            "--width",
            "8",
            "--depth",
            "1",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = std::str::from_utf8(&output.stdout).unwrap();
    assert!(text.contains("height: min=65 max=66 avg=65.13\n"));
}
