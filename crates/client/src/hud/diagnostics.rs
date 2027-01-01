//! The keyboard readouts use the same data in the basic HUD and ImGui.
use crate::Play;
use std::fmt::Write;
use zc_meshing::Tiles;
use zc_renderer::{Stats, Timings};
use zc_voxel::{BlockPos, ChunkPos, PackedLight, RayHit};
use zc_world::WorldStats;

pub(crate) fn player(play: &Play) -> String {
    let eye = play.game.eye();
    let pos = BlockPos::from_point(eye);
    let chunk = pos.chunk();
    let role = play.world.generator().region_role(pos.x, pos.z);
    let env = &play.game.environment;
    let minutes = (env.clock.hours() * 60.) as u32;
    format!(
        "XYZ  {:.1}  {:.1}  {:.1}\nPlayer chunk  {}, {}\n{:02}:{:02}   Sun {:.0}%   Role {:?}",
        eye.x,
        eye.y,
        eye.z,
        chunk.x,
        chunk.z,
        minutes / 60,
        minutes % 60,
        env.snapshot().sky.sun_intensity * 100.,
        role,
    )
}

pub(crate) fn streaming(s: &WorldStats, renderer: &Stats) -> String {
    format!(
        "{} ready   {} resident   {} visible\nGen {}   Light {}   Mesh {}\nUploads {}   Saves {}   Jobs {}",
        s.ready,
        s.resident,
        renderer.chunks_visible,
        s.gen_queue,
        s.light_queue,
        s.mesh_queue,
        s.upload_queue,
        s.save_queue,
        s.in_flight,
    )
}

fn terrain(stats: &Stats) -> String {
    format!(
        "Chunks {}/{} visible   {} culled\nTerrain vertices {}",
        stats.chunks_visible,
        stats.chunks_total,
        stats.chunks_total.saturating_sub(stats.chunks_visible),
        stats.terrain_vertices
    )
}

pub(crate) fn chunks(play: &Play, pos: ChunkPos, s: &WorldStats, renderer: &Stats) -> String {
    let region = pos.region();
    let generator = play.world.generator();
    format!(
        "Chunk {}, {}   Region {}, {}\n{}   seed {}\n{}\nMissing {}   Generating {}\nDirty {}   Meshing {}   Waiting {}\n{}\n{:.1} MiB   Radius {} / {}",
        pos.x,
        pos.z,
        region.x,
        region.z,
        generator.id().name(),
        generator.seed(),
        terrain(renderer),
        s.gen_queue.saturating_sub(s.generating),
        s.generating,
        s.mesh_queue,
        s.meshing,
        s.mesh_queue.saturating_sub(s.meshing),
        streaming(s, renderer),
        s.bytes as f64 / 1048576.,
        s.active_distance,
        s.requested_distance,
    )
}

pub(crate) fn timings(
    s: &WorldStats,
    stats: &Stats,
    gpu: Option<&Timings>,
    timestamps: bool,
) -> String {
    let mut text = match gpu {
        Some(gpu) => {
            let mut text = format!("GPU #{}   {:.2} ms   Passes (ms)", gpu.frame, gpu.total_ms);
            for (i, (pass, ms)) in gpu.passes.iter().enumerate() {
                let gap = if i % 2 == 0 { "\n" } else { "  " };
                write!(text, "{gap}{:<10}{ms:>6.2}", format!("{pass:?}")).unwrap();
            }
            if let Some((pass, ms)) = gpu.passes.iter().max_by(|a, b| a.1.total_cmp(&b.1)) {
                write!(text, "\nSlowest   {pass:?}   {ms:.2} ms").unwrap();
            }
            text
        }
        None if timestamps => "GPU timestamps pending".into(),
        None => "GPU timestamps unavailable".into(),
    };
    write!(
        text,
        "\n{}\nGen {}   Mesh {}   Upload {}\n{} draws   {:.0}% scale   {} shaders\n{} buffers   {:.1} MiB\n{} images    {:.1} MiB",
        terrain(stats), s.gen_queue, s.mesh_queue, s.upload_queue, stats.draw_calls,
        stats.resolution_scale * 100., stats.shader_count, stats.buffer_count,
        stats.buffer_bytes as f64 / 1048576., stats.texture_count,
        stats.texture_bytes as f64 / 1048576.,
    ).unwrap();
    text
}

fn light(value: Option<PackedLight>) -> String {
    match value {
        None => "unavailable".into(),
        Some(light) => {
            let [r, g, b] = light.rgb();
            format!(
                "sky {}   block {}   RGB {r} {g} {b}",
                light.sky(),
                light.block()
            )
        }
    }
}

