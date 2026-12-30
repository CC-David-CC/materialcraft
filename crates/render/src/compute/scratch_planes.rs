use wgpu::{Buffer, BufferUsages as Usage, Device};

/// Private planes from the preceding submission on this device. The queue orders
/// their next write after their final read. Published outputs can have unsubmitted
/// viewport readers and must never enter this cache.
#[derive(Default)]
pub(super) struct ScratchPlanes(Vec<Buffer>);

impl ScratchPlanes {
    pub fn take(&mut self, device: &Device, label: &'static str, size: u64) -> Buffer {
        if let Some(slot) = self.0.iter().position(|plane| plane.size() == size) {
            return self.0.swap_remove(slot);
        }

        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: Usage::STORAGE | Usage::COPY_DST | Usage::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    pub fn trim(&mut self, mut available: u64) {
        self.0.retain(|plane| {
            let Some(left) = available.checked_sub(plane.size()) else { return false };
            available = left;
            true
        });
    }

    pub fn recycle(&mut self, plane: Buffer) {
        // A mapped host upload reused as an axis destination cannot receive a later queue write
        if !plane.usage().contains(Usage::COPY_DST) {
            return;
        }

        // Keep at most a pyramid and one spare axis, capped at one 2K gray plane in total
        const MAX_BYTES: u64 = 2048 * 2048 * size_of::<f32>() as u64;
        if self.0.len() < 2 && self.0.iter().map(Buffer::size).sum::<u64>() + plane.size() <= MAX_BYTES {
            self.0.push(plane);
        }
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn queued_blurs_reuse_scratch_without_overwriting_pending_results() {
    use super::{BlurAxis, BlurDevice, Image};

    let mut device = BlurDevice::open(true).unwrap();
    let passes = [true, false].map(|horizontal| BlurAxis { reach: 7.25, horizontal, tile: true });
    let black = Image::gray(64, 32, |_, _| 0.0).with_integer_sampling(true);
    let white = Image::gray(64, 32, |_, _| 1.0).with_integer_sampling(true);

    let first = device.submit(&black, &passes, 65535, || false).unwrap();
    let scratch = device.scratch.0.clone();
    let second = device.submit(&white, &passes, 65535, || false).unwrap();

    assert!(scratch.iter().any(|buffer| device.scratch.0.contains(buffer)));
    assert_ne!(first.output, second.output);
    assert!(!device.scratch.0.contains(&first.output));
    assert!(!device.scratch.0.contains(&second.output));
    for (job, expected) in [(first, black), (second, white)] {
        let (actual, _, _) = job.finish(&device.opened, expected.width(), expected.height(), expected.kind(), || false).unwrap();
        assert_eq!(actual, expected);
    }

    let smallest = device.scratch.0.iter().map(Buffer::size).min().unwrap();
    device.trim_storage(smallest);
    assert_eq!(device.scratch.0.iter().map(Buffer::size).sum::<u64>(), smallest);
    let slot = super::slot::Slot::default();
    let mut occupied = slot.state.lock().unwrap();
    *occupied = super::FilterDeviceState::Ready(Box::new(device));
    slot.set_storage_limit(smallest - 1);
    slot.with_state(occupied, |_| ());

    let state = slot.state.lock().unwrap();
    let super::FilterDeviceState::Ready(device) = &*state else { panic!("device should remain available") };
    assert!(device.scratch.0.is_empty());
}

#[test]
#[cfg_attr(not(feature = "compute-adapter-tests"), ignore = "requires an admitted compute adapter")]
fn private_blur_input_becomes_output_without_entering_the_scratch_cache() {
    use super::{BlurAxis, BlurDevice, Image, blur_source::BlurSource, upload_plane};

    let mut device = BlurDevice::open(true).unwrap();
    let passes = [true, false].map(|horizontal| BlurAxis { reach: 7.25, horizontal, tile: true });
    let image = Image::gray(64, 32, |x, y| if x == y { 1.0 } else { 0.0 }).with_integer_sampling(true);
    let expected = device.filter(&image, &passes, 65535, || false).unwrap().0;
    let input = upload_plane(&device.opened.device, "Private blur input", &image).unwrap();
    let source = BlurSource::Resident { buffer: &input, private: true, uv_slope: None };

    let job = device.submit_source([64, 32], image.kind(), source, &passes, 65535, &|| false).unwrap();

    assert_eq!(job.output, input);
    assert!(!device.scratch.0.contains(&input));
    let actual = device.device_plane(job.output, [64, 32], image.kind()).download().unwrap();
    assert_eq!(actual.data(), expected.data());
}
