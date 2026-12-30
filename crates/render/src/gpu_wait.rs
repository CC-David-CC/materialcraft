use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

/// A busy queue can delay a readback without losing the device. Keep deadlines local to
/// the caller, while still observing actual device loss and errors from the shared health flag.
pub(crate) fn wait(health: &crate::DeviceHealth, device: &wgpu::Device, index: wgpu::SubmissionIndex, timeout: Duration, cancelled: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    health.wait_with_check(device, index, || !cancelled() && start.elapsed() < timeout) && health.is_ok()
}

pub(crate) const COOK_WAIT: Duration = Duration::from_secs(60);

/// A concurrent device poll can own the map callback when the submission completes.
/// Allow that handoff within the original timeout, checking cancellation while waiting.
pub(crate) fn map_read(
    health: &crate::DeviceHealth,
    device: &wgpu::Device,
    index: wgpu::SubmissionIndex,
    buffer: &wgpu::Buffer,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Option<()> {
    let start = Instant::now();
    let (sender, receiver) = mpsc::channel();
    buffer.slice(..).map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });
    if !wait(health, device, index, timeout.saturating_sub(start.elapsed()), &cancelled) {
        return None;
    }

    wait_for_callback(receiver, start, timeout, || cancelled() || !health.is_ok())
}

fn wait_for_callback(
    receiver: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    start: Instant,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Option<()> {
    const CANCEL_INTERVAL: Duration = Duration::from_millis(2);
    loop {
        if cancelled() {
            return None;
        }

        let remaining = timeout.saturating_sub(start.elapsed());
        match receiver.recv_timeout(remaining.min(CANCEL_INTERVAL)) {
            Ok(Ok(())) if !cancelled() => return Some(()),
            Err(mpsc::RecvTimeoutError::Timeout) if start.elapsed() < timeout => continue,
            _ => return None,
        }
    }
}

#[test]
fn callback_wait_handles_late_delivery_and_cancellation() {
    use std::cell::Cell;
    let (tx, rx) = mpsc::channel();
    let checks = Cell::new(0);
    let result = wait_for_callback(rx, Instant::now(), COOK_WAIT, || {
        checks.set(checks.get() + 1);
        if checks.get() == 2 {
            tx.send(Ok(())).unwrap();
        }
        false
    });
    assert!(result.is_some());

    let (_tx, rx) = mpsc::channel();
    let waiting = Cell::new(false);
    assert!(wait_for_callback(rx, Instant::now(), COOK_WAIT, || waiting.replace(true)).is_none());
    assert!(waiting.get());
}