pub(crate) fn target(play: &Play, hit: RayHit, tiles: &Tiles, pack: &str) -> String {
    let block = hit.block.def();
    let pos = hit.pos;
    let face = pos.neighbor(hit.face);
    let [top, bottom, side] = tiles[hit.block.raw() as usize];
    let pack = if pack.is_empty() { "default" } else { pack };
    format!(
        "XYZ  {}  {}  {}   {:?}\nTarget   {}\nFace  {}  {}  {}\nFace light   {}\nTiles   top {top}   bottom {bottom}   side {side}\nPack   {pack}   /   {}",
        pos.x,
        pos.y,
        pos.z,
        hit.face,
        light(play.world.debug_light(pos)),
        face.x,
        face.y,
        face.z,
        light(play.world.debug_light(face)),
        block.texture(hit.face)
    )
}

/// Without the optional inspector, retain the keyboard readouts. These
/// labels never acquire pointer focus or inject events into the game.
#[cfg(not(feature = "imgui"))]
pub(crate) fn readout(ctx: &egui::Context, anchor: egui::Align2, text: String) {
    use egui::{Align2, Color32, FontId, vec2};
    let paint = super::painter(ctx);
    let galley = paint.layout_no_wrap(text, FontId::monospace(13.), Color32::WHITE);
    let mut screen = ctx.content_rect().shrink(13.);
    if anchor == Align2::RIGHT_BOTTOM {
        screen.max.y -= 72.;
    }
    let rect = anchor.align_size_within_rect(galley.size(), screen);
    paint.rect_filled(
        rect.expand2(vec2(7., 5.)),
        4,
        Color32::from_black_alpha(180),
    );
    paint.galley(rect.min, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Settings;
    use zc_voxel::{BlockId, Face, GeneratorId};
    use zc_world::WorldConfig;

    #[test]
    fn timing_overlay_keeps_odd_pass_and_distinguishes_unavailable_measurements() {
        use zc_renderer::Pass;
        let world = WorldStats::default();
        let stats = Stats {
            chunks_total: 10,
            chunks_visible: 7,
            buffer_count: 4,
            buffer_bytes: 3 << 20,
            ..Default::default()
        };
        let gpu = Timings {
            passes: vec![(Pass::Shadow(3), 0.75), (Pass::Opaque, 1.), (Pass::Ui, 0.)],
            ..Default::default()
        };
        let text = timings(&world, &stats, Some(&gpu), true);
        assert!(text.contains("Shadow(3)") && text.contains("Opaque"));
        assert!(text.contains("\nUi") && text.contains("0.00\nSlowest   Opaque"));
        assert!(text.contains("7/10 visible   3 culled"));
        assert!(text.contains("4 buffers   3.0 MiB"));
        assert!(timings(&world, &stats, None, true).contains("pending"));
        assert!(timings(&world, &stats, None, false).contains("unavailable"));
    }

    #[test]
    fn player_readout_keeps_evicted_continents_plans_cold() {
        let play = Play::open(
            WorldConfig {
                generator: GeneratorId::Continents,
                seed: 42,
                workers: 1,
                ..Default::default()
            },
            &Settings::default(),
            [[0; 3]; 256],
            None,
        )
        .unwrap();
        assert!(play.world.chunk(play.game.center()).is_some());
        let atlas = play.world.generator().continents().unwrap();
        atlas.clear_plans();
        assert!(player(&play).contains("Role Destination"));
        assert_eq!(atlas.cache_bytes(), 0);
    }

    #[test]
    fn inspect_uses_active_tiles_and_differentiates_missing_from_dark() {
        let mut tiles = [[0; 3]; 256];
        tiles[BlockId::GRASS.raw() as usize] = [7, 19, 5];
        let play = Play::open(
            WorldConfig {
                generator: GeneratorId::Flat,
                workers: 1,
                render_distance: 1,
                ..Default::default()
            },
            &Settings::default(),
            tiles,
            None,
        )
        .unwrap();
        let hit = RayHit {
            pos: BlockPos::new(3, 64, 7),
            face: Face::Top,
            block: BlockId::GRASS,
            distance: 2.5,
        };
        let info = target(&play, hit, &tiles, "example");
        assert!(info.contains("Target   sky"));
        assert!(info.contains("Face  3  65  7"));
        assert!(info.contains("Face light   sky"));
        assert!(info.contains("top 7   bottom 19   side 5"));
        assert!(info.contains("Pack   example"));
        assert_eq!(light(None), "unavailable");
        assert_eq!(
            light(Some(PackedLight::new(10, 1, 12, 4))),
            "sky 10   block 12   RGB 1 12 4"
        );
        let player = player(&play);
        assert!(player.contains("12:00"));
        assert!(player.contains("Role Transit"));
        let counts = WorldStats {
            gen_queue: 12,
            generating: 3,
            mesh_queue: 5,
            meshing: 2,
            ..Default::default()
        };
        let info = chunks(&play, ChunkPos::new(-1, -1), &counts, &Stats::default());
        assert!(info.contains("Region -1, -1"));
        assert!(info.contains("Missing 9   Generating 3"));
        assert!(info.contains("Dirty 5   Meshing 2   Waiting 3"));
    }
}
