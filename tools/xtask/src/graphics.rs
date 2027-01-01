//! Local graphics tests. Offscreen runs need only a Vulkan device. Presentation
//! gets a private, short-lived compositor and separate temporary game data.
use anyhow::{Context, Result, ensure};
use clap::ValueEnum;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command},
    time::{Duration, Instant},
};
use tempfile::TempDir;

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Suite {
    /// Bounded startup for every world, with validation enabled.
    Smoke,
    /// GPU render tests plus an actual saved edit in two processes.
    Integration,
    /// Robust buffer-access probe. Reports unsupported drivers separately.
    Robustness,
    /// Input recordings for menus, inventory, the map and developer panels.
    Ui,
    /// Repeat pointer recordings at 1080p and 1440p with scaled controls.
    Dpi,
    /// Verify the day clock, cloud movement and weather-driven sky on the GPU.
    Weather,
    /// Restore dynamic entities and check physics, tint and visibility.
    Actors,
    /// Real SDL window, VSync and swapchain recreation on private Weston.
    Presentation,
    /// Run the complete graphics suite including private presentation.
    All,
}
#[derive(Clone, Copy, Debug, ValueEnum)]
enum Compositing {
    Auto,
    Gl,
    Pixman,
}

#[derive(clap::Args)]
pub struct Args {
    #[arg(value_enum)]
    suite: Suite,
    /// Test optimized binaries.
    #[arg(long)]
    release: bool,
    #[command(flatten)]
    features: super::binary::Features,
    /// Pick the private Weston renderer. Auto selects pixman for Lavapipe.
    #[arg(long, value_enum, default_value = "auto")]
    compositor: Compositing,
    #[arg(long, default_value = "screenshots/graphics")]
    output: PathBuf,
}

const SOCKET: &str = "craftination-private";
struct Weston {
    runtime: TempDir,
    child: Child,
}
impl Weston {
    fn launch(mode: Compositing, out: &Path) -> Result<Self> {
        let runtime = tempfile::tempdir()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(runtime.path(), fs::Permissions::from_mode(0o700))?;
        }
        let driver = env::var("VK_DRIVER_FILES")
            .or_else(|_| env::var("VK_ICD_FILENAMES"))
            .unwrap_or_default();
        let cpu = driver.contains("lvp") || driver.contains("lavapipe");
        let renderer = match mode {
            Compositing::Auto if cpu => "pixman",
            Compositing::Gl | Compositing::Auto => "gl",
            Compositing::Pixman => "pixman",
        };
        let log = out.join("weston.log");
        let child = Command::new("timeout")
            .args([
                "-k",
                "5s",
                "600s",
                "weston",
                "--backend=headless",
                "--shell=kiosk",
                "--no-config",
                "--idle-time=0",
                "--width=1280",
                "--height=720",
            ])
            .arg(format!("--socket={SOCKET}"))
            .arg(format!("--renderer={renderer}"))
            .arg(format!("--log={}", log.display()))
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("XDG_RUNTIME_DIR", runtime.path())
            .spawn()
            .context("start headless Weston in the graphics shell")?;
        let mut weston = Self { runtime, child };
        let start = Instant::now();
        while !weston.runtime.path().join(SOCKET).exists() {
            ensure!(
                weston.child.try_wait()?.is_none() && start.elapsed() < Duration::from_secs(15),
                "Weston failed to start, see {}",
                log.display()
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(weston)
    }
    fn configure<'a>(&self, cmd: &'a mut Command) -> &'a mut Command {
        // The private compositor has no keyboard seat. Statically linked
        // libdecor ignores SDL's allow-libdecor hint and may try to start
        // GTK anyway. The graphics shell supplies a Cairo-only plugin path.
        if let Some(dir) = env::var_os("ZIGCRAFT_HEADLESS_DECOR") {
            cmd.env("LIBDECOR_PLUGIN_DIR", dir);
        }
        cmd.env_remove("DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env("WAYLAND_DISPLAY", SOCKET)
            .env("SDL_VIDEO_DRIVER", "wayland")
            .env("SDL_VIDEO_WAYLAND_ALLOW_LIBDECOR", "0")
            .env("ZIGCRAFT_PRIVATE_COMPOSITOR", "1")
            .env("XDG_RUNTIME_DIR", self.runtime.path())
    }
}
impl Drop for Weston {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            // GNU timeout forwards SIGTERM to the private compositor group.
            let _ = Command::new("kill")
                .arg("-TERM")
                .arg(self.child.id().to_string())
                .status();
        }
        let _ = self.child.wait();
    }
}

