#![cfg(feature = "native")]
//! Exercise the real native parser, font, layout engine, input and renderer
//! callbacks. The recording backend needs no window, GPU, or Vulkan loader.

use std::{fs, path::Path, sync::Mutex};

static GLOBAL: Mutex<()> = Mutex::new(());
use zc_platform::{ButtonId, InputEvent, InputFrame, PadButton};
use zc_renderer::{Renderer, TextureId, Ui, recording::Recorder};
use zc_rmlui::{Action, Modal, Page, RmlUi, Row, Setting, WorldRow};

fn row() -> Row {
    Row {
        title: "Ocean & Forest".into(),
        detail: "Terrain <default>".into(),
    }
}

fn world() -> WorldRow {
    WorldRow {
        name: "A & B".into(),
        terrain: "Flat".into(),
        seed: u64::MAX,
        last_played: "just now".into(),
    }
}

fn create(step: usize, name: &str) -> Page {
    Page::Create {
        step,
        name: name.into(),
        seed: String::new(),
        terrains: vec![row()],
        selected: 0,
    }
}

#[test]
fn cancelled_settings_click_replaces_keyboard_focus_on_quit() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut input = InputFrame::default();
    input.button(ButtonId::Key(0x4000_0052), true);
    input.button(ButtonId::Key(0x4000_0052), false);
    input.pointer = [210., 351.].into();
    input.button(ButtonId::Mouse(1), true);
    input.pointer = [800., 286.].into();
    input.button(ButtonId::Mouse(1), false);
    let mut render = |input: &InputFrame| {
        runtime
            .render(&Page::Home, input, None, &mut renderer, &mut Ui::default())
            .unwrap()
    };
    assert!(render(&input).is_empty());
    input.begin();
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(&input), [Action::Settings]);
    runtime.shutdown(&mut renderer);
}

#[test]
fn library_confirm_opens_selected_world_and_selects_other_rows() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut input = InputFrame::default();
    let mut render = |selected, input: &InputFrame| {
        let page = Page::Library {
            worlds: vec![
                world(),
                WorldRow {
                    name: "Second".into(),
                    ..world()
                },
            ],
            selected: Some(selected),
            modal: None,
        };
        runtime
            .render(&page, input, None, &mut renderer, &mut Ui::default())
            .unwrap()
    };
    render(0, &input);
    input.pointer = [240., 295.].into();
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    assert_eq!(render(0, &input), [Action::Select(0)]);
    input.begin();
    input.button(ButtonId::Key(13), true);
    input.button(ButtonId::Key(13), false);
    assert_eq!(render(0, &input), [Action::PlayWorld]);
    // The client consumes Down and passes the updated selection to RmlUi.
    input.begin();
    render(1, &input);
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(1, &input), [Action::PlayWorld]);
    input.begin();
    input.button(ButtonId::Key(13), false);
    input.button(ButtonId::Key(9), true);
    input.button(ButtonId::Key(9), false);
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(1, &input), [Action::Select(0)]);
    input.begin();
    input.button(ButtonId::Key(13), false);
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(1, &input), [Action::Select(0), Action::PlayWorld]);
    runtime.shutdown(&mut renderer);
}

#[test]
fn controller_traverses_pause_and_long_library_selection_scrolls_into_view() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut input = InputFrame::default();
    for key in [PadButton::Down, PadButton::Down, PadButton::South] {
        input.button(ButtonId::Pad(key), true);
        input.button(ButtonId::Pad(key), false);
    }
    let mut ui = Ui::default();
    assert_eq!(
        runtime
            .render(&Page::Paused, &input, None, &mut renderer, &mut ui)
            .unwrap(),
        [Action::Settings]
    );
    input.begin();
    let mut worlds = vec![world(); 30];
    worlds[29].name = "W".repeat(64);
    let page = Page::Library {
        worlds,
        selected: Some(29),
        modal: None,
    };
    runtime
        .render(&page, &input, None, &mut renderer, &mut ui)
        .unwrap();
    // Click the bottom visible row, rather than merely asserting model state.
    input.pointer = [280., 520.].into();
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    assert_eq!(
        runtime
            .render(&page, &input, None, &mut renderer, &mut ui)
            .unwrap(),
        [Action::Select(29)]
    );
    runtime.shutdown(&mut renderer);
}

