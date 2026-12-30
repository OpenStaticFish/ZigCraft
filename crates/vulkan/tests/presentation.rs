//! Run only under the local private compositor harness. Real presentation,
//! SDL resizing and swapchain recreation use the offscreen composition path.
use zc_renderer::{Frame, Renderer, Settings};
use zc_vulkan::{Vulkan, VulkanOptions};

#[test]
#[ignore = "requires a private compositor, Vulkan and validation layers"]
fn private_compositor_present_resize_and_vsync() {
    assert!(
        std::env::var_os("ZIGCRAFT_PRIVATE_COMPOSITOR").is_some(),
        "run in an isolated Weston session with ZIGCRAFT_PRIVATE_COMPOSITOR=1"
    );
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init();
    let sdl = sdl3::init().unwrap();
    let video = sdl.video().unwrap();
    let mut window = video
        .window("Craftination Vulkan WSI test", 320, 180)
        .vulkan()
        .resizable()
        .build()
        .unwrap();
    let mut events = sdl.event_pump().unwrap();
    let gpu = Vulkan::new(
        Some(&window),
        VulkanOptions {
            width: 320,
            height: 180,
            validation: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut renderer = Renderer::new(gpu);
    let mut frame = Frame {
        settings: Settings {
            shadows: false,
            water: false,
            ..Default::default()
        },
        ..Default::default()
    };
    frame.ui.rect([1., 1., 20., 20.], [0., 0., 1., 1.]);
    for (width, height, vsync) in [
        (320, 180, true),
        (640, 360, true),
        (640, 360, false),
        (320, 180, true),
    ] {
        window.set_size(width, height).unwrap();
        events.pump_events();
        renderer.resize(width, height).unwrap();
        renderer.set_vsync(vsync).unwrap();
        let mut successful = 0;
        for i in 0..8 {
            events.pump_events();
            frame.capture = i % 2 == 0;
            frame.settings.resolution_scale = [1., 0.75, 0.9][i % 3];
            let output = renderer.render(&frame).unwrap();
            if output.rendered {
                successful += 1;
                if let Some(capture) = output.capture {
                    let index = (capture.width as usize * 10 + 10) * 4;
                    assert_eq!(&capture.rgba[index..index + 4], &[0, 0, 255, 255]);
                }
            }
        }
        assert!(successful >= 4);
    }
    renderer.wait_idle().unwrap();
    assert_eq!(renderer.backend().validation_errors(), 0);
}
