//! Metadata-only crash reporting is separate from ordinary, local text logs.
//! An unavailable default log directory should never prevent startup.
use crate::options::{Options, enabled};
use anyhow::{Context, Result};
use std::{env, fs, io, path::Path, sync::Mutex};
use tracing_subscriber::{
    EnvFilter,
    fmt::writer::{BoxMakeWriter, MakeWriterExt},
};

fn open(path: &Path) -> io::Result<Mutex<fs::File>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    Ok(Mutex::new(
        fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?,
    ))
}

pub fn init(args: &Options) -> Result<()> {
    let base = args.data_dir.as_deref().unwrap_or(Path::new("."));
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        let value = env::var("ZIGCRAFT_LOG_LEVEL").unwrap_or_else(|_| "info".into());
        match value.to_ascii_lowercase().as_str() {
            "err" | "fatal" => EnvFilter::new("error"),
            value => EnvFilter::try_new(value).unwrap_or_else(|_| EnvFilter::new("info")),
        }
    });
    let log = if let Some(path) = &args.log_file {
        Some(open(path).with_context(|| format!("open {}", path.display()))?)
    } else if args.check_assets {
        None
    } else {
        match open(&base.join("logs/craftination.log")) {
            Ok(file) => Some(file),
            Err(err) => {
                eprintln!("File logging unavailable ({err})");
                None
            }
        }
    };
    let console = env::var_os("ZIGCRAFT_LOG_CONSOLE").is_none() || enabled("ZIGCRAFT_LOG_CONSOLE");
    let writer = match log {
        Some(file) if !console => BoxMakeWriter::new(
            std::io::stderr
                .with_max_level(tracing::Level::ERROR)
                .and(file),
        ),
        Some(file) => BoxMakeWriter::new(std::io::stderr.and(file)),
        None => BoxMakeWriter::new(std::io::stderr),
    };
    tracing_subscriber::fmt()
        .with_writer(writer)
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(false)
        .init();
    if !args.check_assets {
        let dir = args
            .minidump_dir
            .clone()
            .unwrap_or_else(|| base.join("craftination-minidumps"));
        if let Err(error) = zc_platform::diagnostics::install(&dir) {
            tracing::warn!(%error,"crash reporting unavailable");
        }
    }
    Ok(())
}