// At 420×360 the kicker is hidden. Only the active value draws mint
// glyphs in the fixed header above the scrolling content.
fn compact_header_vertices(ui: &Ui) -> usize {
    let mint = zc_renderer::UiVertex::linear_rgba([162, 233, 174, 255]);
    ui.vertices
        .iter()
        .filter(|v| v.color == mint && v.position[1] < 52.)
        .count()
}

#[test]
fn compact_appearance_headers_identify_offscreen_selections() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [420, 360],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    for packs in [true, false] {
        let mut header = |title: &str| {
            let mut rows = vec![row(); 24];
            rows[23].title = title.into();
            let status = format!("Active: {title}");
            let selected = Some(23);
            let page = if packs {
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
            };
            let mut ui = Ui::default();
            runtime
                .render(&page, &InputFrame::default(), None, &mut renderer, &mut ui)
                .unwrap();
            compact_header_vertices(&ui)
        };
        let short = header("Dawn");
        assert!(
            short > 0 && header("Winter sunset") > short,
            "packs: {packs}"
        );
    }
    runtime.shutdown(&mut renderer);
}

#[test]
fn compact_details_show_changed_generator_and_preserve_long_seed_pastes() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [420, 360],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut input = InputFrame::default();
    let mut render = |step, selected, input: &InputFrame| {
        let page = Page::Create {
            step,
            selected,
            name: "Hill".into(),
            seed: String::new(),
            terrains: vec![
                Row {
                    title: "Flat".into(),
                    ..row()
                },
                row(),
            ],
        };
        let mut ui = Ui::default();
        let actions = runtime
            .render(&page, input, None, &mut renderer, &mut ui)
            .unwrap();
        (actions, compact_header_vertices(&ui))
    };
    let (_, flat) = render(0, 0, &input);
    render(1, 1, &input);
    let (_, forest) = render(0, 1, &input);
    assert!(flat > 0 && forest > flat, "header: {flat} -> {forest}");

    input.button(ButtonId::Key(9), true);
    input.button(ButtonId::Key(9), false);
    let paste = "🌲".repeat(300);
    input.push(InputEvent::Text(paste.clone()));
    assert_eq!(render(0, 1, &input).0, [Action::Seed(paste)]);
    runtime.shutdown(&mut renderer);
}

#[test]
fn confirm_on_current_terrain_advances_the_wizard() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut input = InputFrame::default();
    let mut render = |step, input: &InputFrame| {
        runtime
            .render(
                &create(step, "Hill"),
                input,
                None,
                &mut renderer,
                &mut Ui::default(),
            )
            .unwrap()
    };
    render(1, &input);
    input.pointer = [340., 300.].into();
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    assert_eq!(render(1, &input), [Action::Select(0)]);
    input.begin();
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(1, &input), [Action::Continue]);
    input.begin();
    input.button(ButtonId::Key(13), false);
    render(2, &input);
    input.begin();
    input.button(ButtonId::Key(13), true);
    assert_eq!(render(2, &input), [Action::Continue]);
    runtime.shutdown(&mut renderer);
}

#[test]
fn tab_stays_in_dialog_and_adjustment_survives_refresh() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut activate = |page: &Page, tabs: usize, reverse: bool| {
        let mut input = InputFrame::default();
        if reverse {
            input.button(ButtonId::Key(0x4000_00e1), true);
        }
        for key in std::iter::repeat_n(9, tabs).chain([13]) {
            input.button(ButtonId::Key(key), true);
            input.button(ButtonId::Key(key), false);
        }
        runtime
            .render(page, &input, None, &mut renderer, &mut Ui::default())
            .unwrap()
    };
    let dialog = Page::Library {
        worlds: vec![world()],
        selected: Some(0),
        modal: Some(Modal::Delete),
    };
    assert_eq!(activate(&dialog, 1, true), [Action::Confirm]);
    assert_eq!(activate(&dialog, 1, false), [Action::Cancel]);
    let settings = |value: &str| Page::Settings {
        dirty: value != "8",
        tab: 0,
        rows: vec![Setting {
            title: "Distance".into(),
            detail: "Chunks".into(),
            value: value.into(),
            toggle: false,
            active: (value != "8").then(|| "8".into()),
        }],
    };
    assert_eq!(activate(&settings("8"), 8, false), [Action::Adjust(0, 1)]);
    assert_eq!(activate(&settings("9"), 0, false), [Action::Adjust(0, 1)]);
    let mut input = InputFrame::default();
    input.pointer = [1100., 200.].into();
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    for key in [9, 13] {
        input.button(ButtonId::Key(key), true);
        input.button(ButtonId::Key(key), false);
    }
    let actions = runtime
        .render(
            &settings("9"),
            &input,
            None,
            &mut renderer,
            &mut Ui::default(),
        )
        .unwrap();
    assert_eq!(actions, [Action::Tab(5)]);
    runtime.shutdown(&mut renderer);
}

