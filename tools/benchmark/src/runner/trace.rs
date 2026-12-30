//! Export only after retiring the final submissions. Auxiliary disk I/O stays
//! out of the measured window. GPU durations are attached to the matching
//! CPU frame because the CPU and GPU clocks do not share a calibrated origin.
use super::{Runner, Sample};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::Path,
};

fn writer(path: &Path) -> Result<BufWriter<File>> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    Ok(BufWriter::new(
        File::create(path).with_context(|| format!("create {}", path.display()))?,
    ))
}

#[derive(Serialize)]
struct FrameEvent<'a> {
    name: &'static str,
    cat: &'static str,
    ph: &'static str,
    pid: u32,
    tid: u32,
    ts: f64,
    dur: f64,
    args: &'a Sample,
}

impl Runner {
    pub fn write_csv(&self, path: &Path) -> Result<()> {
        ensure!(
            self.is_complete() && !self.samples.is_empty(),
            "profiling requires a completed run"
        );
        let mut file = writer(path)?;
        writeln!(
            file,
            "submission,frame_ms,begin_ms,fence_ms,update_ms,record_ms,submit_ms,draw_calls,terrain_vertices,submitted_vertices,chunks,generation_queue,mesh_queue,upload_queue,memory_mb,light_queue,uploaded_bytes,retired_submission,gpu_ms,gpu_gap_ms"
        )?;
        for s in &self.samples {
            write!(
                file,
                "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},",
                s.submission,
                s.frame_ms,
                s.cpu.begin_frame,
                s.cpu.fence_wait_within_begin_frame,
                s.cpu.screen_update,
                s.cpu.record_draw,
                s.cpu.end_frame_submit,
                s.draws,
                s.world.vertices_rendered,
                s.submitted_vertices,
                s.world.chunks_rendered,
                s.world.gen_queue,
                s.world.mesh_queue,
                s.world.upload_queue,
                s.memory_mb,
                s.world.light_queue,
                s.uploaded_bytes
            )?;
            if let Some(frame) = s.retired_submission {
                write!(file, "{frame}")?;
            }
            write!(file, ",")?;
            if let Some(gpu) = s.gpu {
                write!(file, "{}", gpu.total_ms)?;
            }
            write!(file, ",")?;
            if let Some(gap) = s.gpu.and_then(|gpu| gpu.gap_ms) {
                write!(file, "{gap}")?;
            }
            writeln!(file)?;
        }
        file.flush()?;
        Ok(())
    }

    /// Perfetto's trace-event importer and the project's Tracy-frame reader
    /// share event payloads. Stream both to keep long profiles bounded.
    pub fn write_profile(&self, dir: &Path) -> Result<()> {
        ensure!(
            self.is_complete() && !self.samples.is_empty(),
            "profiling requires a completed run"
        );
        let mut perfetto = writer(&dir.join("perfetto-trace.json"))?;
        let mut tracy = writer(&dir.join("tracy-frame.json"))?;
        perfetto.write_all(br#"{"displayTimeUnit":"ms","traceEvents":["#)?;
        tracy.write_all(
            br#"{"format":"zigcraft-tracy-frame-v1","source":"fixed-world-profile","events":["#,
        )?;
        let mut elapsed = 0.;
        let mut buffer = Vec::new();
        for (i, sample) in self.samples.iter().enumerate() {
            buffer.clear();
            if i > 0 {
                buffer.push(b',');
            }
            let duration = sample.frame_ms * 1000.;
            serde_json::to_writer(
                &mut buffer,
                &FrameEvent {
                    name: "CPU frame",
                    cat: "frame",
                    ph: "X",
                    pid: 1,
                    tid: 1,
                    ts: elapsed,
                    dur: duration,
                    args: sample,
                },
            )?;
            perfetto.write_all(&buffer)?;
            tracy.write_all(&buffer)?;
            elapsed += duration;
        }
        for mut file in [perfetto, tracy] {
            file.write_all(b"]}\n")?;
            file.flush()?;
        }
        Ok(())
    }
}
