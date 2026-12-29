//! Commands of the 3D view's menus beyond `view.3d`: viewpoints, framing, resets and state files.

use serde_json::Value as J;
#[cfg(not(target_arch = "wasm32"))]
use serde_json::json;

use crate::commands::{CommandSpec, always, bad, boolp, f32p, strp};
use crate::view3d_state_file::View3dStateFile;
use crate::{Result, Session, Viewpoint, cmd};
use materialcraft_geom::view::{SceneMaterial, View3d};

pub(crate) fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(
            "view.3d.viewpoint",
            "Viewpoint",
            [],
            None,
            "{name: default|front|right|back|left|top|bottom} turns the camera to look at the mesh from there, at the same distance",
            always,
            viewpoint
        ),
        cmd!(
            "view.3d.frame",
            "Frame",
            [],
            None,
            "{aspect? (viewport width / height, default 1)} centers the mesh and moves the camera to where all of it is in view",
            always,
            |session, parameters| {
                let mut framed = session.view3d.clone();
                framed.target = [0.0; 3];
                framed.distance = framed.framing_distance_for_aspect(f32p(parameters, "aspect").unwrap_or(1.0));

                apply_edit(session, "view.3d.frame", framed)
            }
        ),
        cmd!(
            "view.3d.resetCamera",
            "Reset Position",
            [],
            None,
            "{properties? (also the lens, projection, background, resolution and clip planes)} puts the camera back where a new view has it",
            always,
            |session, parameters| {
                let properties = boolp(parameters, "properties").unwrap_or(false);
                let reset = if properties { session.view3d.with_default_camera() } else { session.view3d.with_default_position() };

                apply_edit(session, "view.3d.resetCamera", reset)
            }
        ),
        cmd!("view.3d.resetLights", "Reset Lights", [], None, "{} the ambient light on and black, the point lights off", always, |session, _| {
            apply_edit(session, "view.3d.resetLights", session.view3d.with_default_lights())
        }),
        cmd!(
            "view.3d.resetEnvironment",
            "Reset Environment",
            [],
            None,
            "{} restore studio lighting at its default angle and zero exposure",
            always,
            |session, _| { apply_edit(session, "view.3d.resetEnvironment", session.view3d.with_default_environment()) }
        ),
        cmd!(
            "view.3d.resetMaterial",
            "Reset Material",
            [],
            None,
            "{common? (only the parameters several shaders share; the shader stays), materialIndex? (an added material, 1 onward; the default when absent)} puts the material model back to its defaults; the assigned images stay",
            always,
            reset_material
        ),
        cmd!(
            "view.3d.material.add",
            "Add",
            [],
            None,
            "{name? (default `Material`)} adds a material to the scene, on no mesh part yet: give it parts with `view.3d` {materialIndex, parts}",
            always,
            add_material
        ),
        cmd!(
            "view.3d.material.remove",
            "Remove material",
            [],
            None,
            "{materialIndex (1 onward)} removes an added material; its mesh parts show the default material again",
            always,
            remove_material
        ),
        cmd!(
            "view.3d.saveDefault",
            "Save Current State As Default",
            [],
            None,
            "{} makes the current 3D view the one a reset goes back to",
            always,
            |session, _| {
                session.default_view3d = Some(session.view3d.clone());
                Ok(view(session))
            }
        ),
        cmd!(
            "view.3d.saveState",
            "Save Current State...",
            [],
            None,
            "{path} writes view settings to .mcview, excluding mesh data, graph bindings and selections",
            always,
            save_state
        ),
        cmd!(
            "view.3d.loadState",
            "Load State File...",
            [],
            None,
            "{path, mesh?: bool} restores view settings, optionally switching to a known mesh. Reports any adjustments in warnings",
            always,
            load_state
        ),
    ]
}