#[test]
fn invalid_names_show_feedback_without_losing_text_focus() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    let mut ui = Ui::default();
    let warning = zc_renderer::UiVertex::linear_rgba([255, 174, 150, 255]);
    // The library also has danger buttons behind the rename dialog.
    let warning_vertices = |ui: &Ui| ui.vertices.iter().filter(|v| v.color == warning).count();
    for rename in [false, true] {
        let page = |name: &str| {
            if rename {
                Page::Library {
                    worlds: vec![world()],
                    selected: Some(0),
                    modal: Some(Modal::Rename(name.into())),
                }
            } else {
                create(0, name)
            }
        };
        let mut input = InputFrame::default();
        ui.clear();
        runtime
            .render(&page(""), &input, None, &mut renderer, &mut ui)
            .unwrap();
        let invalid = warning_vertices(&ui);
        input.push(InputEvent::Text("Oak".into()));
        let actions = runtime
            .render(&page(""), &input, None, &mut renderer, &mut ui)
            .unwrap();
        assert_eq!(
            actions,
            [if rename {
                Action::RenameText("Oak".into())
            } else {
                Action::Name("Oak".into())
            }]
        );
        ui.clear();
        input.begin();
        runtime
            .render(&page("Oak"), &input, None, &mut renderer, &mut ui)
            .unwrap();
        assert!(invalid > warning_vertices(&ui), "rename: {rename}");
    }
    runtime.shutdown(&mut renderer);
}

#[test]
fn home_tab_uses_shift_at_keydown() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    for (reverse, expected) in [(true, Action::Exit), (false, Action::Settings)] {
        let mut runtime = RmlUi::new(&assets).unwrap();
        let mut input = InputFrame::default();
        let shift = ButtonId::Key(0x4000_00e1);
        if reverse {
            input.button(shift, true);
        }
        input.button(ButtonId::Key(9), true);
        input.button(ButtonId::Key(9), false);
        input.button(shift, !reverse);
        input.button(ButtonId::Key(13), true);
        let actions = runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut Ui::default())
            .unwrap();
        assert_eq!(actions, [expected]);
        runtime.shutdown(&mut renderer);
    }
}