fn isolate(cmd: &mut Command) -> &mut Command {
    cmd.env_remove("ZIGCRAFT_SAVE_DIR")
        .env_remove("ZIGCRAFT_SMOKE_FRAMES")
        .env_remove("ZIGCRAFT_UI")
        .env_remove("ZIGCRAFT_DATA_DIR")
        .env("SDL_AUDIO_DRIVER", "dummy")
        .env("VK_LAYER_VALIDATE_SYNC", "1")
}

impl Args {
    fn tests(&self, name: &str, filter: Option<&str>, weston: Option<&Weston>) -> Result<()> {
        let mut cmd = Command::new("timeout");
        isolate(&mut cmd)
            .args(["-k", "10s", "450s"])
            .arg(env!("CARGO"))
            .args(["test", "--locked", "-p", "zc-vulkan", "--test", name]);
        if self.release {
            cmd.arg("--release");
        }
        if let Some(display) = weston {
            display.configure(&mut cmd);
        }
        cmd.args(["--", "--ignored", "--nocapture", "--test-threads=1"]);
        if let Some(test) = filter {
            cmd.args(["--exact", test]);
        }
        // Check the child test itself. A clean compositor shutdown alone says
        // nothing about whether a client initialized a swapchain successfully.
        let result = cmd.output().with_context(|| format!("start {cmd:?}"))?;
        let stdout = String::from_utf8_lossy(&result.stdout);
        let stderr = String::from_utf8_lossy(&result.stderr);
        print!("{stdout}");
        eprint!("{stderr}");
        ensure!(
            result.status.success()
                && stdout.contains("test result: ok.")
                && !stdout.contains("test result: ok. 0 passed"),
            "GPU suite {name} did not pass"
        );
        Ok(())
    }
    fn smoke(&self, app: &Path, root: &Path) -> Result<()> {
        for world in ["normal", "overworld-v2", "test", "flat", "continents"] {
            let mut cmd = super::offscreen(app, root, true);
            let log = root.join("flat-visibility.log");
            if world == "flat" {
                cmd.env("RUST_LOG", "info")
                    .env("ZIGCRAFT_DIAGNOSE_REGION", "0,0,0,0")
                    .arg("--log-file")
                    .arg(&log);
            }
            super::run(
                isolate(&mut cmd)
                    .args([
                        "--preset",
                        "low",
                        "--width",
                        "960",
                        "--height",
                        "540",
                        "--render-distance",
                        "3",
                        "--auto-world",
                        world,
                        "--settle",
                        "--screenshot-frame",
                        "12",
                        "--screenshot-path",
                    ])
                    .arg(self.output.join(format!("smoke-{world}.png"))),
            )?;
            if world == "flat" {
                let log = fs::read_to_string(log)?;
                for label in ["DIAGNOSE_CHUNK (0,0)", "DIAGNOSE_VISIBILITY", "CPU_CULL"] {
                    ensure!(log.contains(label), "flat smoke missing {label} diagnostic");
                }
            }
        }
        Ok(())
    }
    fn recording(
        &self,
        app: &Path,
        root: &Path,
        name: &str,
        world: &str,
        preset: &str,
        checks: &[(&str, &str, bool)],
    ) -> Result<()> {
        let out = self.output.join(name);
        fs::create_dir_all(&out)?;
        super::run(
            super::offscreen(app, root, true)
                .args([
                    "--preset",
                    preset,
                    "--auto-world",
                    world,
                    "--width",
                    "960",
                    "--height",
                    "540",
                    "--render-distance",
                    "2",
                    "--replay-output",
                ])
                .arg(&out)
                .arg("--replay")
                .arg(format!("tests/replays/{name}.json")),
        )?;
        for &(a, b, same) in checks {
            let result = super::images::compare(
                &out.join(format!("{a}.png")),
                &out.join(format!("{b}.png")),
                None,
            )?;
            let pixels = u64::from(result.width) * u64::from(result.height);
            ensure!(
                if same {
                    result.differing_pixels == 0
                } else {
                    result.over_threshold > pixels / 100
                },
                "unexpected {name} image change {a} to {b} ({result:?})"
            );
        }
        println!("Verified {} image pairs for {name}", checks.len());
        Ok(())
    }

