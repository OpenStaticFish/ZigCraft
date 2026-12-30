//! Run the exact budget test against the modules produced by the build script.
//! Keeping this separate lets the environment doctor run without shader tools.
#[path = "../tests/budget.rs"]
mod budget;

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("update") => budget::run(true),
        Some("check") | None => budget::run(false),
        _ => anyhow::bail!("expected check or update"),
    }
}