#[test]
fn all_documents_and_native_input_survive_session_restart() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder {
        size: [1280, 720],
        ..Default::default()
    });
    let mut runtime = RmlUi::new(&assets).unwrap();
    assert!(RmlUi::new(&assets).is_err());
    let mut ui = Ui::default();
    let mut input = InputFrame::default();
    let mut render = |page: &Page, input: &InputFrame| {
        ui.clear();
        let actions = runtime
            .render(page, input, None, &mut renderer, &mut ui)
            .unwrap();
        assert!(!ui.vertices.is_empty(), "missing geometry for {page:?}");
        assert!(
            ui.batches.iter().any(|b| b.texture != TextureId::WHITE),
            "missing glyphs for {page:?}"
        );
        assert!(ui.batches.iter().all(|b| b.count % 3 == 0));
        actions
    };
    assert!(render(&Page::Home, &input).is_empty());
    // Hit Play using framebuffer coordinates.
    input.pointer = [210., 286.].into();
    input.button(ButtonId::Mouse(1), true);
    input.button(ButtonId::Mouse(1), false);
    assert_eq!(render(&Page::Home, &input), [Action::Play]);
    input.begin();
    for key in [9, 13] {
        input.button(ButtonId::Key(key), true);
        input.button(ButtonId::Key(key), false);
    }
    assert_eq!(render(&Page::Home, &input), [Action::Settings]);
    input.begin();
    render(
        &Page::Settings {
            dirty: false,
            tab: 0,
            rows: vec![],
        },
        &input,
    );
    input.button(ButtonId::Key(13), true);
    input.button(ButtonId::Key(13), false);
    assert_eq!(render(&Page::Home, &input), [Action::Settings]);
    input.begin();
    assert!(render(&create(0, ""), &input).is_empty());
    input.push(InputEvent::Text("Brick".into()));
    input.button(ButtonId::Key(13), true);
    input.button(ButtonId::Key(13), false);
    assert_eq!(
        render(&create(0, ""), &input),
        [Action::Name("Brick".into()), Action::Continue]
    );
    input.begin();
    // SDL left arrow. Check that echoing the model preserved the caret and
    // that the key isn't accidentally classified as an F-key by the bridge.
    input.button(ButtonId::Key(0x4000_0050), true);
    input.button(ButtonId::Key(0x4000_0050), false);
    input.push(InputEvent::Text("s".into()));
    assert_eq!(
        render(&create(0, "Brick"), &input),
        [Action::Name("Bricsk".into())]
    );
    input.begin();
    for page in [
        create(1, "Brick"),
        create(2, "Brick"),
        Page::Library {
            worlds: vec![world()],
            selected: Some(0),
            modal: None,
        },
        Page::Library {
            worlds: vec![world()],
            selected: Some(0),
            modal: Some(Modal::Rename("Brick".into())),
        },
        Page::Library {
            worlds: vec![world()],
            selected: Some(0),
            modal: Some(Modal::Delete),
        },
        Page::Library {
            worlds: vec![world()],
            selected: Some(0),
            modal: Some(Modal::Clear),
        },
        Page::Library {
            worlds: vec![],
            selected: None,
            modal: Some(Modal::Error("Try again <later>".into())),
        },
        Page::Environment {
            status: "Loaded".into(),
            rows: vec![row()],
            selected: Some(0),
        },
        Page::ResourcePacks {
            status: "Found".into(),
            rows: vec![row()],
            selected: None,
        },
    ] {
        assert!(render(&page, &input).is_empty(), "{page:?}");
    }
    for tab in 0..6 {
        let page = Page::Settings {
            dirty: false,
            tab,
            rows: vec![Setting {
                title: "Luminance".into(),
                value: "High".into(),
                detail: "Description".into(),
                toggle: false,
                active: None,
            }],
        };
        assert!(render(&page, &input).is_empty());
    }
    for key in [9, 9, 13] {
        input.button(ButtonId::Key(key), true);
        input.button(ButtonId::Key(key), false);
    }
    assert_eq!(render(&Page::Paused, &input), [Action::Settings]);
    input.begin();
    input.button(ButtonId::Key(27), true);
    assert_eq!(render(&Page::Paused, &input), [Action::Resume]);
    runtime.shutdown(&mut renderer);
    let mut runtime = RmlUi::new(&assets).unwrap();
    input.begin();
    renderer.resize(640, 480).unwrap();
    ui.clear();
    runtime
        .render(&Page::Home, &input, None, &mut renderer, &mut ui)
        .unwrap();
    assert!(!ui.vertices.is_empty());
    runtime.shutdown(&mut renderer);
}

#[test]
fn native_failures_release_ownership_and_allow_document_recovery() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    assert!(
        RmlUi::new(root).is_err(),
        "a missing font should fail after native initialization"
    );
    fs::create_dir(root.join("fonts")).unwrap();
    let font = "fonts/Inter-Regular.ttf";
    fs::copy(assets.join(font), root.join(font)).unwrap();
    let docs = root.join("ui/rmlui");
    fs::create_dir_all(&docs).unwrap();
    let mut renderer = Renderer::new(Recorder::default());
    let mut runtime = RmlUi::new(root).unwrap();
    let mut ui = Ui::default();
    ui.rect([1., 1., 3., 3.], [1.; 4]);
    let input = InputFrame::default();
    // Minimized frames should skip context creation.
    assert!(
        runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut ui)
            .unwrap()
            .is_empty()
    );
    renderer.resize(u32::MAX, 720).unwrap();
    assert!(
        runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut ui)
            .is_err()
    );
    renderer.resize(1280, 720).unwrap();
    assert!(
        runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut ui)
            .is_err()
    );
    // A syntactically valid document without the named fields should fail
    // after listener registration. Retrying must discard the partial document.
    fs::write(
        docs.join("create_world.rml"),
        r#"<rml><head><title>test</title></head><body style="font-family: Inter Variable">Missing fields</body></rml>"#,
    )
    .unwrap();
    assert!(
        runtime
            .render(&create(0, ""), &input, None, &mut renderer, &mut ui)
            .is_err()
    );
    assert_eq!(ui.vertices.len(), 6);
    for file in ["menu.rcss", "create_world.rml", "home.rml", "home.rcss"] {
        fs::copy(assets.join("ui/rmlui").join(file), docs.join(file)).unwrap();
    }
    assert!(
        runtime
            .render(&create(0, "OK"), &input, None, &mut renderer, &mut ui)
            .unwrap()
            .is_empty()
    );
    assert!(ui.vertices.len() > 6);
    let mut invalid = input.clone();
    invalid.push(InputEvent::Text("bad\0text".into()));
    assert!(
        runtime
            .render(&create(0, "OK"), &invalid, None, &mut renderer, &mut ui)
            .is_err()
    );
    runtime
        .render(&Page::Home, &input, None, &mut renderer, &mut ui)
        .unwrap();
    drop(runtime);
    RmlUi::new(&assets).unwrap().shutdown(&mut renderer);
}

