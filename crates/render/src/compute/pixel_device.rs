use super::blur_device::{BlurDevice, WORKGROUP_SIDE};
use craft_texture::Kind;
use materialcraft_nodes::{
    atomic::{BlurExecution, MaterialPlane},
    function::PixelShader,
};
use std::{sync::Arc, time::Instant};
use wgpu::{BufferUsages as Usage, util::DeviceExt};

impl BlurDevice {
    pub(super) fn pixel_processor(
        &mut self,
        shader: &PixelShader,
        [width, height]: [u32; 2],
        maximum: u32,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let start = Instant::now();
        let device = &self.opened.device;
        let limits = device.limits();
        let plane_bytes = u64::from(width) * u64::from(height) * size_of::<f32>() as u64;
        let groups = [width.div_ceil(WORKGROUP_SIDE), height.div_ceil(WORKGROUP_SIDE)];
        let binding_limit = super::ordinary_limit(&limits);
        let parameter_bytes = (shader.uniforms.len() + 1) as u64 * size_of::<[f32; 4]>() as u64;
        if plane_bytes.max(parameter_bytes) > binding_limit || groups.into_iter().any(|count| count > limits.max_compute_workgroups_per_dimension) {
            return None;
        }

        let pipeline = self.pixel_pipelines.pipeline(device, &shader.source, 3, "cook_pixels", || {
            [include_str!("pixel_processor.wgsl"), include_str!("normalized.wgsl"), &shader.source].join("\n")
        })?;
        if self.opened.health.fault().is_some() {
            return None;
        }

        let mut parameters = Vec::with_capacity(shader.uniforms.len() + 1);
        parameters.push([width as f32, height as f32, maximum as f32, 0.0]);
        parameters.extend_from_slice(&shader.uniforms);
        let settings = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Pixel Processor parameters"),
            usage: Usage::STORAGE,
            contents: bytemuck::cast_slice(&parameters),
        });
        let buffer = |label, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: plane_bytes, usage, mapped_at_creation: false });
        let output = buffer("Pixel Processor output", Usage::STORAGE | Usage::COPY_SRC);
        let bound = [&settings, &output, &self.normalized];
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Pixel Processor buffers"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &std::array::from_fn::<_, 3, _>(|slot| wgpu::BindGroupEntry { binding: slot as u32, resource: bound[slot].as_entire_binding() }),
        });

        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: Some("Cook Pixel Processor"), timestamp_writes: None });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bindings, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }

        if cancelled() || self.opened.health.fault().is_some() {
            return None;
        }

        self.submit_plane(encoder, output.size(), cancelled)?;
        let stats = BlurExecution {
            adapter: self.name.clone(),
            dispatches: 1,
            input_upload_bytes: 0,
            reused_input_bytes: 0,
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: start.elapsed().as_secs_f64() * 1000.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        Some((self.device_plane(output, [width, height], Kind::Gray), stats))
    }
}

#[test]
#[ignore = "requires an admitted compute adapter"]
fn alternating_pixel_processors_reuse_pipelines_and_rebind_parameters() {
    let mut device = BlurDevice::open(true).unwrap();
    let mut shader = PixelShader {
        source: "fn evaluate_pixel(p: vec2f) -> f32 { return parameters[1].x; }".into(),
        uniforms: vec![[0.25; 4]],
        images: Vec::new(),
        grey: true,
    };
    let cook = |device: &mut BlurDevice, shader: &PixelShader| {
        let (plane, _) = device.pixel_processor(shader, [8; 2], 65535, &|| false).unwrap();
        plane.download().unwrap().data()[0]
    };
    let first = cook(&mut device, &shader);
    let source = std::mem::replace(&mut shader.source, "fn evaluate_pixel(p: vec2f) -> f32 { return 1.0 - parameters[1].x; }".into());
    let alternate = cook(&mut device, &shader);
    assert!(alternate > first);

    shader.source = source;
    let mut missed = false;
    let cached = device.pixel_pipelines.pipeline(&device.opened.device, &shader.source, 3, "cook_pixels", || {
        missed = true;
        String::new()
    });
    assert!(cached.is_some() && !missed);
    shader.uniforms[0][0] = 0.5;
    let next = cook(&mut device, &shader);
    assert!(first < next && next < alternate);
}
