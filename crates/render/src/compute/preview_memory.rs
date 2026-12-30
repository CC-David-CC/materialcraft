//! On-demand VRAM readings for the presentation adapter. Never wait for a driver query on the UI thread.
use std::{
    process::{Command, Stdio},
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;
const REFRESH: Duration = Duration::from_secs(1);

// Bound cancellation latency even when a driver query stalls
const RECHECK: Duration = Duration::from_millis(150);

// Expire stale readings even when the driver takes longer to respond
const MAX_AGE: Duration = Duration::from_secs(5);
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
type Memory = (u64, u64);

#[derive(Default)]
pub(super) struct PreviewMemory {
    requested: Option<Instant>,
    running: bool,
    ready: Arc<Condvar>,
    reading: Option<(Instant, Memory, u64)>,
}

impl PreviewMemory {
    pub(super) fn supported(vendor: u32) -> bool {
        (vendor == NVIDIA && cfg!(any(windows, target_os = "linux"))) || (vendor == AMD && cfg!(target_os = "linux"))
    }

    pub(super) fn sample(shared: &Arc<Mutex<Self>>, gpu: &super::filter_gpu::FilterGpu) -> Option<(Memory, u64)> {
        Self::read(shared, gpu, None)
    }

    /// Only the cook worker waits, and only before declining an otherwise supported pass.
    pub(super) fn recheck(shared: &Arc<Mutex<Self>>, gpu: &super::filter_gpu::FilterGpu, reserved: u64) -> Option<(Memory, u64)> {
        Self::read(shared, gpu, Some(reserved))
    }

    fn needs_query(&self, now: Instant, recheck: Option<u64>) -> bool {
        if self.running {
            return false;
        }

        // A burst of allocations can exhaust the estimate before the refresh interval
        // expires. Reusing the same reading would always reject the pending pass.
        let interval = match recheck {
            Some(current) if self.reading.is_some_and(|(_, _, baseline)| current > baseline) => return true,
            Some(_) => RECHECK,
            None => REFRESH,
        };
        self.requested.is_none_or(|last| now.duration_since(last) >= interval)
    }

    fn read(shared: &Arc<Mutex<Self>>, gpu: &super::filter_gpu::FilterGpu, recheck: Option<u64>) -> Option<(Memory, u64)> {
        let (vendor, device) = (gpu.info.vendor, gpu.info.device);
        if !Self::supported(vendor) {
            return None;
        }

        let mut state = shared.try_lock().ok()?;
        let now = Instant::now();
        if state.needs_query(now, recheck) {
            state.requested = Some(now);
            let shared = Arc::clone(shared);
            let allocator = gpu.device.clone();
            state.running = std::thread::Builder::new()
                .name("preview-memory".into())
                .spawn(move || {
                    // Only give credit for reservations observed on both sides of the driver query
                    let reserved = || allocator.generate_allocator_report().map_or(0, |report| report.total_reserved_bytes);
                    let before = reserved();
                    let result = match vendor {
                        NVIDIA => nvidia_memory(device),
                        #[cfg(target_os = "linux")]
                        AMD => amd_memory(device),
                        _ => None,
                    };
                    let baseline = before.min(reserved());
                    if let Ok(mut state) = shared.lock() {
                        state.reading = result.map(|reading| (now, reading, baseline));
                        state.running = false;
                        state.ready.notify_all();
                    }
                })
                .is_ok();
        }

        if recheck.is_some() && state.running {
            let ready = state.ready.clone();
            (state, _) = ready.wait_timeout_while(state, RECHECK, |state| state.running).ok()?;
            if state.running {
                return None;
            }
        }

        let (started, reading, baseline) = state.reading?;
        (started.elapsed() < MAX_AGE).then_some((reading, baseline))
    }
}

fn nvidia_memory(device: u32) -> Option<Memory> {
    #[cfg(windows)]
    let mut command = Command::new(r"C:\Windows\System32\nvidia-smi.exe");
    #[cfg(not(windows))]
    let mut command = Command::new("/usr/bin/nvidia-smi");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = command
        .args(["--query-gpu=pci.device_id,memory.total,memory.free", "--format=csv,noheader,nounits"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if started.elapsed() < QUERY_TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }

    let output = child.wait_with_output().ok()?;
    parse_nvidia(std::str::from_utf8(&output.stdout).ok()?, device)
}

// wgpu exposes the PCI model but may not distinguish identical cards
fn include(reading: Option<Memory>, total: u64, free: u64) -> Option<Memory> {
    if total == 0 || free > total {
        return None;
    }

    let (other_total, other_free) = reading.unwrap_or((total, free));
    Some((total.min(other_total), free.min(other_free)))
}

fn parse_nvidia(csv: &str, device: u32) -> Option<Memory> {
    const MIB: u64 = 1 << 20;
    let mut reading = None;
    for row in csv.lines() {
        let mut fields = row.split(',').map(str::trim);
        let id = fields.next()?;
        let pci = u32::from_str_radix(id.strip_prefix("0x").unwrap_or(id), 16).ok()?;
        if pci >> 16 != device || pci & 0xffff != NVIDIA {
            continue;
        }

        let total = fields.next()?.parse::<u64>().ok()?.checked_mul(MIB)?;
        let free = fields.next()?.parse::<u64>().ok()?.checked_mul(MIB)?;
        reading = Some(include(reading, total, free)?);
    }
    reading
}

#[cfg(target_os = "linux")]
fn amd_memory(device: u32) -> Option<Memory> {
    use std::fs;

    let mut reading = None;
    for entry in fs::read_dir("/sys/class/drm").ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name();
        if !name.to_str()?.strip_prefix("card").is_some_and(|index| index.parse::<u32>().is_ok()) {
            continue;
        }

        let path = entry.path().join("device");
        let pci = |key| {
            let value = fs::read_to_string(path.join(key)).ok()?;
            u32::from_str_radix(value.trim().strip_prefix("0x")?, 16).ok()
        };
        if pci("vendor") != Some(AMD) || pci("device") != Some(device) {
            continue;
        }

        let bytes = |key| fs::read_to_string(path.join(key)).ok()?.trim().parse::<u64>().ok();
        let total = bytes("mem_info_vram_total")?;
        let used = bytes("mem_info_vram_used")?;
        reading = Some(include(reading, total, total.checked_sub(used)?)?);
    }
    reading
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pressure_check_refreshes_after_growth_and_joins_an_active_query() {
        let now = Instant::now();
        let plane = 512 << 20;
        let mut state = PreviewMemory { requested: Some(now), reading: Some((now, (16 * plane, 8 * plane), plane)), ..Default::default() };

        assert!(!state.needs_query(now, None));
        assert!(!state.needs_query(now, Some(plane)));
        assert!(state.needs_query(now, Some(2 * plane)));

        state.running = true;
        assert!(!state.needs_query(now, Some(2 * plane)));
    }

    #[test]
    fn matching_cards_bound_free_memory_in_bytes() {
        let rows = "0x123410DE, 1024, 1\r\n0x2B8510DE, 32768, 4400\r\n0x2B8510DE, 32768, 22000\r\n";

        assert_eq!(parse_nvidia(rows, 0x2b85), Some((32768 << 20, 4400 << 20)));
        assert_eq!(parse_nvidia(rows, 0x9876), None);
    }

    #[test]
    fn invalid_readings_cannot_grant_a_larger_budget() {
        for bad in ["0, 0", "512, 513", "512, N/A", "18446744073709551615, 5"] {
            let rows = format!("0x2B8510DE, 512, 400\n0x2B8510DE, {bad}");
            assert_eq!(parse_nvidia(&rows, 0x2b85), None);
        }
    }
}