#[test]
fn scrollable_documents_retain_hit_targets_after_resize() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder::default());
    let mut runtime = RmlUi::new(&assets).unwrap();
    let library = Page::Library {
        worlds: vec![world(); 24],
        selected: Some(0),
        modal: None,
    };
    let controls = Page::Settings {
        dirty: false,
        tab: 5,
        rows: vec![
            Setting {
                title: "Move forward".into(),
                value: "W".into(),
                detail: "Choose a key".into(),
                active: None,
                toggle: false
            };
            30
        ],
    };
    let mut click = |size: [u32; 2], page: &Page, xy: [f32; 2]| {
        renderer.resize(size[0], size[1]).unwrap();
        let mut input = InputFrame::default();
        let mut ui = Ui::default();
        runtime
            .render(page, &input, None, &mut renderer, &mut ui)
            .unwrap();
        input.pointer = xy.into();
        input.button(ButtonId::Mouse(1), true);
        input.button(ButtonId::Mouse(1), false);
        runtime
            .render(page, &input, None, &mut renderer, &mut ui)
            .unwrap()
    };
    // Without a sized scrollbar RmlUi can reserve the entire pane width.
    assert_eq!(
        click([1280, 720], &library, [910., 463.]),
        [Action::PlayWorld]
    );
    assert_eq!(click([1280, 720], &library, [850., 516.]), [Action::Rename]);
    assert_eq!(
        click([1280, 720], &library, [1060., 516.]),
        [Action::Delete]
    );
    assert_eq!(
        click([1280, 720], &controls, [805., 280.]),
        [Action::Adjust(0, -1)]
    );
    assert_eq!(
        click([1280, 720], &controls, [1018., 280.]),
        [Action::Adjust(0, 1)]
    );
    assert_eq!(
        click([1280, 720], &controls, [348., 200.]),
        [Action::Tab(1)]
    );
    assert_eq!(
        click([640, 480], &library, [451., 323.]),
        [Action::PlayWorld]
    );
    assert_eq!(click([640, 480], &library, [395., 360.]), [Action::Rename]);
    assert_eq!(click([640, 480], &controls, [164., 132.]), [Action::Tab(1)]);
    assert_eq!(click([640, 480], &Page::Home, [166., 178.]), [Action::Play]);
    assert_eq!(
        click([320, 180], &Page::Home, [49., 55.]),
        [Action::Settings]
    );
    runtime.shutdown(&mut renderer);
}

#[test]
fn native_scale_changes_keep_hit_testing_in_physical_pixels() {
    let _lock = GLOBAL.lock().unwrap_or_else(|e| e.into_inner());
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets");
    let mut renderer = Renderer::new(Recorder::default());
    let mut runtime = RmlUi::new(&assets).unwrap();
    for scale in [1., 2., 1.5, 1.] {
        runtime.set_scale(scale);
        renderer
            .resize((1280. * scale) as u32, (720. * scale) as u32)
            .unwrap();
        let mut input = InputFrame::default();
        let mut ui = Ui::default();
        runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut ui)
            .unwrap();
        input.pointer = [210. * scale, 285. * scale].into();
        input.button(ButtonId::Mouse(1), true);
        input.button(ButtonId::Mouse(1), false);
        let actions = runtime
            .render(&Page::Home, &input, None, &mut renderer, &mut ui)
            .unwrap();
        assert_eq!(actions, [Action::Play], "scale {scale}");
    }
    runtime.shutdown(&mut renderer);
}
