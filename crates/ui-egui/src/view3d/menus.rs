//! The 3D view's menu bar: Scene, Materials, Lights, Camera, Environment, Display and Renderer

use std::cell::RefCell;

use craft_ui::contract::{Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Divider;
use craft_ui::menu::{Menu, MenuBar, MenuItem, MenuTitle};
use egui::Ui;
use materialcraft_engine::Viewpoint;
use materialcraft_engine::geom::view::{HeightTechnique, MeshInfo, Shader};
use materialcraft_engine::view_cmds::SCENES;
use serde_json::json;

use super::{Subject, for_material};
use crate::MaterialCraftApp;
use crate::i18n::tr;

type MenuBody = fn(&mut MaterialCraftApp, &mut Ui);
const MENUS: &[(&str, MenuBody)] = &[
    ("Scene", scene),
    ("Materials", materials),
    ("Lights", lights),
    ("Camera", camera),
    ("Environment", environment),
    ("Display", display),
    ("Renderer", renderer),
];

pub(super) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let app = &RefCell::new(app);
    let titles = MENUS.iter().map(|&(label, body)| MenuTitle::new(tr(label), move |ui| body(&mut app.borrow_mut(), ui))).collect();
    // Share the section height with the fixed 2D row, keeping the menu's overflow behavior.
    let height = craft_ui::runtime::env::Env::of(ui).tokens.size.bar.options;
    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
    let fill = craft_ui::runtime::env::Env::of(ui).tokens.color.surface.background;
    ui.painter().rect_filled(row, 0.0, craft_ui::style::rgba_color(fill));
    MenuBar::new(tr("3D view menu"), titles).in_view(true).keyboard(false).show_at(ui, row);
}

pub(super) fn context(app: &mut MaterialCraftApp, ui: &mut Ui, opener: &egui::Response) {
    Menu::context(tr("3D view menu"), opener).show(ui, |ui, _| {
        for &(label, body) in MENUS {
            Menu::submenu_row(ui, tr(label), |ui, _| body(app, ui));
        }
    });
}

/// A noninteractive heading in the same type as the menu choices
fn heading(ui: &mut Ui, label: &'static str) {
    crate::toolbar::dropdown::heading(ui, tr(label));
}

fn lights(app: &mut MaterialCraftApp, ui: &mut Ui) {
    edit_properties(app, ui, Subject::Lights);
    Divider::horizontal().show(ui);
    command(app, ui, "Reset Lights", "view.3d.resetLights");
}

fn environment(app: &mut MaterialCraftApp, ui: &mut Ui) {
    edit_properties(app, ui, Subject::Environment);
    Divider::horizontal().show(ui);
    command(app, ui, "Reset Environment", "view.3d.resetEnvironment");
}

fn renderer(app: &mut MaterialCraftApp, ui: &mut Ui) {
    if MenuItem::new(tr("Edit settings")).show(ui).ran {
        super::inspect(app, Subject::Renderer);
    }
    Divider::horizontal().show(ui);
    let gpu = app.viewport_gpu_available();
    if gpu {
        for (label, path) in [("GPU ray tracer", false), ("GPU path tracer", true)] {
            if MenuItem::new(tr(label)).check(app.session.view3d.path_tracer == path).show(ui).ran {
                app.run("view.3d", json!({"pathTracer": path}));
            }
        }
    }
    if !gpu || super::renderer_label(app) == Some("CPU ray tracer") {
        if gpu {
            Divider::horizontal().show(ui);
        }
        heading(ui, "CPU ray tracer (automatic)");
    }
}

/// A menu item that runs a command without parameters
fn command(app: &mut MaterialCraftApp, ui: &mut Ui, label: &'static str, id: &str) {
    if MenuItem::new(tr(label)).show(ui).ran {
        app.run(id, json!({}));
    }
}

/// The item that shows a part of the view in the Properties panel
fn edit_properties(app: &mut MaterialCraftApp, ui: &mut Ui, subject: Subject) {
    if MenuItem::new(tr("Edit properties")).show(ui).ran {
        super::inspect(app, subject);
    }
}

/// A check row that switches one boolean `view.3d` setting and leaves the menu open
fn toggle(app: &mut MaterialCraftApp, ui: &mut Ui, label: &'static str, parameter: &str, on: bool) {
    if MenuItem::new(tr(label)).check(on).keep_open(true).show(ui).ran {
        app.run("view.3d", json!({parameter: !on}));
    }
}

/// The regular primitives and the material preview meshes.
const SCENE_GROUPS: [&[&str]; 2] =
    [&["cube", "cylinder", "plane", "plane_hi_res", "sphere"], &["cloth", "material_ball", "rounded_cube", "rounded_cylinder", "sphere_2_tiles", "torus"]];

