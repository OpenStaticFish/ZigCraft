use anyhow::{Context, Result};
use std::path::Path;
use zc_renderer::Capture;

pub fn write(path: &Path, capture: &Capture) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    image::save_buffer_with_format(
        path,
        &capture.rgba,
        capture.width,
        capture.height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .with_context(|| format!("write capture {}", path.display()))?;
    tracing::info!(
        width = capture.width,
        height = capture.height,
        "saved {}",
        path.display()
    );
    Ok(())
}
