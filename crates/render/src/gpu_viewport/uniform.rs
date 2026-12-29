use materialcraft_geom::view::{Background, ColorSpace, DiagnosticMode, MeshInfo, Shader, View3d, ViewChannels};

use crate::{Lighting, Look, MATERIAL_GROUPS, Scene, Settings, camera};

// Parameter rows shared with the viewport ray and shading shaders
const SETTINGS_ROWS: usize = 43;

pub(super) fn make(scene: &Scene, light: &Lighting, settings: &Settings, [w, h]: [u32; 2], maps: u32, nodes: u32) -> [[f32; 4]; SETTINGS_ROWS] {
    let mut rows = [[0.0; 4]; SETTINGS_ROWS];
    let camera = camera(scene, settings);
    rows[..4].copy_from_slice(&camera.view_proj(w as f32 / h as f32).inverse().to_cols_array_2d());
    rows[4] = camera.eye().extend(2f32.powf(settings.exposure)).to_array();
    rows[5] = camera.forward().extend(scene.radius).to_array();
    let [near, far] = settings.clip.unwrap_or([0.0, f32::MAX]);
    rows[6] = [settings.tiling * settings.uv_scale[0], settings.tiling * settings.uv_scale[1], near, far];

    let aces = settings.color_space == ColorSpace::Aces;
    let output = crate::preview::Output::of(settings);
    let mixed = output == crate::preview::Output::Mixed;
    let flags = [
        settings.alpha_view,
        settings.backface_culling,
        settings.transparency,
        settings.ortho,
        settings.clip.is_some(),
        aces,
        settings.env_light,
        mixed,
        settings.wireframe,
        settings.ground_local_lights,
    ]
    .into_iter()
    .enumerate()
    .fold(0, |flags, (index, flag)| flags | (u32::from(flag) << index));
    rows[7] = [w as f32, h as f32, settings.supersample.clamp(1, crate::preview::MAX_SUPERSAMPLE) as f32, flags as f32];

    let look = &settings.look;
    rows[8] = look.base_color.extend(look.base_weight).to_array();
    rows[9] = [look.roughness, look.metalness, look.opacity, look.ambient_occlusion];
    rows[10] = look.normal.extend((maps & used_maps(look)) as f32).to_array();
    rows[11] = look.specular_color.extend(look.specular_weight).to_array();
    rows[12] = look.emission_color.extend(look.emission_luminance).to_array();
    let (sin, cos) = (-settings.env_rotation).to_radians().sin_cos();
    rows[13] = [sin, cos, look.ior, look.diffuse_roughness];
    rows[14] = [settings.ambient[0], settings.ambient[1], settings.ambient[2], look.glossiness];
    let background = match settings.background {
        Background::Studio => 0.0,
        Background::Color => 1.0,
        Background::Environment => 2.0,
    };

    // Numeric diagnostics and the Mesh Info shader bypass display encoding
    let data = output == crate::preview::Output::Data;
    let model = model(look, settings);
    let lit = output == crate::preview::Output::Lit;
    let background_color = settings.background_color.map(|x| {
        if lit && aces {
            inverse_aces(x)
        } else if settings.alpha_view || data {
            craft_texture::linear_to_srgb(x)
        } else {
            x
        }
    });
    rows[15] = [background_color[0], background_color[1], background_color[2], background];
    let studio = crate::preview::BACKDROP_DISPLAY.map(|x| if aces { inverse_aces(x) } else { x });
    let channels = match settings.channels {
        ViewChannels::Rgb => 0.0,
        ViewChannels::Red => 1.0,
        ViewChannels::Green => 2.0,
        ViewChannels::Blue => 3.0,
    };
    rows[16] = [studio[0], studio[1], channels, model];
    for (row, value) in rows[17..26].iter_mut().zip(light.sh) {
        *row = [value[0], value[1], value[2], 0.0];
    }

    // The shader recognizes raw data by this offset in the first irradiance row
    const RAW_DIAGNOSTIC_OFFSET: u32 = 100;
    rows[17][3] = (settings.diagnostic.index() + if data { RAW_DIAGNOSTIC_OFFSET } else { 0 }) as f32;

    // Unused irradiance components carry the path budget and ground reflection settings
    if let Some(pass) = settings.path {
        rows[18][3] = 1.0;
        rows[19][3] = pass.done as f32;
        rows[20][3] = pass.target.max(1) as f32;
        rows[21][3] = pass.reflections.clamp(0.0, 1.0);
        rows[22][3] = pass.roughness.clamp(0.0, 1.0);
    }

    for (index, lamp) in settings.lights.iter().enumerate() {
        if let Some(lamp) = lamp {
            let position = scene.center + materialcraft_geom::glam::Vec3::from(lamp.position) * scene.radius;
            rows[26 + index * 2] = position.extend(1.0).to_array();
            rows[27 + index * 2] = [lamp.color[0], lamp.color[1], lamp.color[2], 0.0];
        }
    }

    rows[30] = look.glossy_specular.extend(if settings.normal_y_flip { -1.0 } else { 1.0 }).to_array();
    rows[31] = [settings.relief.depth * 0.5, settings.relief.level, nodes as f32, light.specular.len().saturating_sub(1) as f32];
    rows[32] = look.subsurface_color.extend(look.subsurface_weight).to_array();
    rows[33] = look.subsurface_tint.extend(look.anisotropy).to_array();
    rows[34] = look.fuzz_color.extend(look.fuzz_weight).to_array();
    rows[35] = look.coat_color.extend(look.coat_weight).to_array();
    rows[36] = [look.coat_ior, look.coat_roughness, look.coat_darkening, look.fuzz_roughness];
    rows[37] = look.transmission_color.extend(look.transmission_weight).to_array();

    // A mixed frame draws the floor only under a lit material, as the CPU renderer does
    let lit_look = std::iter::once(&settings.look).chain(settings.materials.assigned()).any(|look| !matches!(look.shader, Shader::MeshInfo | Shader::Unlit));
    if let Some(ground) = settings.ground.filter(|_| lit || (mixed && lit_look)) {
        rows[39] = [1.0, scene.floor + ground.height, ground.shadow_intensity.clamp(0.0, 1.0), scene.center.x];
        rows[40] = [scene.center.z, crate::preview::GROUND_ALBEDO, 0.0, 0.0];
    }
    if settings.shadows {
        rows[40][2] = settings.shadow_samples.clamp(1, View3d::MAX_SHADOW_SAMPLES) as f32;
        rows[40][3] = settings.shadow_opacity.clamp(0.0, 1.0);
    }
    rows[38] = [look.thin_film_weight, look.thin_film_thickness, look.thin_film_ior, settings.ao_opacity.clamp(0.0, 1.0)];

    // Only perspective wireframe widths grow with distance
    let half_height = (camera.fov.to_radians() * 0.5).tan();
    let footprint = if camera.ortho { [2.0 * camera.distance * half_height / h as f32, 0.0] } else { [0.0, 2.0 * half_height / h as f32] };
    rows[41] = [settings.ao_rays as f32, footprint[0], footprint[1], 0.0];
    rows[42] = scene.center.extend(0.0).to_array();
    rows
}

