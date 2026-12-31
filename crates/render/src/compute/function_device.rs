use super::{blur_device::WORKGROUP_SIDE, buffer_plane::function_plane, fx_map_float_plane::FxMapFloatPlane, maximum_level};
use craft_texture::Kind;
use materialcraft_core::OutputFormat;
use materialcraft_nodes::{
    atomic::{BlurExecution, MaterialPlane},
    function::{GpuFunction, GpuFunctionOutput},
};
use std::{
    collections::VecDeque,
    future::Future,
    sync::Arc,
    task::{Context, Poll, Waker},
    time::Instant,
};
use wgpu::{BufferUsages as Usage, ErrorFilter};

#[derive(Default)]
pub(super) struct FunctionDevice {
    device: Option<wgpu::Device>,
    pipelines: VecDeque<(String, usize, &'static str, wgpu::ComputePipeline)>,
    fused_multiply_add: Option<bool>,
}

impl FunctionDevice {
    /// Write directly into the next filter's settings in the same submission.
    pub(super) fn encode_scalar(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        shader: &GpuFunction,
        settings: &wgpu::Buffer,
        property: &str,
    ) -> Option<()> {
        use wgpu::util::DeviceExt;

        let limits = device.limits();
        let bytes = (shader.uniforms.len() + 1) * size_of::<[f32; 4]>();
        if !shader.bindings.is_empty() || bytes as u64 > super::ordinary_limit(&limits) {
            return None;
        }

        let warp_angle = property == "angle";
        let angle_source;
        let source: &str = if warp_angle {
            angle_source = [include_str!("warp_angle.wgsl"), &shader.source].join("\n");
            &angle_source
        } else {
            &shader.source
        };
        let entry = if warp_angle { "warp_angle" } else { "material_scalar" };
        let pipeline = self.pipeline(device, source, 2, entry, || [include_str!("material_scalar.wgsl"), source].join("\n"))?;

        // The property pass reuses the slot otherwise reserved for pixel dimensions
        let lane = match property {
            "hue" | "red" | "scalar" | "intensity" | "angle" | "position" | "color" | "out_low" => 0.0,
            "saturation" | "green" | "out_high" => 1.0,
            "lightness" | "blue" => 2.0,
            "alpha" => 3.0,
            "weights" => 4.0,
            "matte" => 5.0,
            _ => return None,
        };
        let width = match shader.kind {
            materialcraft_core::ValueType::Float => 1.0,
            materialcraft_core::ValueType::Float2 => 2.0,
            materialcraft_core::ValueType::Float3 => 3.0,
            materialcraft_core::ValueType::Float4 => 4.0,
            _ => return None,
        };
        let mut uniforms = Vec::with_capacity(shader.uniforms.len() + 1);
        uniforms.push([lane, width, f32::from(shader.fixed_uniform_color), 0.0]);
        uniforms.extend_from_slice(&shader.uniforms);
        let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Material scalar inputs"),
            contents: bytemuck::cast_slice(&uniforms),
            usage: Usage::STORAGE,
        });
        let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Material scalar"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: settings.as_entire_binding() },
            ],
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        Some(())
    }

    pub(super) fn pipeline(
        &mut self,
        device: &wgpu::Device,
        source: &str,
        binding_count: usize,
        entry: &'static str,
        code: impl FnOnce() -> String,
    ) -> Option<wgpu::ComputePipeline> {
        if self.device.as_ref() != Some(device) {
            self.pipelines.clear();
            self.device = Some(device.clone());
        }
        if let Some(position) = self.pipelines.iter().position(|(cached, count, name, _)| *count == binding_count && *name == entry && cached == source) {
            let pipeline = self.pipelines.remove(position)?;
            let handle = pipeline.3.clone();
            self.pipelines.push_back(pipeline);
            return Some(handle);
        }

        let pipeline = scoped(device, || {
            let module =
                device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("Material function"), source: wgpu::ShaderSource::Wgsl(code().into()) });
            let bindings: Vec<_> = (0..binding_count)
                .map(|binding| wgpu::BindGroupLayoutEntry {
                    binding: binding as u32,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: binding != 1 },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                })
                .collect();

            // Constant functions may leave settings or inputs unused in the compiled entry point
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("Material function buffers"), entries: &bindings });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("Material function layout"),
                bind_group_layouts: &[Some(&layout)],
                immediate_size: 0,
            });
            Some(device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Material function"),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            }))
        })?;

        // Keep graph-owned textures and value buffers out of the pipeline cache
        const CACHED_FUNCTIONS: usize = 32;
        if self.pipelines.len() == CACHED_FUNCTIONS {
            self.pipelines.pop_front();
        }
        self.pipelines.push_back((source.to_owned(), binding_count, entry, pipeline.clone()));
        Some(pipeline)
    }
}