    fn ui(&self, app: &Path, root: &Path, scale: f32) -> Result<()> {
        let width = (1280. * scale) as u32;
        let height = (720. * scale) as u32;
        for (name, options) in [
            ("menu", &[][..]),
            ("hud", &["--auto-world", "normal", "--seed", "4242"][..]),
            (
                "hud-rmlui",
                &["--auto-world", "normal", "--seed", "4242", "--ui", "rmlui"][..],
            ),
            ("inspector", &["--auto-world", "normal"][..]),
            ("basic-inspector", &["--auto-world", "flat"][..]),
            ("probe", &["--auto-world", "flat"][..]),
            ("menu-rmlui", &["--ui", "rmlui"][..]),
            ("continents-menu", &[][..]),
            ("continents-menu-rmlui", &["--ui", "rmlui"][..]),
            ("keyboard", &[][..]),
            ("keyboard-rmlui", &["--ui", "rmlui"][..]),
        ] {
            if name == "basic-inspector" && !self.features.no_default_features {
                continue;
            }
            if name.ends_with("-rmlui") && !self.features.rmlui {
                continue;
            }
            let file = match name {
                "keyboard-rmlui" => "keyboard",
                "hud-rmlui" => "hud",
                _ => name,
            };
            let mut recording = PathBuf::from(format!("tests/replays/{file}.json"));
            let mut output = self.output.join(name);
            if scale != 1. {
                if !matches!(file, "menu" | "menu-rmlui" | "hud" | "basic-inspector") {
                    continue;
                }
                let mut data: Vec<serde_json::Value> =
                    serde_json::from_slice(&fs::read(&recording)?)?;
                for step in &mut data {
                    for key in ["click", "pointer"] {
                        if let Some(points) = step.get_mut(key).and_then(|p| p.as_array_mut()) {
                            for p in points {
                                *p = (p.as_f64().context("invalid pointer")? * f64::from(scale))
                                    .into();
                            }
                        }
                    }
                }
                recording = root.join(format!("{name}-{height}.json"));
                fs::write(&recording, serde_json::to_vec(&data)?)?;
                output = self.output.join(format!("{name}-{height}"));
            }
            // Allow startup and shutdown around the five-minute UI replay limit.
            let mut cmd = super::offscreen_with_timeout(app, root, true, "360s");
            super::run(
                isolate(&mut cmd)
                    .args(["--preset", "medium", "--render-distance", "5"])
                    .arg("--width")
                    .arg(width.to_string())
                    .arg("--height")
                    .arg(height.to_string())
                    .arg("--ui-scale")
                    .arg(scale.to_string())
                    .args(options)
                    .arg("--ui-replay")
                    .arg(recording)
                    .arg("--replay-output")
                    .arg(&output),
            )?;
            let captures: &[&str] = if file == "hud" {
                &["bright", "dark", "busy", "grid", "drop", "returned"]
            } else if name.starts_with("continents-menu") {
                &["terrain", "review", "world"]
            } else if name.starts_with("menu") {
                &[
                    "home",
                    "settings",
                    "world",
                    "inventory",
                    "map",
                    "rename",
                    "renamed",
                    "reopened",
                    "delete",
                    "deleted",
                ]
            } else {
                &[]
            };
            for label in captures {
                let path = output.join(format!("{label}.png"));
                ensure!(
                    image::image_dimensions(&path)? == (width, height),
                    "unexpected dimensions in {}",
                    path.display()
                );
            }
        }
        Ok(())
    }
    fn present(&self, app: &Path, root: &Path) -> Result<()> {
        let display = Weston::launch(self.compositor, &self.output)?;
        self.tests("presentation", None, Some(&display))?;
        let mut cmd = Command::new("timeout");
        display.configure(isolate(&mut cmd));
        super::run(
            cmd.args(["-k", "10s", "120s"])
                .arg(app)
                .args([
                    "--defaults",
                    "--auto-world",
                    "flat",
                    "--preset",
                    "low",
                    "--render-distance",
                    "2",
                    "--window-no-focus",
                    "--frames",
                    "40",
                    "--validation",
                    "--width",
                    "800",
                    "--height",
                    "450",
                    "--data-dir",
                ])
                .arg(root),
        )?;
        // Verify that an unavailable sound device still permits creating a
        // world, pausing, resuming and closing the actual game. A normal
        // offscreen replay skips SDL audio initialization entirely.
        let log = root.join("missing-audio.log");
        let mut cmd = Command::new("timeout");
        display.configure(isolate(&mut cmd));
        super::run(
            cmd.env("SDL_AUDIO_DRIVER", "craftination-unavailable")
                .env("RUST_LOG", "info")
                .args(["-k", "10s", "150s"])
                .arg(app)
                .args([
                    "--window",
                    "--window-no-focus",
                    "--validation",
                    "--preset",
                    "low",
                    "--render-distance",
                    "3",
                    "--ui-replay",
                    "tests/replays/keyboard.json",
                    "--log-file",
                ])
                .arg(&log),
        )?;
        let log = fs::read_to_string(&log)?;
        ensure!(
            log.contains("audio disabled"),
            "missing device did not exercise the audio fallback"
        );
        ensure!(
            log.lines()
                .any(|line| line.contains("session ended") && line.contains("presented=true")),
            "keyboard recording did not finish in the presentation path"
        );
        Ok(())
    }
}