/// Rows per material in the viewport's material buffer; must match LOOK_ROWS in rays.wgsl
pub(super) const LOOK_ROWS: usize = 24;

/// The map channels `look` reads, one bit each in the viewport's binding order.
fn used_maps(look: &Look) -> u32 {
    [
        look.base_color_map,
        look.normal_map,
        look.roughness_map,
        look.metalness_map,
        look.ambient_occlusion_map,
        look.emission_map,
        look.opacity_map,
        look.parallax,
        look.scattering_map,
        look.scattering_color_map,
    ]
    .into_iter()
    .enumerate()
    .fold(0, |f, (i, flag)| f | (u32::from(flag) << i))
}

/// The shading model the shader reads: 0 physical, 1 unlit (also a diagnostic mode that shows colors), 2 Lambert,
/// 3 Blinn, 4 specular-glossiness, and from 10 the Mesh Info shader with what it shows (MESH_INFO in shade.wgsl)
fn model(look: &Look, s: &Settings) -> f32 {
    match look.shader {
        _ if s.diagnostic != DiagnosticMode::None && !s.diagnostic.shows_data() => 1.0,
        Shader::Unlit => 1.0,
        Shader::Lambert => 2.0,
        Shader::Blinn => 3.0,
        Shader::SpecularGlossiness => 4.0,
        Shader::MeshInfo => match look.mesh_info {
            MeshInfo::Normal => 10.0,
            MeshInfo::Tangent => 11.0,
            MeshInfo::Binormal => 12.0,
            MeshInfo::Uv => 13.0,
            MeshInfo::UvTile => 14.0,
            MeshInfo::VertexColor => 15.0,
            MeshInfo::Position => 16.0,
        },
        _ => 0.0,
    }
}