fn scene(app: &mut MaterialCraftApp, ui: &mut Ui) {
    for (index, group) in SCENE_GROUPS.iter().enumerate() {
        if index > 0 {
            Divider::horizontal().show(ui);
        }
        scene_meshes(app, ui, group);
    }

    let custom = app.session.custom_mesh.as_ref().map(|(name, _)| name.clone());
    if let Some(name) = custom
        && MenuItem::new(name).check(app.session.view3d.scene == "custom").show(ui).ran
    {
        app.run("view.3d", json!({"scene": "custom"}));
    }

    Menu::submenu_row(ui, tr("More meshes"), |ui, _| {
        scene_meshes(app, ui, &["hollow_box", "inner_box"]);
        if MenuItem::new(tr("Load mesh...")).show(ui).ran {
            crate::web_files::load_mesh(app);
        }
    });

    Divider::horizontal().show(ui);
    let uv = app.session.view2d.uv;
    if MenuItem::new(tr("Display UVs in 2D View")).check(uv).show(ui).ran {
        app.run("view.2d", json!({"uv": !uv}));
    }

    Divider::horizontal().show(ui);
    if MenuItem::new(tr("Create 3D Resource From Current Scene...")).show(ui).ran {
        super::output::request_mesh(app, ui.ctx(), "view.3d.createResource");
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        Divider::horizontal().show(ui);
        for (label, with_mesh) in [("Load State File...", false), ("Load State File With Mesh...", true)] {
            if MenuItem::new(tr(label)).show(ui).ran {
                super::output::load_state(app, with_mesh);
            }
        }
    }

    Divider::horizontal().show(ui);
    #[cfg(not(target_arch = "wasm32"))]
    if MenuItem::new(tr("Save Current State...")).show(ui).ran {
        super::output::save_state(app);
    }
    if MenuItem::new(tr("Save Current State As Default")).show(ui).ran {
        super::save_default(app);
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        Divider::horizontal().show(ui);
        if MenuItem::new(tr("Export tessellated mesh...")).show(ui).ran {
            super::output::request_mesh(app, ui.ctx(), "view.3d.exportGeometry");
        }

        if MenuItem::new(tr("Export scene with layers...")).show(ui).ran {
            super::output::request_mesh(app, ui.ctx(), "view.3d.exportLayers");
        }
    }

    Divider::horizontal().show(ui);
    command(app, ui, "Reset Scene", "view.3d.reset");
}

fn scene_meshes(app: &mut MaterialCraftApp, ui: &mut Ui, meshes: &[&str]) {
    for (id, label) in meshes.iter().filter_map(|id| SCENES.iter().find(|(scene, _)| scene == id)) {
        if MenuItem::new(tr(label)).check(app.session.view3d.scene == *id).show(ui).ran {
            app.run("view.3d", json!({"scene": id}));
        }
    }
}

fn materials(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let mesh = app.view3d.shown_scene.as_ref().map(|frame| frame.scene.mesh.clone());
    let parts = mesh.as_ref().map_or(&[][..], |mesh| mesh.materials.as_slice());
    let view = &app.session.view3d;
    let label = if view.material.is_empty() && view.disabled.is_empty() { tr("Default").to_string() } else { tr("Default (overridden)").to_string() };
    Menu::submenu_row(ui, label, |ui, _| material_menu(app, ui, 0, parts));

    for index in 1..=app.session.view3d.materials.len() {
        let Some(added) = app.session.view3d.materials.get(index - 1) else { break };
        let mut label = added.name.clone();
        if !parts.iter().take(materialcraft_render::MATERIAL_GROUPS).any(|part| added.parts.contains(part)) {
            label = format!("{label} ({})", tr("unused"));
        }
        if added.overridden() {
            label = format!("{label} ({})", tr("overridden"));
        }
        Menu::submenu_row(ui, label, |ui, _| material_menu(app, ui, index, parts));
    }

    Divider::horizontal().show(ui);
    if MenuItem::new(tr("Add")).show(ui).ran {
        super::material_name_dialog::open(app);
    }
}

