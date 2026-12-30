//! `view.3d`: the view after the given parameters are applied. Everything is checked before
//! anything changes, so a rejected parameter leaves the view as it was.

use materialcraft_geom::view::{
    AmbientLight, Background, ColorSpace, DiagnosticMode, HeightTechnique, MaterialParameter, MaterialValue, MeshInfo, PointLight, Projection, Shader, View3d,
    ViewChannels,
};
use serde_json::Value as J;

use crate::commands::{bad, boolp, f32p, strp, u64p};
use crate::view_cmds::SCENES;
use crate::view3d_state_file::View3dStateFile;
use crate::{EngineError, Result, Session};

const COMMAND: &str = "view.3d";

fn rejected(message: impl Into<String>) -> EngineError {
    bad(COMMAND, message)
}

/// `[a, b, ...]` of exactly `N` finite numbers under `key`; `None` when the key is absent
fn numbers<const N: usize>(parameters: &J, key: &str) -> Result<Option<[f32; N]>> {
    let Some(value) = parameters.get(key) else { return Ok(None) };
    let listed: Option<Vec<f32>> = value
        .as_array()
        .filter(|items| items.len() == N)
        .and_then(|items| items.iter().map(|item| item.as_f64().map(|number| number as f32).filter(|number| number.is_finite())).collect());

    listed.and_then(|numbers| <[f32; N]>::try_from(numbers).ok()).map(Some).ok_or_else(|| rejected(format!("`{key}` is a list of {N} numbers")))
}

/// A linear RGB color under `key`, each channel held within 0..1
fn color(parameters: &J, key: &str) -> Result<Option<[f32; 3]>> {
    Ok(numbers::<3>(parameters, key)?.map(|channels| channels.map(|channel| channel.clamp(0.0, 1.0))))
}

fn render_scale(value: &J) -> Result<u32> {
    View3d::RENDER_SCALES
        .into_iter()
        .find(|scale| Some(f64::from(*scale)) == value.as_f64())
        .ok_or_else(|| rejected("render scale must be 25, 50, 66, 100 or 200"))
}

fn render_size(parameters: &J, key: &str) -> Result<Option<[u32; 2]>> {
    Ok(numbers::<2>(parameters, key)?.map(|size| size.map(|side| (side.round() as u32).clamp(View3d::MIN_RENDER_SIDE, View3d::MAX_RENDER_SIDE))))
}

/// One of a list of named choices under `key`
fn choice<T: Copy>(parameters: &J, key: &str, from_id: fn(&str) -> Option<T>) -> Result<Option<T>> {
    let Some(value) = parameters.get(key) else { return Ok(None) };
    value.as_str().and_then(from_id).map(Some).ok_or_else(|| rejected(format!("unknown {key} `{value}`")))
}

/// The object under `key`
fn object<'a>(parameters: &'a J, key: &str) -> Result<Option<&'a serde_json::Map<String, J>>> {
    match parameters.get(key) {
        None => Ok(None),
        Some(value) => value.as_object().map(Some).ok_or_else(|| rejected(format!("`{key}` is an object"))),
    }
}

fn point_light(parameters: &J, key: &str, light: PointLight) -> Result<PointLight> {
    if object(parameters, key)?.is_none() {
        return Ok(light);
    }

    let given = &parameters[key];

    Ok(PointLight {
        enabled: boolp(given, "enabled").unwrap_or(light.enabled),
        color: color(given, "color")?.unwrap_or(light.color),
        alpha: f32p(given, "alpha").unwrap_or(light.alpha),
        intensity: f32p(given, "intensity").unwrap_or(light.intensity),
        yaw: f32p(given, "yaw").unwrap_or(light.yaw),
        pitch: f32p(given, "pitch").unwrap_or(light.pitch),
        distance: f32p(given, "distance").unwrap_or(light.distance),
    }
    .sanitized())
}

/// A material parameter's value as given: a number, a color or a switch of the kind the parameter holds
fn material_value(parameter: &MaterialParameter, given: &J) -> Result<MaterialValue> {
    let value = match given {
        J::Bool(on) => Some(MaterialValue::Toggle(*on)),
        J::Number(number) => number.as_f64().map(|number| MaterialValue::Number(number as f32)),
        J::Array(_) => numbers::<3>(&serde_json::json!({ "color": given }), "color").ok().flatten().map(MaterialValue::Color),
        _ => None,
    };

    value.and_then(|value| parameter.kind.accepted(value)).ok_or_else(|| rejected(format!("`{}` does not take {given}", parameter.id)))
}