/// The destination in a material's rows. Each map replaces either RGB or one
/// component. The shader derives range and width from the destination code.
fn layer_target(channel: materialcraft_core::MaterialChannel) -> f32 {
    use materialcraft_core::MaterialChannel::*;
    let (row, component) = match channel {
        BaseWeight => (0, 3),
        Specular => (6, 4),
        Glossiness => (5, 2),
        SpecularLevel => (6, 3),
        SpecularWeight => (3, 3),
        SpecularEdgeColor => (14, 4),
        AnisotropyLevel => (8, 3),
        AnisotropyAngle => (14, 3),
        Ior => (5, 0),
        ScatteringDistance => (15, 0),
        ScatteringDistanceScale => (8, 4),
        Transmissive => (12, 3),
        TransmissionColor => (12, 4),
        AbsorptionColor => (17, 4),
        DiffuseRoughness => (5, 1),
        ThinFilm => (13, 0),
        ThinFilmThickness => (13, 1),
        ThinFilmIor => (13, 2),
        AbsorptionDistance => (15, 1),
        TransmissionScatter => (21, 4),
        TransmissionScatterAnisotropy => (21, 3),
        TransmissionDispersionScale => (22, 3),
        TransmissionDispersionAbbeNumber => (23, 3),
        Tangent => (22, 4),
        CoatTangent => (23, 4),
        CoatOpacity => (10, 3),
        CoatColor => (10, 4),
        CoatRoughness => (11, 1),
        CoatSpecularLevel => (15, 2),
        CoatNormal => (16, 4),
        CoatIor => (11, 0),
        SheenOpacity => (9, 3),
        SheenColor => (9, 4),
        SheenRoughness => (11, 3),
        CoatAnisotropy => (16, 3),
        SpecularColor => (3, 4),
        _ => return 0.0,
    };
    (row * 8 + component) as f32
}

/// The first fourteen rows hold the base model. Four more describe the coat,
/// specular edge and transmission, then three rows select per-slot map targets.
/// The final three carry medium coefficients and the two tangent frames.
fn look_rows(look: &Look, s: &Settings, mut maps: u32) -> [[f32; 4]; LOOK_ROWS] {
    let mut targets = [[0.0; 4]; 3];
    // The first ten entries select maps, followed by the presence flag and alpha cutout.
    targets[2][3] = look.opacity_threshold;
    for index in 0..10 {
        if let Some(channel) = s.layer_maps.at(index) {
            if maps & (1 << index) != 0 && look.uses_layer(channel) {
                targets[index / 4][index % 4] = layer_target(channel);
                targets[2][2] = 1.0;
            }
            // An extra map may occupy an unused base channel's physical binding.
            maps &= !(1 << index);
        }
    }
    [
        look.base_color.extend(look.base_weight).to_array(),
        [look.roughness, look.metalness, look.opacity, look.ambient_occlusion],
        look.normal.extend((maps & used_maps(look)) as f32).to_array(),
        look.specular_color.extend(look.specular_weight).to_array(),
        look.emission_color.extend(look.emission_luminance).to_array(),
        [look.ior, look.diffuse_roughness, look.glossiness, model(look, s)],
        look.glossy_specular.extend(look.specular_level).to_array(),
        look.subsurface_color.extend(look.subsurface_weight).to_array(),
        look.subsurface_tint.extend(look.anisotropy).to_array(),
        look.fuzz_color.extend(look.fuzz_weight).to_array(),
        look.coat_color.extend(look.coat_weight).to_array(),
        [look.coat_ior, look.coat_roughness, look.coat_darkening, look.fuzz_roughness],
        look.transmission_color.extend(look.transmission_weight).to_array(),
        [look.thin_film_weight, look.thin_film_thickness, look.thin_film_ior, look.scattering_red_shift],
        look.edge_color.extend(look.anisotropy_angle).to_array(),
        [look.subsurface_radius, look.transmission_depth, look.coat_specular_level, look.subsurface_anisotropy],
        look.coat_normal.extend(look.coat_anisotropy).to_array(),
        look.absorption_color.extend(if look.thin_walled { 1.0 } else { 0.0 }).to_array(),
        targets[0],
        targets[1],
        targets[2],
        look.transmission_scatter.extend(look.transmission_scatter_anisotropy).to_array(),
        look.tangent.extend(look.dispersion_scale).to_array(),
        look.coat_tangent.extend(look.dispersion_abbe).to_array(),
    ]
}

/// The header stores the slot count, first table row and group count. The default
/// look precedes the added looks and the optional four-groups-per-row table.
pub(super) fn materials(s: &Settings, maps: u32) -> Vec<[f32; 4]> {
    let slots = 1 + s.materials.added().count();
    let groups = if slots == 1 { 0 } else { MATERIAL_GROUPS };
    let table = 1 + slots * LOOK_ROWS;
    let mut rows = Vec::with_capacity(table + groups / 4);
    // Bits above the normal maps identify the two cutouts, their integer sampling and RGB opacity.
    rows.push([slots as f32, table as f32, groups as f32, (maps >> super::CHANNELS) as f32]);

    for look in std::iter::once(&s.look).chain(s.materials.added()) {
        rows.extend(look_rows(look, s, maps));
    }
    rows.extend((0..groups / 4).map(|row| std::array::from_fn::<f32, 4, _>(|cell| s.materials.slot(row * 4 + cell) as f32)));

    rows
}

fn inverse_aces(display: f32) -> f32 {
    crate::preview::inverse_tone_map(ColorSpace::Aces, display)
}