/// The submenu of material `index` (0 the default, 1 onward the added ones): its properties, shader and resets; an added
/// one also lists the mesh's parts to give it and removes it
fn material_menu(app: &mut MaterialCraftApp, ui: &mut Ui, index: usize, parts: &[String]) {
    if MenuItem::new(tr("Edit properties")).show(ui).ran {
        app.view3d.material_index = index;
        super::inspect(app, Subject::Material);
    }
    Divider::horizontal().show(ui);
    for &shader in Shader::ALL {
        shader_item(app, ui, shader, index);
    }

    Divider::horizontal().show(ui);
    if MenuItem::new(tr("Reset Common Parameters")).show(ui).ran {
        app.run("view.3d.resetMaterial", for_material(index, json!({"common": true})));
    }
    Divider::horizontal().show(ui);
    if MenuItem::new(tr("Reset Material")).show(ui).ran {
        app.run("view.3d.resetMaterial", for_material(index, json!({})));

        // Only the default's reset clears the shared graph outputs
        if index == 0 {
            app.run("view.3d.clear", json!({}));
        }
    }
    Divider::horizontal().show(ui);
    if index == 0 {
        command(app, ui, "Clear material assignments", "view.3d.clear");
        return;
    }

    heading(ui, "Mesh parts");
    if parts.is_empty() {
        MenuItem::new(tr("The mesh has no parts")).enabled(false).show(ui);
    } else if parts.len() > materialcraft_render::MATERIAL_GROUPS {
        MenuItem::new(tr("Only the first 64 mesh groups can be assigned")).enabled(false).show(ui);
    }

    for part in parts.iter().take(materialcraft_render::MATERIAL_GROUPS) {
        let Some(given) = app.session.view3d.materials.get(index - 1).map(|added| &added.parts) else { return };
        let on = given.contains(part);
        if MenuItem::new(part.clone()).check(on).keep_open(true).show(ui).ran {
            let mut chosen: Vec<&String> = given.iter().filter(|other| *other != part).collect();
            if !on {
                chosen.push(part);
            }
            app.run("view.3d", json!({"materialIndex": index, "parts": chosen}));
        }
    }

    Divider::horizontal().show(ui);
    if MenuItem::new(tr("Remove material")).show(ui).ran {
        app.run("view.3d.material.remove", json!({"materialIndex": index}));
    }
}

/// A shader in a material's submenu: one with height opens its techniques, the mesh information
/// shader opens what it can show
fn shader_item(app: &mut MaterialCraftApp, ui: &mut Ui, shader: Shader, index: usize) {
    let view = &super::material_view(app);
    let selected = index.checked_sub(1).and_then(|slot| view.materials.get(slot)).map_or(view.shader, |added| added.shader);
    let (current, technique, mesh_info) = (selected == shader, view.technique, view.mesh_info);
    let label = if shader == Shader::default() { format!("{} [{}]", tr(shader.label()), tr("Default")) } else { tr(shader.label()).to_string() };

    if shader == Shader::MeshInfo {
        Menu::submenu_row(ui, label, |ui, _| {
            for &shown in MeshInfo::ALL {
                if MenuItem::new(tr(shown.label())).check(current && mesh_info == shown).show(ui).ran {
                    app.run("view.3d", for_material(index, json!({"shader": shader.id(), "meshInfo": shown.id()})));
                }
            }
        });
    } else if shader.shows_height() {
        Menu::submenu_row(ui, label, |ui, _| {
            for &choice in HeightTechnique::ALL {
                if MenuItem::new(tr(choice.label())).check(current && technique == choice).show(ui).ran {
                    app.run("view.3d", for_material(index, json!({"shader": shader.id(), "technique": choice.id()})));
                }
            }
        });
    } else if MenuItem::new(label).check(current).show(ui).ran {
        app.run("view.3d", for_material(index, json!({"shader": shader.id()})));
    }
}

fn camera(app: &mut MaterialCraftApp, ui: &mut Ui) {
    edit_properties(app, ui, Subject::Camera);
    Divider::horizontal().show(ui);

    // Route catalog shortcuts through the runtime to view3d::fired
    MenuItem::command("view3d.frame").show(ui);
    Divider::horizontal().show(ui);
    heading(ui, "Viewpoint");
    for viewpoint in Viewpoint::ALL {
        if MenuItem::new(tr(viewpoint.label)).show(ui).ran {
            app.run("view.3d.viewpoint", json!({"name": viewpoint.id}));
        }
    }

    Divider::horizontal().show(ui);
    MenuItem::command("view3d.saveRender").show(ui);
    MenuItem::command("view3d.copyRender").show(ui);

    Divider::horizontal().show(ui);
    MenuItem::command("view3d.resetCamera").show(ui);
    MenuItem::command("view3d.resetSelected").show(ui);
}

fn display(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let materialcraft_engine::View3d {
        wireframe, show_axis, backface_culling, bounding_box, show_grid, light_helpers, show_resolution, scene_stats, fps, ..
    } = app.session.view3d;

    toggle(app, ui, "Wireframe", "wireframe", wireframe);

    Divider::horizontal().show(ui);
    toggle(app, ui, "Axis", "axis", show_axis);
    toggle(app, ui, "Backface culling", "backfaceCulling", backface_culling);
    toggle(app, ui, "Bounding box", "boundingBox", bounding_box);
    toggle(app, ui, "Grid", "grid", show_grid);
    if MenuItem::new(tr("Light")).check(light_helpers).keep_open(true).tooltip(tr("Show the positions of created point lights")).show(ui).ran {
        app.run("view.3d", json!({"lightHelpers": !light_helpers}));
    }

    Divider::horizontal().show(ui);
    toggle(app, ui, "Resolution", "resolution", show_resolution);
    toggle(app, ui, "Scene stats", "sceneStats", scene_stats);
    toggle(app, ui, "FPS", "fps", fps);
}