impl super::blur_device::BlurDevice {
    // WGSL permits separate rounding and flushing subnormals
    fn supports_fusion(&mut self, cancelled: &dyn Fn() -> bool) -> Option<bool> {
        const PROBE: &str = "
            @group(0) @binding(0) var<storage, read> operands: array<vec4f, 2>;
            @group(0) @binding(1) var<storage, read_write> result: vec4u;
            @compute @workgroup_size(1)
            fn probe_fusion() {
                let product = operands[0];
                let blend = operands[1];
                let residual = fma(product.x, product.y, product.z);
                let inner = fma(blend.y - blend.x, blend.z, blend.x);
                let outer = fma(blend.w, inner, 0.0);
                let scaled = fma(product.w, blend.w, 0.0);
                result = bitcast<vec4u>(vec4f(residual, inner, outer, scaled));
            }";
        let device = &self.opened.device;
        let factor = 1.0 + f32::EPSILON;
        let scale = 1.0 - f32::EPSILON;

        // A quarter step from the smallest normal to its negative leaves a subnormal factor
        let start = f32::MIN_POSITIVE;
        let end = -start;
        let weight = 0.25;
        let gain = start.recip();
        let inner = (end - start).mul_add(weight, start);
        let inputs = [[factor, scale, -1.0, inner], [start, end, weight, gain]];
        let expected = [factor.mul_add(scale, -1.0), inner, gain * inner, inner * gain];

        let pipeline = self.pixel_pipelines.pipeline(device, PROBE, 2, "probe_fusion", || PROBE.to_owned())?;
        let (encoder, readback) = scoped(device, || {
            use super::material_device::buffer;
            let operands = super::initialized_buffer(device, "Fusion operands", Usage::STORAGE, bytemuck::bytes_of(&inputs))?;
            let bytes = size_of_val(&expected) as u64;
            let result = buffer(device, "Fusion result", bytes, Usage::STORAGE | Usage::COPY_SRC);
            let readback = buffer(device, "Fusion readback", bytes, Usage::COPY_DST | Usage::MAP_READ);
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Fusion probe"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: operands.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: result.as_entire_binding() },
                ],
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&result, 0, &readback, 0, bytes);
            Some((encoder, readback))
        })?;

        self.read_checked(encoder, &readback, cancelled, |data| {
            // Compare bits so a flushed inner result cannot compare equal to the reference
            (!cancelled()).then_some(data == bytemuck::bytes_of(&expected))
        })
    }

    pub(super) fn gpu_function(
        &mut self,
        shader: &GpuFunction,
        inputs: &[&dyn MaterialPlane],
        output: GpuFunctionOutput,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<(Arc<dyn MaterialPlane>, BlurExecution)> {
        let start = Instant::now();
        let device = &self.opened.device;
        let limits = device.limits();
        let binding_count = 3 + inputs.len();
        if cancelled()
            || self.opened.health.fault().is_some()
            || binding_count > limits.max_storage_buffers_per_shader_stage.min(limits.max_bindings_per_bind_group) as usize
            || inputs.len() != shader.bindings.len()
        {
            return None;
        }

        // A float grayscale plane uses the same stride, without normalized storage
        const FLOAT_GRAY: u32 = 65536;
        let (size, kind, maximum) = match output {
            GpuFunctionOutput::Value => ([1; 2], None, 0),
            GpuFunctionOutput::Image { size, kind: Kind::Gray, format: OutputFormat::F32 } => (size, Some(Kind::Gray), FLOAT_GRAY),
            GpuFunctionOutput::Image { size, kind, format } => (size, Some(kind), maximum_level(format)?),
        };
        let [width, height] = size;
        let groups = size.map(|side| side.div_ceil(WORKGROUP_SIDE));
        let stride = match kind {
            None => size_of::<[f32; 4]>() as u64,
            Some(Kind::Gray) => size_of::<f32>() as u64,
            Some(Kind::Color) => size_of::<[u16; 4]>() as u64,
        };
        let bytes = u64::from(width).checked_mul(u64::from(height))?.checked_mul(stride)?;
        let parameter_bytes = ((shader.uniforms.len() + 1) * size_of::<[f32; 4]>()) as u64;
        let limit = limits.max_buffer_size.min(limits.max_storage_buffer_binding_size);
        if !size.into_iter().all(u32::is_power_of_two)
            || parameter_bytes > super::ordinary_limit(&limits)
            || !self.admits_planes(bytes, bytes.saturating_add(parameter_bytes))
            || groups.into_iter().any(|count| count > limits.max_compute_workgroups_per_dimension)
        {
            return None;
        }

        let input_buffers = inputs
            .iter()
            .zip(&shader.bindings)
            .map(|(&input, binding)| {
                let input = function_plane(input, binding)?;
                (&input.device == device && input.health.fault().is_none() && input.buffer.size() <= limit).then_some(&input.buffer)
            })
            .collect::<Option<Vec<_>>>()?;

        if self.pixel_pipelines.fused_multiply_add.is_none() && shader.source.contains("pixel_fma") {
            self.pixel_pipelines.fused_multiply_add = Some(self.supports_fusion(cancelled)?);
        }

        let device = &self.opened.device;
        let health = &self.opened.health;
        let use_software_fma = self.pixel_pipelines.fused_multiply_add == Some(false);
        let pipeline = self.pixel_pipelines.pipeline(device, &shader.source, binding_count, "cook_function", || {
            const NATIVE_FMA: &str = "fn pixel_fma1(a: f32, b: f32, c: f32) -> f32 { return fma(a, b, c); }";
            let multiply_add = if use_software_fma { include_str!("pixel_fma.wgsl") } else { NATIVE_FMA };
            [
                include_str!("function.wgsl"),
                multiply_add,
                include_str!("normalized.wgsl"),
                include_str!("normalized_address.wgsl"),
                include_str!("pixel_math.wgsl"),
                &shader.source,
            ]
            .join("\n")
        })?;
        let (encoder, output) = scoped(device, || {
            let mut parameters = Vec::with_capacity(shader.uniforms.len() + 1);
            parameters.push([width as f32, height as f32, maximum as f32, kind.map_or(0, Kind::channels) as f32]);
            parameters.extend_from_slice(&shader.uniforms);
            let settings = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Material function parameters"),
                size: parameter_bytes,
                usage: Usage::STORAGE,
                mapped_at_creation: true,
            });
            settings.slice(..).get_mapped_range_mut().ok()?.copy_from_slice(bytemuck::cast_slice(&parameters));
            settings.unmap();

            let output = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Material function result"),
                size: bytes,
                usage: Usage::STORAGE | Usage::COPY_SRC,
                mapped_at_creation: false,
            });
            let entries: Vec<_> = [&settings, &output, &self.normalized]
                .into_iter()
                .chain(input_buffers.iter().copied())
                .enumerate()
                .map(|(binding, buffer)| wgpu::BindGroupEntry { binding: binding as u32, resource: buffer.as_entire_binding() })
                .collect();
            let bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Material function buffers"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bindings, &[]);
                pass.dispatch_workgroups(groups[0], groups[1], 1);
            }
            if cancelled() || health.fault().is_some() {
                return None;
            }

            Some((encoder, output))
        })?;

        // Input and output buffers remain live until the submission retires
        self.submit_plane(encoder, bytes + parameter_bytes, cancelled)?;
        let stats = BlurExecution {
            adapter: self.name.clone(),
            dispatches: 1,
            input_upload_bytes: 0,
            reused_input_bytes: input_buffers
                .iter()
                .enumerate()
                .filter(|(i, buffer)| !input_buffers[..*i].contains(buffer))
                .map(|(_, buffer)| buffer.size())
                .sum(),
            device_copy_bytes: 0,
            readback_bytes: 0,
            window_uploads: 0,
            setup_ms: 0.0,
            encode_ms: start.elapsed().as_secs_f64() * 1000.0,
            submit_to_host_ms: 0.0,
            device_pass_ms: None,
        };
        let stored = self.buffer_plane(output, size, kind.unwrap_or(Kind::Color)).into_function_output(kind);
        if maximum == FLOAT_GRAY {
            // Keep float values out of filters that expect normalized inputs
            let plane = FxMapFloatPlane { stored, size, kind: Kind::Gray, magnitude_bound: f64::INFINITY };
            return Some((Arc::new(plane), stats));
        }

        Some((stored, stats))
    }
}

/// Native wgpu resolves validation error scopes immediately, independently of queue completion.
pub(super) fn scoped<T>(device: &wgpu::Device, run: impl FnOnce() -> Option<T>) -> Option<T> {
    let allocation = device.push_error_scope(ErrorFilter::OutOfMemory);
    let internal = device.push_error_scope(ErrorFilter::Internal);
    let validation = device.push_error_scope(ErrorFilter::Validation);
    let result = run();
    let errors = [validation, internal, allocation].map(|scope| {
        let mut future = std::pin::pin!(scope.pop());
        let error = future.as_mut().poll(&mut Context::from_waker(Waker::noop()));
        if let Poll::Ready(Some(error)) = &error {
            log::debug!("Material shader failed: {error}");
        }
        error
    });
    if errors.into_iter().all(|error| matches!(error, Poll::Ready(None))) { result } else { None }
}
