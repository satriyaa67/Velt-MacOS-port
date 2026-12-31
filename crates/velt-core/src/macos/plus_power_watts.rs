//! Native power telemetry reader for privileged (root) contexts.
//!
//! `powermetrics` exposes exact Apple Silicon CPU and GPU package power rails, but
//! macOS requires root for power rail sampling. Non-root callers get `None` (unknown)
//! rather than fabricated wattage values.

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn read_power_samples() -> Option<(Option<f32>, Option<f32>)> {
    if unsafe { libc::geteuid() } != 0 {
        return None;
    }
    static LAST: Mutex<Option<(Instant, Option<f32>, Option<f32>)>> = Mutex::new(None);
    let mut cache = LAST.lock().ok()?;
    if let Some((at, cpu, gpu)) = &*cache {
        if at.elapsed() < Duration::from_millis(1500) {
            return Some((*cpu, *gpu));
        }
    }

    let mut child = Command::new("/usr/bin/powermetrics")
        .args(["--samplers", "cpu_power,gpu_power", "-n", "1", "-i", "200"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;

    let deadline = Instant::now() + Duration::from_secs(4);
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            Err(_) => break None,
        }
    };

    let mut out = Vec::new();
    if let Some(mut so) = child.stdout.take() {
        let _ = so.read_to_end(&mut out);
    }
    let status = status?;
    if !status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out);
    let mut cpu_w = None;
    let mut gpu_w = None;
    for line in text.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("CPU Power:") {
            cpu_w = parse_mw_to_w(rest);
        } else if let Some(rest) = l.strip_prefix("GPU Power:") {
            gpu_w = parse_mw_to_w(rest);
        }
    }
    if cpu_w.is_some() || gpu_w.is_some() {
        *cache = Some((Instant::now(), cpu_w, gpu_w));
    }
    Some((cpu_w, gpu_w))
}

fn parse_mw_to_w(s: &str) -> Option<f32> {
    let mut parts = s.split_whitespace();
    let val: f64 = parts.next()?.parse().ok()?;
    let unit = parts.next().unwrap_or("mW");
    if !val.is_finite() || val < 0.0 {
        return None;
    }
    let w = if unit.eq_ignore_ascii_case("W") {
        val
    } else {
        val / 1000.0
    };
    (0.0..=5000.0).contains(&w).then_some(w as f32)
}

pub fn current_cpu_gpu_power_watts() -> Option<f32> {
    read_power_samples().and_then(|(_, gpu)| gpu)
}