// Even a new camera angle can overflow a state filled by material names
fn apply_edit(session: &mut Session, command: &str, edited: View3d) -> Result<J> {
    if !edited.materials.is_empty() {
        View3dStateFile::write(&edited, session.custom_mesh_sha256(), std::io::sink()).map_err(|reason| bad(command, reason))?;
    }

    session.view3d = edited;
    Ok(view(session))
}

fn view(session: &Session) -> J {
    serde_json::to_value(&session.view3d).unwrap_or(J::Null)
}

/// The added material `materialIndex` names (1 onward), or the default (0) when the parameter is absent
fn material_index(session: &Session, command: &str, parameters: &J, default: Option<usize>) -> Result<usize> {
    let index = match parameters.get("materialIndex") {
        Some(value) => value.as_u64().and_then(|index| usize::try_from(index).ok()),
        None => default,
    };

    index
        .filter(|&index| index <= session.view3d.materials.len() && (index > 0 || default.is_some()))
        .ok_or_else(|| bad(command, "`materialIndex` names no material"))
}

fn reset_material(session: &mut Session, parameters: &J) -> Result<J> {
    let index = material_index(session, "view.3d.resetMaterial", parameters, Some(0))?;
    let common = boolp(parameters, "common").unwrap_or(false);
    let mut current = session.view3d.clone();
    current.swap_material(index);
    let mut edited = if index == 0 {
        current.with_default_material(common)
    } else {
        // An added material resets its own shader and values only: the mesh and its relief belong to the whole view
        let fresh = current.with_default_material(common);
        View3d { shader: fresh.shader, material: fresh.material, disabled: fresh.disabled, ..current }
    };
    edited.swap_material(index);

    apply_edit(session, "view.3d.resetMaterial", edited)
}

fn add_material(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.material.add";
    if session.view3d.materials.len() >= View3d::MAX_MATERIALS {
        return Err(bad(COMMAND, format!("a scene holds at most {} added materials", View3d::MAX_MATERIALS)));
    }

    let name = strp(parameters, "name").map(str::trim).filter(|name| !name.is_empty()).unwrap_or("Material");
    if name.len() as u64 > View3dStateFile::MAX_BYTES {
        return Err(bad(COMMAND, "too large for a 3D view state"));
    }

    session.view3d.materials.push(SceneMaterial { name: name.into(), ..SceneMaterial::default() });
    if let Err(error) = View3dStateFile::write(&session.view3d, session.custom_mesh_sha256(), std::io::sink()) {
        session.view3d.materials.pop();
        return Err(bad(COMMAND, error));
    }

    let mut result = view(session);
    result["materialIndex"] = J::from(session.view3d.materials.len());
    Ok(result)
}

fn remove_material(session: &mut Session, parameters: &J) -> Result<J> {
    let index = material_index(session, "view.3d.material.remove", parameters, None)?;
    session.view3d.materials.remove(index - 1);
    Ok(view(session))
}

fn viewpoint(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.viewpoint";
    let name = strp(parameters, "name").ok_or_else(|| bad(COMMAND, "`name` is required"))?;
    let viewpoint = Viewpoint::of(name).ok_or_else(|| bad(COMMAND, format!("unknown viewpoint `{name}`")))?;

    let edited = View3d { yaw: viewpoint.yaw, pitch: viewpoint.pitch, target: [0.0; 3], ..session.view3d.clone() };

    apply_edit(session, COMMAND, edited)
}