fn known(id: &str) -> Result<&'static MaterialParameter> {
    MaterialParameter::of(id).ok_or_else(|| rejected(format!("unknown material parameter `{id}`")))
}

pub(crate) fn validate_parts(session: &Session, view: &View3d, command: &str) -> Result<()> {
    let Some((_, mesh)) = &session.custom_mesh else { return Ok(()) };
    let limit = View3d::MAX_MATERIAL_GROUPS;
    if view.scene != "custom" || mesh.materials.len() <= limit || view.materials.is_empty() {
        return Ok(());
    }

    let assigned: std::collections::HashSet<_> = view.materials.iter().flat_map(|material| &material.parts).collect();
    let (supported, overflow) = mesh.materials.split_at(limit);
    if overflow.iter().any(|name| assigned.contains(name) && !supported.contains(name)) {
        return Err(bad(command, format!("added materials can only paint the first {limit} mesh groups")));
    }

    Ok(())
}

pub(crate) fn updated(session: &Session, parameters: &J) -> Result<View3d> {
    let mut view = session.view3d.clone();

    // Temporarily swap the selected material into the default fields so both use the same validation
    let index = match parameters.get("materialIndex") {
        None => 0,
        Some(given) => given
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .filter(|&index| index <= view.materials.len())
            .ok_or_else(|| rejected("`materialIndex` names no material"))?,
    };
    view.swap_material(index);
    if index > 0 {
        if let Some(name) = strp(parameters, "materialName") {
            let name = name.trim();
            if name.is_empty() {
                return Err(rejected("`materialName` is empty"));
            }

            if name.len() as u64 > View3dStateFile::MAX_BYTES {
                return Err(rejected("too large for a 3D view state"));
            }

            view.materials[index - 1].name = name.into();
        }
        if let Some(given) = parameters.get("parts") {
            let names = given.as_array().filter(|names| names.iter().all(J::is_string)).ok_or_else(|| rejected("`parts` is a list of mesh part names"))?;

            // Reject oversized lists before copying their strings or checking conflicts
            let budget = crate::view3d_state_writer::View3dStateWriter::new(std::io::sink());
            serde_json::to_writer_pretty(budget, names).map_err(|error| rejected(error.to_string()))?;

            let mut parts = Vec::with_capacity(names.len());
            parts.extend(names.iter().filter_map(J::as_str).map(str::to_owned));

            // Only build a lookup when another material owns parts to transfer
            let selected = std::cell::LazyCell::new(|| parts.iter().collect::<std::collections::HashSet<_>>());
            for (other, added) in view.materials.iter_mut().enumerate() {
                if other != index - 1 {
                    added.parts.retain(|part| !selected.contains(part));
                }
            }

            view.materials[index - 1].parts = parts;
            validate_parts(session, &view, COMMAND)?;
        }
    }

    if let Some(scene) = strp(parameters, "scene") {
        if scene == "custom" && session.custom_mesh.is_none() {
            return Err(rejected("no mesh is loaded: use view.3d.loadMesh"));
        }

        if scene != "custom" && !SCENES.iter().any(|(id, _)| *id == scene) {
            return Err(rejected(format!("unknown scene `{scene}`")));
        }

        // Added materials belong to the old mesh's parts
        if view.scene != scene {
            if index != 0 {
                return Err(rejected("a scene change removes added materials"));
            }

            view.materials.clear();
        }
        view.scene = scene.into();
    }
    if let Some(environment) = strp(parameters, "environment") {
        let (id, _) = materialcraft_geom::view::environment_asset(environment).ok_or_else(|| rejected(format!("unknown environment `{environment}`")))?;
        view.environment = id.into();
    }
    if parameters.get("target").is_some() {
        let target = numbers::<3>(parameters, "target").map_err(|_| rejected("`target` is [x, y, z]"))?;
        view.target = session.camera.clamp_target(target.unwrap_or(view.target));
    }

    // Clamp before narrowing so numbers outside the f32 range reach the nearest limit
    let number = |key: &str, current: f32, range: std::ops::RangeInclusive<f32>| {
        parameters
            .get(key)
            .and_then(J::as_f64)
            .filter(|given| given.is_finite())
            .map_or(current, |given| given.clamp(f64::from(*range.start()), f64::from(*range.end())) as f32)
    };
    view.tiling = number("tiling", view.tiling, View3d::REPEATS);
    view.pitch = number("pitch", view.pitch, -89.0..=89.0);
    view.distance = number("distance", view.distance, View3d::DISTANCE);
    view.exposure = number("exposure", view.exposure, View3d::EXPOSURE);
    view.height_scale = number("heightScale", view.height_scale, View3d::HEIGHT_SCALE);
    if parameters.get("heightScaleFactor").is_some() {
        view.height_scale = number("heightScaleFactor", view.height_scale_factor(), View3d::HEIGHT_SCALE_FACTOR) * View3d::BASE_HEIGHT_SCALE;
    }
    view.height_level = number("heightLevel", view.height_level, View3d::HEIGHT_LEVEL);
    view.focal_length = number("focalLength", view.focal_length, View3d::FOCAL_LENGTH);
    view.tessellation = View3d::nearest_tessellation(number("tessellation", view.tessellation, View3d::TESSELLATION));
    view.ground_height = number("groundHeight", view.ground_height, View3d::GROUND_HEIGHT);
    view.ground_shadow_intensity = number("groundShadowIntensity", view.ground_shadow_intensity, 0.0..=1.0);
    view.reflections_opacity = number("reflectionsOpacity", view.reflections_opacity, 0.0..=1.0);
    view.reflections_roughness = number("reflectionsRoughness", view.reflections_roughness, 0.0..=1.0);
    view.path_samples = u64p(parameters, "pathSamples").map_or(view.path_samples, |samples| samples.clamp(1, u64::from(View3d::MAX_PATH_SAMPLES)) as u32);
    view.ambient_occlusion_opacity = number("ambientOcclusionOpacity", view.ambient_occlusion_opacity, 0.0..=1.0);
    view.near_clip = number("nearClip", view.near_clip, View3d::CLIP);
    view.far_clip = number("farClip", view.far_clip, View3d::CLIP).max(view.near_clip);
    view.yaw = f32p(parameters, "yaw").map_or(view.yaw, |yaw| yaw.rem_euclid(360.0));
    if let Some(rotation) = f32p(parameters, "envRotation") {
        view.env_rotation = View3d::environment_angle(rotation);
    }
    view.shadow_opacity = number("shadowOpacity", view.shadow_opacity, 0.0..=1.0);
    view.shadow_samples =
        u64p(parameters, "shadowSamples").map_or(view.shadow_samples, |samples| samples.clamp(1, u64::from(View3d::MAX_SHADOW_SAMPLES)) as u32);
    view.samples = u64p(parameters, "samples").map_or(view.samples, |samples| samples.clamp(1, u64::from(View3d::MAX_SAMPLES)) as u32);
    view.ambient_occlusion =
        u64p(parameters, "ambientOcclusion").map_or(view.ambient_occlusion, |rays| rays.min(u64::from(View3d::MAX_AMBIENT_OCCLUSION)) as u32);
    if let Some(scale) = parameters.get("renderScale") {
        view.render_scale = render_scale(scale)?;
    }
    if let Some(size) = render_size(parameters, "renderResolution")? {
        view.render_resolution = size;
    }
    if object(parameters, "rendererResolution")?.is_some() {
        let given = &parameters["rendererResolution"];
        let resolution = &mut view.renderer_resolution;
        if let Some(mode) = given.get("viewport") {
            resolution.viewport = mode.as_bool().ok_or_else(|| rejected("rendererResolution.viewport must be a boolean"))?;
        }
        if let Some(size) = render_size(given, "size")? {
            resolution.size = size;
        }
        if let Some(scale) = given.get("scale") {
            resolution.scale = render_scale(scale)?;
        }
    }
    if let Some(scale) = numbers::<2>(parameters, "uvScale")? {
        view.uv_scale = scale.map(|repeats| repeats.clamp(*View3d::REPEATS.start(), *View3d::REPEATS.end()));
    }
    view.background_color = color(parameters, "backgroundColor")?.unwrap_or(view.background_color);
    view.background_alpha = number("backgroundAlpha", view.background_alpha, 0.0..=1.0);

    for (key, flag) in [
        ("normalYFlip", &mut view.normal_y_flip),
        ("axis", &mut view.show_axis),
        ("grid", &mut view.show_grid),
        ("transparency", &mut view.transparency),
        ("alphaView", &mut view.alpha_view),
        ("overrideResolution", &mut view.override_resolution),
        ("viewportResolution", &mut view.viewport_resolution),
        ("autoClip", &mut view.auto_clip),
        ("envEnabled", &mut view.env_enabled),
        ("wireframe", &mut view.wireframe),
        ("backfaceCulling", &mut view.backface_culling),
        ("boundingBox", &mut view.bounding_box),
        ("lightHelpers", &mut view.light_helpers),
        ("vertexTangentSpace", &mut view.vertex_tangent_space),
        ("resolution", &mut view.show_resolution),
        ("sceneStats", &mut view.scene_stats),
        ("fps", &mut view.fps),
        ("renderTime", &mut view.render_time),
        ("showSamples", &mut view.show_samples),
        ("physicalSize", &mut view.physical_size),
        ("shadows", &mut view.shadows),
        ("groundPlane", &mut view.ground_plane),
        ("groundLocalLights", &mut view.ground_local_lights),
        ("pathTracer", &mut view.path_tracer),
        ("groundReflections", &mut view.ground_reflections),
        ("sss", &mut view.sss),
        ("displacement", &mut view.displacement),
    ] {
        *flag = boolp(parameters, key).unwrap_or(*flag);
    }

    view.projection = choice(parameters, "projection", Projection::from_id)?.unwrap_or(view.projection);
    view.background = choice(parameters, "background", Background::from_id)?.unwrap_or(view.background);
    if let Some(shader) = choice(parameters, "shader", Shader::from_id)? {
        view.shader = shader;
        if index == 0 {
            view.follow_graph_model = false;
        }
    }
    if let Some(given) = parameters.get("followGraphModel") {
        if index != 0 {
            return Err(rejected("Only the default material follows the graph model"));
        }
        view.follow_graph_model = given.as_bool().ok_or_else(|| rejected("followGraphModel must be a boolean"))?;
    }
    view.technique = choice(parameters, "technique", HeightTechnique::from_id)?.unwrap_or(view.technique);
    view.mesh_info = choice(parameters, "meshInfo", MeshInfo::from_id)?.unwrap_or(view.mesh_info);
    view.diagnostic_mode = choice(parameters, "diagnosticMode", DiagnosticMode::from_id)?.unwrap_or(view.diagnostic_mode);
    view.view_channels = choice(parameters, "viewChannels", ViewChannels::from_id)?.unwrap_or(view.view_channels);
    view.color_space = choice(parameters, "colorSpace", ColorSpace::from_id)?.unwrap_or(view.color_space);

    if object(parameters, "ambient")?.is_some() {
        let given = &parameters["ambient"];
        view.ambient = AmbientLight {
            enabled: boolp(given, "enabled").unwrap_or(view.ambient.enabled),
            color: color(given, "color")?.unwrap_or(view.ambient.color),
            alpha: f32p(given, "alpha").unwrap_or(view.ambient.alpha).clamp(0.0, 1.0),
        };
    }
    view.lights = [point_light(parameters, "light1", view.lights[0])?, point_light(parameters, "light2", view.lights[1])?];

    for (id, given) in object(parameters, "material")?.into_iter().flatten() {
        let parameter = known(id)?;
        if given.is_null() {
            view.material.remove(id);
            continue;
        }

        // An explicit default (including zero luminance) can override a graph value.
        let value = material_value(parameter, given)?;
        if value == parameter.kind.default() && parameter.graph_scalar_usages().is_empty() {
            view.material.remove(id);
        } else {
            view.material.insert(id.clone(), value);
        }
    }
    for (id, given) in object(parameters, "channels")?.into_iter().flatten() {
        known(id)?;
        match given.as_bool() {
            Some(true) => view.disabled.remove(id),
            Some(false) => view.disabled.insert(id.clone()),
            None => return Err(rejected(format!("`channels.{id}` is true or false"))),
        };
    }

    view.swap_material(index);

    // Ordinary settings can grow a state file when added materials already fill its budget
    if !view.materials.is_empty() || parameters.get("material").is_some() || parameters.get("channels").is_some() {
        View3dStateFile::write(&view, session.custom_mesh_sha256(), std::io::sink()).map_err(rejected)?;
    }

    Ok(view)
}