fn check_seam_edits(live: &Path) -> Result<()> {
    // Each pair of 24x24 patches straddles x=16 on the floor or ceiling.
    // Placement and opening brighten both sides; the reverse edits darken them.
    for (before, after, x, rows, direction) in [
        ("before", "lit", 690, [215, 290], 1.),
        ("east-lit", "removed", 245, [300, 390], -1.),
        ("roof", "open", 480, [270, 356], 1.),
        ("hole", "closed", 480, [245, 337], -1.),
    ] {
        let sample = |name: &str| super::images::seam_luminance(&live.join(name), x, rows);
        let start = sample(&format!("{before}.png"))?;
        let end = sample(&format!("{after}.png"))?;
        ensure!(
            (0..2).all(|i| (end[i] - start[i]) * direction > 0.01),
            "{after} did not relight both sides: {start:?} to {end:?}"
        );
        let mut crossed = [0u32; 2];
        let mut previous = start;
        for tick in 1..=30 {
            let current = if tick == 30 {
                end
            } else {
                sample(&format!("{after}.png.{tick:02}.png"))?
            };
            for side in 0..2 {
                if crossed[side] == 0
                    && (current[side] - (end[side] + start[side]) * 0.5) * direction >= 0.
                {
                    crossed[side] = tick;
                }
                ensure!(
                    (current[side] - previous[side]) * direction >= -0.005
                        && (end[side] - current[side]) * direction >= -0.005,
                    "{after} tick {tick} side {side} flashed: {previous:?} to {current:?}, expected {end:?}"
                );
            }
            previous = current;
        }
        // A worker may finish just after the frame budget was drained.
        ensure!(
            crossed[0].abs_diff(crossed[1]) <= 1,
            "{after} stale seam at ticks {crossed:?}"
        );
        println!("Verified {after} through 30 frames, seam transitions at ticks {crossed:?}");
    }
    Ok(())
}