#[cfg(not(target_arch = "wasm32"))]
fn save_state(session: &mut Session, parameters: &J) -> Result<J> {
    const COMMAND: &str = "view.3d.saveState";
    let path = strp(parameters, "path").ok_or_else(|| bad(COMMAND, "`path` is required"))?;
    let mesh_sha256 = session.custom_mesh_sha256();
    if session.view3d.scene == "custom" && mesh_sha256.is_none() && session.view3d.materials.iter().any(|material| !material.parts.is_empty()) {
        return Err(bad(COMMAND, "cannot identify the custom mesh for the assigned materials"));
    }

    // A default view fits in one buffer without reserving the entire state limit
    const INITIAL_STATE_BYTES: usize = 4 * 1024;
    let mut text = Vec::with_capacity(INITIAL_STATE_BYTES);
    View3dStateFile::write(&session.view3d, mesh_sha256, &mut text).map_err(|reason| bad(COMMAND, format!("{path}: {reason}")))?;

    materialcraft_formats::write_atomic(std::path::Path::new(path), &text)?;
    Ok(json!({ "path": path }))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_state(session: &mut Session, parameters: &J) -> Result<J> {
    use std::io::Read;

    const COMMAND: &str = "view.3d.loadState";
    let path = strp(parameters, "path").ok_or_else(|| bad(COMMAND, "`path` is required"))?;
    let failed = |reason: String| bad(COMMAND, format!("{path}: {reason}"));

    // Opening a named pipe may wait indefinitely for a writer
    if !std::fs::metadata(path).map_err(|error| failed(error.to_string()))?.is_file() {
        return Err(failed("not a regular file".into()));
    }

    // Read no more than a state can be, so a wrong file cannot fill the memory
    let mut text = String::new();
    let file = std::fs::File::open(path).map_err(|error| failed(error.to_string()))?;
    file.take(View3dStateFile::MAX_BYTES + 1).read_to_string(&mut text).map_err(|error| failed(error.to_string()))?;
    if text.len() as u64 > View3dStateFile::MAX_BYTES {
        return Err(failed("too large for a 3D view state".into()));
    }

    let state = View3dStateFile::parse(&text).map_err(failed)?;
    drop(text);

    // The mesh changes only when asked for, and only to one this session can show
    let with_mesh = boolp(parameters, "mesh").unwrap_or(false);
    let known = crate::view_cmds::SCENES.iter().any(|(id, _)| *id == state.view.scene) || (state.view.scene == "custom" && session.custom_mesh.is_some());
    let scene = if with_mesh && known { state.view.scene.clone() } else { session.view3d.scene.clone() };

    // Unidentified legacy custom assignments cannot safely follow a replacement with matching group names
    let same_mesh =
        scene == state.view.scene && (scene != "custom" || state.mesh_sha256.as_deref().is_some_and(|digest| Some(digest) == session.custom_mesh_sha256()));
    if !same_mesh && state.view.materials.iter().any(|material| !material.parts.is_empty()) {
        return Err(failed("the material assignments require the original mesh".into()));
    }

    // A file can hold anything: its numbers are put in range before they are used
    let mut warnings = Vec::new();
    if !same_mesh {
        warnings.push(if with_mesh {
            "The original mesh could not be restored. The current mesh was kept."
        } else {
            "The current mesh was kept. Choose the mesh option to restore the saved scene."
        });
    }
    let mut loaded = state.view.clone().sanitized();
    if loaded != state.view {
        warnings.push("Unsupported or out-of-range settings were adjusted.");
    }
    loaded.scene = scene;
    crate::view3d_update::validate_parts(session, &loaded, COMMAND)?;
    loaded.target = session.camera.clamp_target(loaded.target);
    if loaded.target != state.view.target {
        warnings.push("The camera target was restricted to the current pan limit.");
    }
    if !crate::view_cmds::ENVIRONMENTS.iter().any(|(id, _)| *id == loaded.environment) {
        loaded.environment = session.view3d.environment.clone();
        warnings.push("The saved environment was unavailable. The current environment was kept.");
    }

    View3dStateFile::write(&loaded, session.custom_mesh_sha256(), std::io::sink()).map_err(failed)?;
    session.view3d = loaded;
    let mut restored = view(session);
    if !warnings.is_empty() {
        restored["warnings"] = json!(warnings);
    }
    Ok(restored)
}

#[cfg(target_arch = "wasm32")]
fn save_state(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("view.3d.saveState", "the browser has no files to save a state to"))
}

#[cfg(target_arch = "wasm32")]
fn load_state(_: &mut Session, _: &J) -> Result<J> {
    Err(bad("view.3d.loadState", "the browser has no files to load a state from"))
}
