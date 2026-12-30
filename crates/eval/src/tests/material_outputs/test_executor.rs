use super::{TestPlane, test_value::TestValue, unreadable_plane::UnreadablePlane};
use craft_texture::{Image, Kind};
use materialcraft_core::OutputFormat;
use materialcraft_nodes::atomic::{BlurAxis, BlurExecution, BlurExecutor, MaterialInput, MaterialPass, MaterialPlane};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Default)]
pub(super) struct TestExecutor {
    pub(super) memory: Option<(u64, u64)>,
    pub(super) functions: bool,
    pub(super) retry_failed_downloads: bool,
    pub(super) static_filters_only: bool,
    pub(super) block_uniform_compaction: bool,
    pub(super) pressure: AtomicBool,
    pub(super) unavailable: AtomicBool,
    pub(super) reserved: Option<u64>,
}

impl BlurExecutor for TestExecutor {
    fn preview_memory(&self) -> Option<(u64, u64)> {
        if self.unavailable.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }

        if let Some(memory) = self.memory {
            return Some(memory);
        }

        let free = if self.pressure.load(std::sync::atomic::Ordering::Relaxed) { 0 } else { 3 << 30 };
        Some((4 << 30, free))
    }

    fn preview_reserved_bytes(&self) -> Option<u64> {
        self.reserved
    }

    fn retain_host_fallback(&self) -> bool {
        self.retry_failed_downloads
    }

    fn execute(&self, _: &Image, _: &[BlurAxis], _: OutputFormat, _: Option<&AtomicBool>) -> Option<(Image, BlurExecution)> {
        None
    }

    fn gpu_function(
        &self,
        _: &materialcraft_nodes::function::GpuFunction,
        inputs: &[&dyn MaterialPlane],
        output: materialcraft_nodes::function::GpuFunctionOutput,
        _: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        use materialcraft_nodes::function::GpuFunctionOutput;
        if !self.functions {
            return None;
        }

        assert_eq!(inputs.len(), 1);
        let plane: Arc<dyn MaterialPlane> = match output {
            _ if self.retry_failed_downloads => Arc::new(UnreadablePlane),
            GpuFunctionOutput::Value => Arc::new(TestValue),
            GpuFunctionOutput::Image { size, kind, .. } => {
                assert!(inputs[0].as_any().is::<TestValue>());
                Arc::new(TestPlane(Image::filled(size[0], size[1], kind, [0.0; 4]), false))
            }
        };
        Some((plane, device_stats()))
    }

    fn restore_preview(&self, image: &Image, _: Option<&AtomicBool>) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        if self.pressure.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }

        let stats = BlurExecution { input_upload_bytes: image.storage_bytes() as u64, dispatches: 0, ..device_stats() };
        Some((Arc::new(TestPlane(image.clone(), false)), stats))
    }

    fn material_pass(
        &self,
        pass: &MaterialPass,
        inputs: &[Option<MaterialInput<'_>>],
        [width, height]: [u32; 2],
        kind: Kind,
        format: OutputFormat,
        _: Option<&AtomicBool>,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let accepted = if self.static_filters_only {
            matches!(pass, MaterialPass::Blend { .. } | MaterialPass::Warp { .. })
        } else {
            matches!(
                pass,
                MaterialPass::DynamicProperties { .. }
                    | MaterialPass::DynamicBlend { .. }
                    | MaterialPass::DynamicWarp { .. }
                    | MaterialPass::DynamicDirectionalWarp { .. }
                    | MaterialPass::DynamicTransform { .. }
            )
        };
        if accepted && self.retry_failed_downloads {
            return Some((Arc::new(UnreadablePlane), device_stats()));
        }

        if let MaterialPass::Transform { tile, .. } = pass {
            if self.retry_failed_downloads {
                return Some((Arc::new(UnreadablePlane), device_stats()));
            }

            let (pixels, source_format) = match inputs.first().copied().flatten()? {
                MaterialInput::Device(input) => (&input.plane.as_any().downcast_ref::<TestPlane>()?.0, input.format),
                MaterialInput::Host(input) => (input, format),
            };
            let image = materialcraft_nodes::resize_connected_image(pixels.clone(), (width, height), kind, source_format, format, *tile);
            return Some((Arc::new(TestPlane(image, false)), device_stats()));
        }

        let MaterialPass::Uniform { color } = pass else { return None };
        let image = materialcraft_nodes::output_precision::apply(Image::filled(width, height, kind, *color), format);
        Some((Arc::new(TestPlane(image, self.block_uniform_compaction)), device_stats()))
    }
}

fn device_stats() -> BlurExecution {
    BlurExecution {
        adapter: "test".into(),
        dispatches: 1,
        input_upload_bytes: 0,
        reused_input_bytes: 0,
        device_copy_bytes: 0,
        readback_bytes: 0,
        window_uploads: 0,
        setup_ms: 0.0,
        encode_ms: 0.0,
        submit_to_host_ms: 0.0,
        device_pass_ms: None,
    }
}