pub fn run(args: Args) -> Result<()> {
    fs::create_dir_all(&args.output)?;
    let data = tempfile::tempdir()?;
    let root = data.path();
    if matches!(args.suite, Suite::Robustness) {
        return args.tests("render", Some("robust_buffer_access2"), None);
    }
    let app = args.features.build(args.release)?;
    if matches!(args.suite, Suite::Smoke | Suite::All) {
        args.smoke(&app, root)?;
    }
    if matches!(args.suite, Suite::Integration | Suite::All) {
        args.tests("render", None, None)?;
        super::saved_edit(&app, &args.output.join("saved-edit"), true)?;
        args.recording(
            &app,
            root,
            "surface-edits",
            "test",
            "low",
            &[
                ("before", "placed", false),
                ("before", "removed", true),
                ("removed", "open", false),
                ("before", "closed", true),
            ],
        )?;
        args.recording(
            &app,
            root,
            "surface-live",
            "test",
            "medium",
            &[
                ("before", "lit", false),
                ("lit", "stable", true),
                ("west", "east", false),
                ("east-lit", "removed", false),
                ("removed", "dark", true),
                ("open", "open-stable", true),
                ("closed", "closed-stable", true),
                ("clear", "overcast", false),
            ],
        )?;
        let live = args.output.join("surface-live");
        check_seam_edits(&live)?;
        let luminance =
            |name: &str| super::images::mean_luminance(&live.join(format!("{name}.png")));
        // A sixth of a block per frame moves the texture but should not
        // flash the corridor when the streaming disk changes at x=16.
        let mut previous = luminance("near")?;
        for name in [
            "stride1", "stride2", "stride3", "stride4", "stride5", "east",
        ] {
            let current = luminance(name)?;
            ensure!(
                (current - previous).abs() < 0.01,
                "seam brightness jump at {name}: {previous} to {current}"
            );
            previous = current;
        }
        let mut previous = luminance("clear")?;
        for name in ["gather", "cloudy", "overcast"] {
            let current = luminance(name)?;
            ensure!(
                current < previous,
                "expected darker frame at {name}: {previous} to {current}"
            );
            previous = current;
        }
    }
    if matches!(args.suite, Suite::Ui | Suite::All) {
        args.ui(&app, root, 1.)?;
    }
    if matches!(args.suite, Suite::Dpi) {
        for scale in [1.5, 2.] {
            args.ui(&app, root, scale)?;
        }
    }
    if matches!(args.suite, Suite::Weather | Suite::Integration | Suite::All) {
        args.recording(
            &app,
            root,
            "weather",
            "flat",
            "medium",
            &[
                ("still", "wind", false),
                ("wind", "resumed", false),
                ("resumed", "hidden", false),
                ("still", "returned", true),
                ("hidden", "clear", true),
                ("horizon", "haze", false),
                ("haze", "dynamic", false),
            ],
        )?;
    }
    if matches!(args.suite, Suite::Actors | Suite::Integration | Suite::All) {
        args.recording(
            &app,
            root,
            "actors",
            "flat",
            "low",
            &[
                ("empty", "falling", false),
                ("falling", "landed", false),
                ("landed", "tinted", false),
                ("empty", "hidden", true),
            ],
        )?;
        // Frozen sky and an out-of-reach target isolate hand motion. The
        // same material must return to its exact resting image after a miss.
        args.recording(
            &app,
            root,
            "hand",
            "flat",
            "low",
            &[
                ("equip", "rest", false),
                ("rest", "strike", false),
                ("rest", "recovered", true),
                // After each edit, look up at identical sky for peak contact.
                ("place", "break", false),
            ],
        )?;
    }
    if matches!(args.suite, Suite::Presentation | Suite::All) {
        args.present(&app, root)?;
    }
    Ok(())
}
