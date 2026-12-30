pub(super) struct FxMapPipelines {
    pub(super) exponentials: wgpu::Buffer,
    draw: [[Option<wgpu::ComputePipeline>; 2]; 2],
    upload: std::sync::OnceLock<wgpu::ComputePipeline>,
    reduce: std::sync::OnceLock<wgpu::ComputePipeline>,
}

fn pipeline(device: &wgpu::Device, code: &str, entry: &str) -> wgpu::ComputePipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("FX-Map"), source: wgpu::ShaderSource::Wgsl(code.into()) });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("FX-Map"),
        layout: None,
        module: &module,
        entry_point: Some(entry),
        compilation_options: Default::default(),
        cache: None,
    })
}

const DRAW: &str = concat!(
    include_str!("fx_map.wgsl"),
    include_str!("fx_map_store.wgsl"),
    include_str!("fx_map_texture.wgsl"),
    include_str!("fx_map_wave.wgsl"),
    include_str!("fx_map_shape.wgsl"),
    include_str!("pixel_math.wgsl"),
    include_str!("normalized.wgsl")
);

impl FxMapPipelines {
    const PREPARE: &str =
        concat!(include_str!("fx_map_prepare.wgsl"), include_str!("fx_map_store.wgsl"), include_str!("fx_map_texture.wgsl"), include_str!("normalized.wgsl"));

    // Analytic patterns need neither bitmap conversion nor mip generation
    pub fn upload(&self, device: &wgpu::Device) -> &wgpu::ComputePipeline {
        self.upload.get_or_init(|| pipeline(device, Self::PREPARE, "unpack_input"))
    }

    pub fn reduce(&self, device: &wgpu::Device) -> &wgpu::ComputePipeline {
        self.reduce.get_or_init(|| pipeline(device, Self::PREPARE, "reduce_input"))
    }

    pub fn raster(&mut self, device: &wgpu::Device, checked: bool, split: bool) -> (&wgpu::ComputePipeline, &wgpu::Buffer) {
        let draw = self.draw[usize::from(checked)][usize::from(split)].get_or_insert_with(|| {
            let check = if checked {
                include_str!("fx_map_check.wgsl")
            } else {
                "
                struct Stamps { items: array<u32>, }
                @group(0) @binding(1) var<storage, read> metadata: Stamps;
                fn check_accumulator(previous: vec4f, value: vec4f, channels: u32) -> vec4f { return value; }
                "
            };
            let atlas = if split {
                "
                @group(0) @binding(5) var<storage, read> second_atlas: array<f32>;
                fn atlas_texel(i: u32) -> f32 {
                    if i >= settings.offsets.z { return second_atlas[i - settings.offsets.z]; }
                    return texels[i];
                }

                "
            } else {
                "fn atlas_texel(i: u32) -> f32 { return texels[i]; }"
            };
            let code = [DRAW, check, atlas].concat();
            pipeline(device, &code, "cook_fx_map")
        });
        (draw, &self.exponentials)
    }

    pub fn new(device: &wgpu::Device) -> Self {
        use wgpu::util::DeviceExt;

        let coefficients = materialcraft_nodes::function::gpu_exp2_coefficients().map(|[a, b, c]| [a, b, c, 0]);
        let exponentials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("FX-Map exponential coefficients"),
            contents: bytemuck::cast_slice(&coefficients),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        Self { exponentials, draw: Default::default(), upload: Default::default(), reduce: Default::default() }
    }
}
