//! The 3D view in the Properties panel: the material model and its parameters, the lights, the
//! camera, the environment or the renderer, whichever was last asked for from the view

use std::ops::RangeInclusive;

use super::property_colors::Channels;
use craft_behavior::value::EditEvents;
use craft_behavior::{EditEvent, IconId, Value as BoundValue};
use craft_theme::Srgba;
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::{Bind, Entry, FieldLayout, LabelKind, Props as _, Show as _, ShowContainer as _, SideLabel, Sizing};
use craft_ui::display::{Icon, Picture, PictureSize, Shade, Text};
use craft_ui::form::{Field, SliderField, SliderFieldLayout};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::pickers::Select;
use craft_ui::primitives::IconSpec;
use craft_ui::sections::DropAction;
use craft_ui::style::TypeRole;
use craft_ui::text::{NumberField, TextField};
use craft_ui::value_drag::{AngleDial, AngleOrientation, Slider};
use egui::Ui;
use materialcraft_engine::View3d;
use materialcraft_engine::geom::view::{
    Background, DiagnosticMode, HeightTechnique, MaterialParameter, MaterialValue, MeshInfo, PARAMETERS, ParameterKind, PointLight, Projection, Shader,
};
use serde_json::{Value, json};

use super::{Subject, color_target::ColorTarget, for_material};
use crate::MaterialCraftApp;
use crate::i18n::{tr, trf};
use crate::properties::{caption, plain_page, section};

/// The most repeats a tiling slider reaches; typing or a command goes further
const TILING_SLIDER_LIMIT: f32 = 16.0;

/// The panel's title while it shows a part of the 3D view
pub(crate) fn title(app: &MaterialCraftApp) -> Option<String> {
    Some(format!("{} - {}", tr(super::inspected(app)?.properties_label(app)), tr("Properties")))
}

/// Draw the inspected part of the 3D view. Returns false when the panel shows something else
pub(crate) fn show(app: &mut MaterialCraftApp, ui: &mut Ui) -> bool {
    let Some(subject) = super::inspected(app) else { return false };
    show_subject(app, ui, subject, app.view3d.material_index);
    true
}

pub(crate) fn show_subject(app: &mut MaterialCraftApp, ui: &mut Ui, subject: Subject, material_index: usize) {
    // Keep each material's focused field and pending edits with its own document and slot
    let target = (app.session.document_id, subject, material_index);
    crate::properties::inspect(app, ui, ("view3d", subject.label(), target), |app, ui| match subject {
        Subject::Scene => plain_page(ui, |ui| scene_display(app, ui)),
        Subject::Mesh => plain_page(ui, |ui| {
            Text::new(super::scene_label(app)).role(TypeRole::BodyStrong).show(ui);
            if let Some(frame) = &app.view3d.shown_scene {
                let mesh = &frame.scene.mesh;
                Text::new(trf("Faces: {count}", &[("count", &mesh.triangle_count())])).show(ui);
                Text::new(trf("Vertices: {count}", &[("count", &mesh.vertex_count())])).show(ui);
            }
            let tangents = checkbox(ui, "Show vertex tangent space", app.session.view3d.vertex_tangent_space, true);
            set(app, "vertexTangentSpace", &tangents);
            mesh_parts(app, ui);
        }),
        Subject::Material => material(app, ui, material_index),
        Subject::MaterialInput(id) => plain_page(ui, |ui| material_input(app, ui, material_index, id)),
        Subject::Lights | Subject::Ambient | Subject::Point(_) => lights(app, ui, subject),
        Subject::Camera => camera(app, ui),
        Subject::Environment => plain_page(ui, |ui| environment(app, ui)),
        Subject::Renderer => renderer(app, ui),
    });
}

/// Sends a control's edits as `view.3d` commands, `params` building each from the edited value. Only what the user
/// edited is sent: a value shown again (a colour through its sRGB round trip) is no edit and renders nothing.
fn send<T>(app: &mut MaterialCraftApp, events: &EditEvents<T>, params: impl Fn(&T) -> Value) {
    let _ = crate::edit_commit::send(app, events, "view.3d", params);
}

/// Sends a control's edits of the one `view.3d` setting `parameter`
fn set<T: serde::Serialize>(app: &mut MaterialCraftApp, parameter: &str, events: &EditEvents<T>) {
    send(app, events, |value| json!({parameter: value}));
}

/// A check box and its edits
fn checkbox(ui: &mut Ui, label: &'static str, on: bool, enabled: bool) -> EditEvents<bool> {
    caption::checkbox(ui, tr(label), on, enabled)
}

/// A slider over `track` with its number, and its edits; typing may reach `typed`. Rows of whole numbers have
/// `decimals` 0.
fn slider(
    ui: &mut Ui,
    label: &'static str,
    value: f32,
    track: RangeInclusive<f32>,
    typed: Option<RangeInclusive<f32>>,
    decimals: usize,
    enabled: bool,
) -> EditEvents<f32> {
    let field = || {
        let mut field = SliderField::new(tr(label), Bind::given(f64::from(value)), f64::from(*track.start())..=f64::from(*track.end()))
            .typed_decimals(decimals)
            .enabled(enabled)
            .layout(SliderFieldLayout::Inline);
        if decimals == 0 {
            field = field.step(1.0);
        }
        if let Some(typed) = typed.clone() {
            field = field.typed_range(f64::from(*typed.start())..=f64::from(*typed.end()));
        }
        field
    };
    // The caption over the line, the track and then the number on it.
    caption::compound_field(ui, tr(label))
        .enabled(enabled)
        .show(ui, |ui, _| crate::properties::slider_events(ui, |ui| field().show(ui)))
        .inner
        .unwrap_or_default()
        .map(move |shown| if decimals == 0 { shown.round() as f32 } else { shown as f32 })
}

/// The displacement tool keeps its own plain field outside Properties.
pub(super) fn tessellation(ui: &mut Ui, value: f32) -> EditEvents<u32> {
    tessellation_field(ui, value, Field::new(tr("Tessellation factor")).layout(FieldLayout::Above))
}

/// The tessellation factors as a slider over their positions in [`View3d::TESSELLATIONS`], each position a labelled
/// mark, with the factor `value` picked. The slider steps by position, so an arrow key or a wheel notch moves to the
/// next factor and never to a value the view would snap back.
fn tessellation_field(ui: &mut Ui, value: f32, field: Field<'_>) -> EditEvents<u32> {
    let picked = View3d::nearest_tessellation(value) as u32;
    let position = View3d::TESSELLATIONS.iter().position(|&factor| factor == picked).unwrap_or(0);
    let last = View3d::TESSELLATIONS.len().saturating_sub(1);
    field
        .show(ui, |ui, _| {
            let slider = Slider::new(Bind::given(position as f64), 0.0..=last as f64)
                .label(tr("Tessellation factor"))
                .sizing(Sizing::FillWidth)
                .step(1.0)
                .marks_labelled(View3d::TESSELLATIONS.iter().enumerate().map(|(at, factor)| (at as f64, factor.to_string())))
                .value_text(picked.to_string());
            crate::widgets::slider_hover(ui, |ui| slider.show(ui))
                .events
                .map(|at| View3d::TESSELLATIONS.get(at.round().clamp(0.0, last as f64) as usize).copied().unwrap_or(1))
        })
        .inner
        .unwrap_or_default()
}

/// A repeat count: the track stops at `TILING_SLIDER_LIMIT` (or the value when higher) and typing reaches the engine's limit
fn repeats(ui: &mut Ui, label: &'static str, value: f32) -> EditEvents<f32> {
    slider(ui, label, value, *View3d::REPEATS.start()..=TILING_SLIDER_LIMIT.max(value), Some(View3d::REPEATS), 2, true)
}

/// A colour well for a linear colour, and its edits as linear colours
fn color_row(app: &mut MaterialCraftApp, ui: &mut Ui, index: usize, label: &'static str, color: [f32; 3], enabled: bool) -> EditEvents<[f32; 3]> {
    caption::field(ui, tr(label))
        .enabled(enabled)
        .show(ui, |ui, _| {
            super::property_colors::linear_input(app, ui, ("material", index, label), tr(label), Srgba::from_rgb_array(color), Channels::Rgb)
                .map(|picked| picked.to_rgb_array())
        })
        .inner
        .unwrap_or_default()
}

/// A labelled number field dragged `speed` per point, and its edits
fn number_row(ui: &mut Ui, label: &'static str, value: f32, range: RangeInclusive<f32>, speed: f32, enabled: bool) -> EditEvents<f32> {
    caption::field(ui, tr(label))
        .enabled(enabled)
        .show(ui, |ui, _| {
            let field = NumberField::named(tr(label), Bind::given(value))
                .enabled(enabled)
                .range(f64::from(*range.start())..=f64::from(*range.end()))
                .scrub_step(f64::from(speed))
                .commit_decimals(3);
            crate::properties::number_events(field.show(ui), ui)
        })
        .inner
        .unwrap_or_default()
}

/// A drop-down over `entries`, and its picks. `placeholder` shows while the value is no entry
fn choice<T: BoundValue>(ui: &mut Ui, label: &'static str, current: &T, entries: Vec<Entry<T>>, placeholder: Option<String>, enabled: bool) -> EditEvents<T> {
    crate::properties::picker_field(
        ui,
        |ui| caption::field(ui, tr(label)).enabled(enabled),
        || {
            let mut select = Select::new(tr(label), Bind::given(current.clone()), &entries).enabled(enabled);
            if let Some(placeholder) = placeholder.clone() {
                select = select.placeholder(placeholder);
            }
            select
        },
    )
}

fn note(ui: &mut Ui, text: impl Into<String>) {
    let _ = Text::new(text.into()).role(TypeRole::Caption).shade(Shade::Muted).show(ui);
}

fn scene_display(app: &mut MaterialCraftApp, ui: &mut Ui) {
    Text::new(super::scene_label(app)).role(TypeRole::BodyStrong).show(ui);
    let view = &app.session.view3d;
    for (key, label, value) in [
        ("wireframe", "Wireframe", view.wireframe),
        ("axis", "Axes", view.show_axis),
        ("grid", "Grid", view.show_grid),
        ("boundingBox", "Bounding box", view.bounding_box),
        ("lightHelpers", "Light helpers", view.light_helpers),
        ("resolution", "Resolution overlay", view.show_resolution),
        ("sceneStats", "Scene statistics", view.scene_stats),
        ("fps", "Frames per second", view.fps),
    ] {
        set(app, key, &checkbox(ui, label, value, true));
    }
    note(ui, tr("Each open package has its own view. Save a separate .mcview file to reuse camera, lighting, renderer and material settings."));
    note(
        ui,
        tr("View files exclude mesh data, graph assignments, pins and selections. Loading keeps the current mesh unless you choose to restore a known mesh."),
    );
}

fn mesh_parts(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let Some(mesh) = app.view3d.shown_scene.as_ref().map(|frame| frame.scene.mesh.clone()) else { return };
    if mesh.materials.is_empty() {
        note(ui, tr("The mesh has no parts"));
    }
    if mesh.materials.len() > materialcraft_render::MATERIAL_GROUPS {
        note(ui, tr("Only the first 64 mesh groups can be assigned"));
    }
    for part in mesh.materials.iter().take(materialcraft_render::MATERIAL_GROUPS) {
        let materials = &app.session.view3d.materials;
        let selected = materials.iter().position(|material| material.parts.contains(part)).map_or(0, |i| i + 1);
        let mut entries = vec![Entry::new(0usize, tr("Default"))];
        entries.extend(materials.iter().enumerate().map(|(i, material)| Entry::new(i + 1, material.name.clone())));
        let edit = crate::properties::picker_field(ui, |ui| caption::field(ui, part.clone()), || Select::new(part.clone(), Bind::given(selected), &entries));
        if let Some(index) = edit.iter().find_map(|event| match event {
            EditEvent::Set { after, .. } | EditEvent::Commit { after, .. } => Some(after),
            _ => None,
        }) {
            let new = *index;
            let target = if new == 0 { selected } else { new };
            let Some(added) = target.checked_sub(1).and_then(|i| materials.get(i)) else { continue };
            let mut parts: Vec<_> = added.parts.iter().filter(|name| *name != part).cloned().collect();
            if new != 0 {
                parts.push(part.clone());
            }
            app.run("view.3d", json!({"materialIndex":target,"parts":parts}));
        }
    }
}

fn camera(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let View3d {
        focal_length,
        projection,
        background,
        override_resolution,
        viewport_resolution,
        auto_clip,
        near_clip,
        far_clip,
        render_resolution,
        render_scale,
        ..
    } = app.session.view3d;

    section(ui, "view3d-camera-component", tr("Camera Component"), |ui| {
        set(app, "focalLength", &slider(ui, "Focal Length (mm)", focal_length, View3d::FOCAL_LENGTH, None, 2, true));
        let projections = Projection::ALL.iter().map(|&projection| Entry::new(projection, tr(projection.label()))).collect();
        set(app, "projection", &choice(ui, "Projection", &projection, projections, None, true).map(|projection| projection.id()));
        let backgrounds = Background::ALL.iter().map(|&background| Entry::new(background, tr(background.label()))).collect();
        set(app, "background", &choice(ui, "Background Type", &background, backgrounds, None, true).map(|background| background.id()));
        super::property_colors::row(app, ui, ColorTarget::CameraBackground);
        set(app, "overrideResolution", &checkbox(ui, "Override Render Resolution", override_resolution, true));
        set(app, "viewportResolution", &checkbox(ui, "Use viewport resolution", viewport_resolution, override_resolution));
        resolution_fields(app, ui, render_resolution, render_scale, override_resolution, override_resolution && !viewport_resolution);
        set(app, "autoClip", &checkbox(ui, "Automatic Clip Planes", auto_clip, true));
        set(app, "nearClip", &number_row(ui, "Near Clip Plane", near_clip, View3d::CLIP, 0.5, !auto_clip));
        set(app, "farClip", &number_row(ui, "Far Clip Plane", far_clip, View3d::CLIP, 5.0, !auto_clip));
        note(ui, tr("The camera resolution takes priority over the renderer while the override is enabled."));
    });
    section(ui, "view3d-camera-pose", tr("Camera pose"), |ui| {
        let View3d { yaw, pitch, distance, .. } = app.session.view3d;
        set(app, "yaw", &number_row(ui, "Yaw (degrees)", yaw, 0.0..=360.0, 0.5, true));
        set(app, "pitch", &number_row(ui, "Pitch (degrees)", pitch, -89.0..=89.0, 0.5, true));
        set(app, "distance", &number_row(ui, "Distance", distance, View3d::DISTANCE, 0.05, true));
        let limit = app.session.camera.sanitized().pan_limit;
        caption::compound(ui, |ui| {
            for (axis, label) in ["Target X", "Target Y", "Target Z"].into_iter().enumerate() {
                let target = app.session.view3d.target;
                send(app, &number_row(ui, label, target[axis], -limit..=limit, 0.01, limit > 0.0), |value| {
                    let mut updated = target;
                    updated[axis] = *value;
                    json!({"target":updated})
                });
            }
        });
    });
}

fn resolution_fields(app: &mut MaterialCraftApp, ui: &mut Ui, render_resolution: [u32; 2], render_scale: u32, enabled: bool, editable: bool) {
    let sides = (View3d::MIN_RENDER_SIDE as f32)..=(View3d::MAX_RENDER_SIDE as f32);
    let [width, height] = render_resolution;
    caption::compound(ui, |ui| {
        let widths = number_row(ui, "Render width", width as f32, sides.clone(), 4.0, editable);
        send(app, &widths, |width| json!({"renderResolution": [width.round() as u32, height]}));
        let heights = number_row(ui, "Render height", height as f32, sides, 4.0, editable);
        send(app, &heights, |height| json!({"renderResolution": [width, height.round() as u32]}));
    });
    let scales = View3d::RENDER_SCALES.iter().map(|&scale| Entry::new(scale, trf("{scale} %", &[("scale", &scale)]))).collect();
    let scale = choice(ui, "Render resolution scale", &render_scale, scales, None, enabled);
    send(app, &scale, |value| json!({"renderScale": value, "overrideResolution": true}));
}

fn lights(app: &mut MaterialCraftApp, ui: &mut Ui, subject: Subject) {
    let View3d { ambient, lights, .. } = app.session.view3d;

    if matches!(subject, Subject::Lights | Subject::Ambient) {
        section(ui, "view3d-ambient", tr("Ambient Light"), |ui| {
            light_properties(app, ui, ColorTarget::Ambient, ambient.enabled);
        });
    }
    for (index, (target, light, title)) in
        [(ColorTarget::Point1, lights[0], "Point Light 1"), (ColorTarget::Point2, lights[1], "Point Light 2")].into_iter().enumerate()
    {
        if subject != Subject::Lights && subject != Subject::Point(index) {
            continue;
        }
        let key = target.key();
        section(ui, key, tr(title), |ui| {
            light_properties(app, ui, target, light.enabled);
            send(
                app,
                &slider(ui, "Intensity", light.intensity, 0.0..=PointLight::MAX_INTENSITY, None, 2, light.enabled),
                |value| json!({key: {"intensity": value}}),
            );
            for (property, label, current, range, speed) in [
                ("yaw", "Yaw (degrees)", light.yaw, 0.0..=360.0, 0.5),
                ("pitch", "Pitch (degrees)", light.pitch, -89.0..=89.0, 0.5),
                ("distance", "Distance", light.distance, PointLight::DISTANCE, 0.05),
            ] {
                let values = number_row(ui, label, current, range, speed, light.enabled);
                send(app, &values, |value| json!({key:{property:value}}));
            }
        });
    }
}

fn light_properties(app: &mut MaterialCraftApp, ui: &mut Ui, light: ColorTarget, created: bool) {
    send(app, &checkbox(ui, "Created", created, true), |value| json!({light.key(): {"enabled": value}}));
    super::property_colors::row(app, ui, light);
}

fn environment(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let View3d { env_enabled, exposure, env_rotation, .. } = app.session.view3d;

    set(app, "envEnabled", &checkbox(ui, "Enabled", env_enabled, true));
    set(app, "exposure", &slider(ui, "Exposure", exposure, View3d::EXPOSURE, None, 2, true));
    caption::compound(ui, |ui| {
        caption::caption(ui, tr("Rotation Angle"), false);
        crate::properties::dial_and_sliders(ui).fill_width().show(ui, |ui, _| {
            // The panorama starts a quarter turn before the dial’s noon position
            let degrees = f64::from(env_rotation);
            let needle = (degrees - 90.0).rem_euclid(360.0);
            if let Some(dial) = crate::toolbar::angle_dial(ui, || {
                AngleDial::new(Bind::given(needle))
                    .label(tr("Rotation Angle"))
                    .orientation(AngleOrientation::Clockwise)
                    .range(0.0..=360.0)
                    .value_text(format!("{}°", env_rotation))
            }) {
                set(app, "envRotation", &dial.events.map(|next| degrees + (next - needle + 180.0).rem_euclid(360.0) - 180.0));
            }
            Stack::new().fill_width().show(ui, |ui, _| {
                let turns = slider(ui, "Turns", env_rotation / 360.0, 0.0..=1.0, None, 3, true);
                send(app, &turns, |value| json!({"envRotation": f64::from(*value) * 360.0}));
                set(app, "envRotation", &slider(ui, "Degrees", env_rotation, 0.0..=360.0, None, 2, true));
            });
        });
    });
    let current = &app.session.view3d.environment;
    let selected = materialcraft_engine::geom::view::environment_asset(current).map_or_else(|| current.clone(), |(id, _)| id.to_owned());
    let entries = materialcraft_engine::geom::view::ENVIRONMENTS.iter().map(|&(id, file)| Entry::new(id.to_owned(), file)).collect();
    let environment = choice(ui, "Environment image", &selected, entries, Some(selected.clone()), true);
    set(app, "environment", &environment);

    if let Some((_, file)) = materialcraft_engine::geom::view::environment_asset(&app.session.view3d.environment) {
        let store = app.thumbs.environment_previews(ui.ctx());
        let source = app.thumbs.library_source(&app.session.library);
        let key = crate::thumbs::LibraryThumb::Environment(file.into());
        let slot = DropAction::new(|_: &super::EnvironmentDrag| true).sizing(Sizing::FillWidth).show(ui, |ui, _| {
            Picture::painter(file, ThumbAspect::new(2, 1), |painter, rect| {
                store.paint_cell(painter, rect, &source, &key, None);
            })
            .extent(PictureSize::Fill)
            .description(tr("Drop an HDR environment here or onto the 3D view"))
            .show(ui);
        });
        if let Some(environment) = slot.output.dropped {
            app.run("view.3d", json!({"environment": environment.0}));
        }
    }
}

fn renderer(app: &mut MaterialCraftApp, ui: &mut Ui) {
    // Keep drag ranges fine enough for common values while accepting the full range by keyboard
    const SLIDER_MAX_SIDE_PX: f64 = 2048.0;
    const SLIDER_MAX_PATH_SAMPLES: f32 = 1024.0;
    const SLIDER_GROUND_RANGE: std::ops::RangeInclusive<f32> = -100.0..=100.0;

    let View3d {
        path_tracer,
        renderer_resolution,
        samples,
        render_time,
        show_samples,
        ambient_occlusion_opacity,
        displacement,
        backface_culling,
        diagnostic_mode,
        shadows,
        shadow_samples,
        shadow_opacity,
        sss,
        ambient_occlusion,
        transparency,
        ground_plane,
        ground_height,
        ground_shadow_intensity,
        ground_local_lights,
        ground_reflections,
        reflections_opacity,
        reflections_roughness,
        path_samples,
        ..
    } = app.session.view3d;
    let gpu = app.viewport_gpu_available() && !app.view3d.material_map_limit;
    section(ui, "view3d-render-mode", tr("Render mode"), |ui| {
        set(app, "pathTracer", &checkbox(ui, "Path tracing", path_tracer, gpu));
        if app.view3d.material_map_limit {
            note(
                ui,
                tr(
                    "This material exceeds the GPU limit of four RGB and six scalar maps. CPU rendering keeps all inputs. Path tracing and ground reflections are unavailable for this frame.",
                ),
            );
        } else if !gpu {
            note(ui, tr("CPU rendering is active. Path tracing, target samples and ground reflections require a compatible GPU. Saved settings are retained."));
        }
    });
    let path_tracer = gpu && path_tracer;

    section(ui, "view3d-render-resolution", tr("Resolution"), |ui| {
        if app.session.view3d.override_resolution {
            note(ui, tr("The camera currently overrides the renderer resolution."));
        }
        let resolution = renderer_resolution;
        let change = checkbox(ui, "Use viewport resolution", resolution.viewport, true);
        send(app, &change, |value| json!({"rendererResolution": {"viewport": value}}));
        caption::field(ui, tr("Render resolution")).enabled(!resolution.viewport).show(ui, |ui, _| {
            Stack::new().fill_width().show(ui, |ui, _| {
                for (axis, label) in ["Render width", "Render height"].into_iter().enumerate() {
                    let min = f64::from(View3d::MIN_RENDER_SIDE);
                    let field = SliderField::new(tr(label), Bind::given(f64::from(resolution.size[axis])), min..=SLIDER_MAX_SIDE_PX)
                        .layout(SliderFieldLayout::Inline)
                        .typed_range(min..=f64::from(View3d::MAX_RENDER_SIDE))
                        .typed_decimals(0)
                        .step(1.0)
                        .enabled(!resolution.viewport);
                    send(app, &crate::properties::slider_events(ui, |ui| field.show(ui)), |value| {
                        let mut size = resolution.size;
                        size[axis] = value.round() as u32;
                        json!({"rendererResolution": {"size": size}})
                    });
                }
            });
        });
        let scales = View3d::RENDER_SCALES.iter().map(|&scale| Entry::new(scale, trf("{scale}%", &[("scale", &scale)]))).collect();
        let scale = choice(ui, "Render resolution scale", &resolution.scale, scales, None, true);
        send(app, &scale, |value| json!({"rendererResolution": {"scale": value}}));
    });
    crate::properties::section_closed(ui, "view3d-renderer", tr("Renderer"), |ui| {
        let samples = slider(ui, "Samples per pixel", samples as f32, 1.0..=View3d::MAX_SAMPLES as f32, None, 0, true);
        set(app, "samples", &samples.map(|samples| samples as u32));
        let opacity = slider(ui, "Ambient occlusion opacity", ambient_occlusion_opacity, 0.0..=1.0, None, 2, true);
        set(app, "ambientOcclusionOpacity", &opacity);
        set(app, "displacement", &checkbox(ui, "Enable displacement", displacement, true));
        set(app, "backfaceCulling", &checkbox(ui, "Enable backface culling", backface_culling, true));
        let modes = DiagnosticMode::ALL.iter().map(|&mode| Entry::new(mode, tr(mode.label()))).collect();
        set(app, "diagnosticMode", &choice(ui, "Diagnostic mode", &diagnostic_mode, modes, None, true).map(|mode| mode.id()));

        // The point lights' shadows: off, or traced toward each light on the GPU (the CPU fallback traces the same)
        let modes = [("none", "No shadows"), ("rayTraced", "Ray traced")].into_iter().map(|(id, label)| Entry::new(id.to_string(), tr(label))).collect();
        let mode = if shadows { "rayTraced" } else { "none" }.to_string();
        set(app, "shadows", &choice(ui, "Shadow mode", &mode, modes, None, true).map(|mode| mode == "rayTraced"));
        let shadow_rays = slider(ui, "Shadow sample count", shadow_samples as f32, 1.0..=View3d::MAX_SHADOW_SAMPLES as f32, None, 0, shadows);
        set(app, "shadowSamples", &shadow_rays.map(|rays| rays as u32));
        set(app, "shadowOpacity", &slider(ui, "Shadow opacity", shadow_opacity, 0.0..=1.0, None, 2, shadows));
        set(app, "sss", &checkbox(ui, "Enable SSS", sss, true));
        let rays = slider(ui, "Ambient occlusion rays", ambient_occlusion as f32, 0.0..=View3d::MAX_AMBIENT_OCCLUSION as f32, None, 0, true);
        set(app, "ambientOcclusion", &rays.map(|rays| rays as u32));
        set(app, "transparency", &checkbox(ui, "Transparency (alpha)", transparency, true));
        set(app, "renderTime", &checkbox(ui, "Show render time", render_time, true));
        set(app, "showSamples", &checkbox(ui, "Show sample count", show_samples, true));
    });

    crate::properties::section_closed(ui, "view3d-ground", tr("Ground plane"), |ui| {
        let on = ground_plane;
        set(app, "groundPlane", &checkbox(ui, "Enabled", on, true));
        let height = slider(ui, "Height", ground_height, SLIDER_GROUND_RANGE, Some(View3d::GROUND_HEIGHT), 2, on);
        set(app, "groundHeight", &height);
        let shadow = slider(ui, "Shadow intensity", ground_shadow_intensity, 0.0..=1.0, None, 2, on);
        set(app, "groundShadowIntensity", &shadow);
        set(app, "groundLocalLights", &checkbox(ui, "Point lights on ground", ground_local_lights, on));

        // The path tracer's ground also mirrors the scene
        if path_tracer {
            let mirrors = ground_reflections;
            set(app, "groundReflections", &checkbox(ui, "Enable reflections", mirrors, on));
            set(app, "reflectionsOpacity", &slider(ui, "Reflections opacity", reflections_opacity, 0.0..=1.0, None, 2, on && mirrors));
            set(app, "reflectionsRoughness", &slider(ui, "Reflections roughness", reflections_roughness, 0.0..=1.0, None, 2, on && mirrors));
        }
    });

    if path_tracer {
        section(ui, "view3d-path-tracer", tr("GPU path tracer"), |ui| {
            let samples = slider(
                ui,
                "Target samples per pixel",
                path_samples as f32,
                1.0..=SLIDER_MAX_PATH_SAMPLES,
                Some(1.0..=View3d::MAX_PATH_SAMPLES as f32),
                0,
                true,
            );
            set(app, "pathSamples", &samples.map(|samples| samples as u32));
        });
    }
}

fn material_input(app: &mut MaterialCraftApp, ui: &mut Ui, index: usize, id: &str) {
    let Some(view) = super::material_view(app).as_material(index) else { return };
    let Some(parameter) = PARAMETERS.iter().find(|p| p.id == id && p.applies_to(view.shader)) else {
        note(ui, tr("This input is unavailable on the current shader."));
        return;
    };

    let name = index.checked_sub(1).and_then(|i| view.materials.get(i)).map_or_else(|| tr("Default").to_owned(), |added| added.name.clone());
    Text::new(format!("{} · {}", name, tr(view.shader.label()))).role(TypeRole::BodyStrong).show(ui);
    note(ui, tr("The switch and value belong to this material. All materials share graph assignments."));
    let assigned = super::pinned_material::assignments(app);
    parameter_row(app, ui, &view, index, parameter, &assigned);
    if !crate::properties::is_pinned(app) && crate::properties::action_button(ui, tr("All material settings")).show(ui).clicked() {
        app.view3d.material_index = index;
        super::inspect(app, Subject::Material);
    }
}

fn material(app: &mut MaterialCraftApp, ui: &mut Ui, index: usize) {
    let Some(view) = super::material_view(app).as_material(index) else { return };

    plain_page(ui, |ui| {
        if let Some(added) = index.checked_sub(1).and_then(|added| view.materials.get(added)) {
            let _ = caption::field(ui, tr("Material name")).show(ui, |ui, _| {
                let events = TextField::new(tr("Material name"), Bind::given(added.name.clone())).sizing(Sizing::FillWidth).show(ui).events;
                let _ = crate::edit_commit::commit_only(app, &events, "view.3d", |name| for_material(index, json!({"materialName": name})));
            });
        }

        note(ui, tr("Shader, values and channel switches apply to this material."));
        if index == 0
            && let Some(model) = super::pinned_material::graph_model(app)
        {
            let follow = checkbox(ui, "Use graph material model", view.follow_graph_model, true);
            set(app, "followGraphModel", &follow);
            if view.follow_graph_model && view.shader != model {
                note(
                    ui,
                    trf(
                        "The graph uses {model}. The preview uses {shader} to show its connected layers.",
                        &[("model", &tr(model.label())), ("shader", &tr(view.shader.label()))],
                    ),
                );
            } else {
                note(ui, trf("Graph model · {model}. Choosing a shader overrides it.", &[("model", &tr(model.label()))]));
            }
        }
        let shaders = Shader::ALL.iter().map(|&shader| Entry::new(shader, tr(shader.label()))).collect();
        let shader = choice(ui, "Shader", &view.shader, shaders, None, true);
        send(app, &shader, |shader| for_material(index, json!({"shader": shader.id()})));
        note(ui, tr("All materials share graph assignments, UVs, height settings, normal convention and mesh diagnostics."));
        if view.shader == Shader::MeshInfo {
            let shown = MeshInfo::ALL.iter().map(|&shown| Entry::new(shown, tr(shown.label()))).collect();
            set(app, "meshInfo", &choice(ui, "Shown on the mesh", &view.mesh_info, shown, None, true).map(|shown| shown.id()));
        }

        if view.shader.shows_height() {
            let techniques = HeightTechnique::ALL.iter().map(|&technique| Entry::new(technique, tr(technique.label()))).collect();
            set(app, "technique", &choice(ui, "Height technique", &view.technique, techniques, None, true).map(|technique| technique.id()));
        }

        if view.uses("geometryNormal") || view.uses("coatNormal") {
            set(app, "normalYFlip", &checkbox(ui, "Flip normal map Y (DirectX)", view.normal_y_flip, true));
        }
    });
    section(ui, "view3d-uvs", tr("UVs"), |ui| {
        set(app, "tiling", &repeats(ui, "Tiling", view.tiling));
        set(app, "physicalSize", &checkbox(ui, "Enable physical size from graph", view.physical_size, true));
        let [across, down] = view.uv_scale;
        caption::compound(ui, |ui| {
            send(app, &repeats(ui, "UV scale U", across), |across_now| json!({"uvScale": [across_now, down]}));
            send(app, &repeats(ui, "UV scale V", down), |down_now| json!({"uvScale": [across, down_now]}));
        });
    });

    // The assigned outputs, by usage: a parameter with one shows where its image comes from
    let assigned = super::pinned_material::assignments(app);
    let listed: Vec<&MaterialParameter> = PARAMETERS.iter().filter(|parameter| parameter.applies_to(view.shader)).collect();
    let groups: Vec<&str> = listed.iter().map(|parameter| parameter.group).fold(Vec::new(), |mut groups, name| {
        if !groups.contains(&name) {
            groups.push(name);
        }
        groups
    });

    for name in groups {
        section(ui, &format!("view3d-material-{name}"), tr(name), |ui| {
            for parameter in listed.iter().filter(|parameter| parameter.group == name) {
                parameter_row(app, ui, &view, index, parameter, &assigned);
            }

            if name == "Height" {
                set(app, "heightScaleFactor", &slider(ui, "Height scale", view.height_scale_factor(), View3d::HEIGHT_SCALE_FACTOR, None, 3, true));
                set(app, "heightLevel", &slider(ui, "Height level", view.height_level, View3d::HEIGHT_LEVEL, None, 2, true));
                let field = caption::field(ui, tr("Tessellation factor"));
                set(app, "tessellation", &tessellation_field(ui, view.tessellation, field));
            }
        });
    }

    plain_page(ui, |ui| {
        if listed.is_empty() {
            let _ = Text::new(tr("This shader has no parameters")).shade(Shade::Muted).show(ui);
        }
        if index == 0 {
            note(ui, tr("Resetting the default material also clears shared graph assignments."));
        }
        Row::new().show(ui, |ui, _| {
            if Button::new(tr("Reset Common Parameters")).show(ui).clicked() {
                app.run("view.3d.resetMaterial", for_material(index, json!({"common": true})));
            }

            if Button::new(tr("Reset Material")).show(ui).clicked() {
                app.run("view.3d.resetMaterial", for_material(index, json!({})));

                // Every material shares the assigned outputs: only the default's reset clears them
                if index == 0 {
                    app.run("view.3d.clear", json!({}));
                }
            }
        });
    });
}

/// One material parameter: a check box that switches it on and its control. One fed by a graph
/// output shows that in place of the control, since the image replaces the value
fn parameter_row(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    view: &View3d,
    index: usize,
    parameter: &MaterialParameter,
    assigned: &[super::pinned_material::Assignment],
) {
    let enabled = !view.disabled.contains(parameter.id);
    let value = view.value(parameter.id).unwrap_or_else(|| parameter.kind.default());
    let name = trf("Use {group} {label}", &[("group", &tr(parameter.group)), ("label", &tr(parameter.label))]);

    let mut switched = EditEvents::default();
    let mut changed = EditEvents::default();
    let mut restore = false;

    // Keep the switch, parameter and assignment notes in a single row
    caption::compound(ui, |ui| {
        Row::new().show(ui, |ui, _| {
            Field::new(name.clone()).side(SideLabel::new().kind(LabelKind::Hidden)).sizing(Sizing::Content).show(ui, |ui, _| {
                let check = Checkbox::new(Bind::given(enabled)).label(name.clone()).tooltip(tr("Use this parameter; off reads as if the material had none"));
                switched = crate::toolbar::checkbox::indicator(ui, check, enabled);
            });
            Stack::new().fill_width().show(ui, |ui, _| {
                if !parameter.rendered {
                    note(ui, tr("Stored only. Mesh subdivision supports height displacement without Phong smoothing."));
                } else if parameter.id == "transmissionDepth" {
                    note(ui, tr("Absorption uses a one-unit slab approximation. Thin walls use only the transmission tint."));
                } else if parameter.id == "subsurfaceRadius" {
                    note(ui, tr("Radius and anisotropy approximate light passing through the surface."));
                } else if parameter.id == "scatter" && !view.sss {
                    note(ui, tr("Enable SSS in Renderer settings to preview scattering."));
                }
                if let Some(binding) = assigned.iter().find(|binding| Some(binding.channel.id()) == parameter.usage) {
                    if parameter.group == "Subsurface" && !view.scattering_enabled(None) {
                        note(ui, tr("Subsurface scattering is off. Enable SSS in Renderer settings and Scatter on this material."));
                    }
                    caption::field(ui, tr(parameter.label)).enabled(enabled).show(ui, |ui, _| {
                        let _ = Icon::new(IconSpec::svg(IconId::new("mc-flow"))).show(ui);
                        let _ = Text::new(tr(binding.channel.label())).shade(Shade::Muted).show(ui);
                    });
                    assignment_info(app, ui, binding);
                } else {
                    changed = parameter_control(app, ui, index, parameter, value, enabled);
                    if parameter.id == "scatteringRedShift" && !view.scattering_enabled(None) {
                        note(ui, tr("Red shift takes effect when subsurface scattering is enabled."));
                    }
                    if !parameter.graph_scalar_usages().is_empty() && super::pinned_material::overrides_graph_value(app, index, parameter.id) {
                        let button = Button::new(tr("Use graph value")).show(ui);
                        ui.ctx().accesskit_node_builder(button.response.id, |node| {
                            node.set_label(trf("Use graph value for {label} in {group}", &[("group", &tr(parameter.group)), ("label", &tr(parameter.label))]));
                        });
                        restore = button.clicked();
                    }
                }
                for binding in
                    assigned.iter().filter(|binding| binding.channel != binding.channel.switch() && Some(binding.channel.switch().id()) == parameter.usage)
                {
                    note(ui, tr(binding.channel.label()));
                    assignment_info(app, ui, binding);
                }
            });
        });
    });
    send(app, &switched, |on| for_material(index, json!({"channels": {parameter.id: on}})));
    if restore {
        app.run("view.3d", for_material(index, json!({"material": {parameter.id: null}})));
    } else {
        send(app, &changed, |value| for_material(index, json!({"material": {parameter.id: value}})));
    }
}

fn assignment_info(app: &mut MaterialCraftApp, ui: &mut Ui, binding: &super::pinned_material::Assignment) {
    let source = &binding.source;
    let target = materialcraft_engine::GraphTarget { document: binding.document, graph: source.graph };
    let Ok(graph) = target.get(&app.session) else {
        note(ui, tr("Source graph unavailable"));
        return;
    };

    let Ok(node) = graph.node(source.node) else {
        note(ui, tr("Source node unavailable"));
        return;
    };

    let label = crate::graph::node_label(node);
    let pinned = super::pinned_material::is_pinned(app);
    let mode = if binding.explicit { tr("Explicit assignment") } else { tr("Automatic assignment") };
    note(ui, format!("{} · {} #{} / {} / {} #{} / {}", mode, tr("Package"), binding.document, graph.sbs_path(), label, source.node.0, source.port));
    if let Some(usage) = app.session.package(binding.document).ok().and_then(|pkg| source.usage(pkg, binding.channel)) {
        let mask = materialcraft_engine::MaterialSource::component_mask(&usage).unwrap_or("RGBA");
        note(ui, format!("{} · {} · {}", usage.name, mask, usage.color_space.as_deref().unwrap_or(tr("Unspecified"))));
    }
    if !binding.available {
        note(ui, tr("No image is available yet. The renderer uses a fallback value."));
    }
    if pinned {
        note(ui, tr("The 3D view is pinned. Unpin it to change the assignment."));
    }
    if !crate::properties::is_pinned(app) && crate::properties::action_button(ui, tr("Inspect source")).show(ui).clicked() {
        crate::properties::inspect_owner(app, target, crate::properties::OwnerProperties::Material(source.node));
    }
    if binding.explicit && !pinned && Button::new(tr("Remove channel override")).show(ui).clicked() {
        app.run("view.3d.unassign", json!({"channel":binding.channel.id()}));
    }
}

/// The control of a material parameter, and its edits
fn parameter_control(
    app: &mut MaterialCraftApp,
    ui: &mut Ui,
    index: usize,
    parameter: &MaterialParameter,
    value: MaterialValue,
    enabled: bool,
) -> EditEvents<MaterialValue> {
    match (parameter.kind, value) {
        (ParameterKind::Slider { min, max, .. }, MaterialValue::Number(number)) => {
            slider(ui, parameter.label, number, min..=max, None, 2, enabled).map(MaterialValue::Number)
        }
        (ParameterKind::Level { .. }, MaterialValue::Number(number)) => {
            slider(ui, parameter.label, number, 0.0..=1.0, None, 2, enabled).map(MaterialValue::Number)
        }
        (ParameterKind::Color { .. }, MaterialValue::Color(color)) => {
            // Surface directions and scattering distances carry data. A color well would
            // convert their displayed components through the sRGB curve.
            let labels: &[&str] = match parameter.id {
                "coatNormal" => &["Coat normal X", "Coat normal Y", "Coat normal Z"],
                "geometryNormal" => &["Normal X", "Normal Y", "Normal Z"],
                "tangent" => &["Tangent X", "Tangent Y"],
                "coatTangent" => &["Coat tangent X", "Coat tangent Y"],
                "subsurfaceRadiusScale" => &["Radius scale red", "Radius scale green", "Radius scale blue"],
                _ => return color_row(app, ui, index, parameter.label, color, enabled).map(MaterialValue::Color),
            };
            for (axis, &label) in labels.iter().enumerate() {
                let component = number_row(ui, label, color[axis], 0.0..=1.0, 0.005, enabled);
                send(app, &component, |number| {
                    let mut next = color;
                    next[axis] = *number;
                    for_material(index, json!({"material":{parameter.id:next}}))
                });
            }
            EditEvents::default()
        }
        (ParameterKind::Toggle { .. }, MaterialValue::Toggle(on)) => checkbox(ui, parameter.label, on, enabled).map(MaterialValue::Toggle),
        _ => EditEvents::default(),
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use serde_json::json;

    use super::Subject;
    use crate::{MaterialCraftApp, UiState};

    #[test]
    fn material_color_hex_edits_store_linear_rgb() {
        use egui::{Event, Key, Modifiers, accesskit::Role};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("view.3d", json!({"material": {"baseColor": [0.1, 0.2, 0.3]}})).unwrap();
        let mut harness = Harness::builder()
            .with_size(egui::vec2(640.0, 800.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(
                |ui, app: &mut MaterialCraftApp| {
                    let color = app.session.view3d.color("baseColor");
                    let events = super::color_row(app, ui, 0, "Color", color, true);
                    super::send(app, &events, |color| json!({"material": {"baseColor": color}}));
                },
                app,
            );
        harness.run();

        harness.get_by_role_and_label(Role::ColorWell, "Color").click();
        harness.run_steps(4);
        harness.get_by_label("Hex color").click();
        harness.run_steps(2);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.run_steps(2);
        harness.event(Event::Text("#808080".into()));
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        harness.run_steps(4);

        let expected = materialcraft_engine::image::srgb_to_linear(128.0 / 255.0);

        assert!(harness.state().session.view3d.color("baseColor").iter().all(|value| (value - expected).abs() < 1e-6));
    }

    #[test]
    fn a_pinned_material_keeps_its_edits_when_a_different_material_is_selected() {
        use egui::{Event, Key, Modifiers, accesskit::Role};

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        for name in ["Clay", "Paint", "Metal"] {
            app.run("view.3d.material.add", json!({"name": name})).unwrap();
        }
        for index in [2, 3] {
            app.run("view.3d", json!({"materialIndex": index, "shader": "unlit"})).unwrap();
        }
        app.view3d.material_index = 2;
        crate::view3d::inspect(&mut app, Subject::Material);
        assert!(crate::properties::toggle_pin(&mut app));

        // Paint moves to slot one while the browser selects Metal in slot two
        app.run("view.3d.material.remove", json!({"materialIndex": 1})).unwrap();
        app.view3d.material_index = 2;
        crate::view3d::inspect(&mut app, Subject::Material);
        let mut harness = Harness::builder()
            .with_size(egui::vec2(640.0, 1000.0))
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| crate::properties::show(app, ui), app);
        harness.run_steps(4);
        harness.get_by_role_and_label(Role::TextInput, "Material name").click();
        harness.run_steps(2);
        harness.key_press_modifiers(Modifiers::COMMAND, Key::A);
        harness.run_steps(2);
        harness.event(Event::Text("Lacquer".into()));
        harness.run_steps(2);
        harness.key_press(Key::Enter);
        harness.run_steps(3);
        harness.get_by_role_and_label(Role::Button, "Reset Material").scroll_to_me();
        harness.run();
        harness.get_by_role_and_label(Role::Button, "Reset Material").click();
        harness.run_steps(4);

        let app = harness.state_mut();
        let materials = &app.session.view3d.materials;
        assert_eq!(materials[0].name, "Lacquer");
        assert_eq!(materials[1].name, "Metal");
        assert_ne!(materials[0].shader, super::Shader::Unlit);
        assert_eq!(materials[1].shader, super::Shader::Unlit);
        assert_eq!(app.view3d.material_index, 2);
        assert!(crate::properties::is_pinned(app));

        app.run("view.3d.material.remove", json!({"materialIndex": 1})).unwrap();
        assert!(!crate::properties::is_pinned(app));
    }

    #[test]
    fn disabling_the_selected_light_releases_the_hidden_browser_target() {
        use crate::view3d::scene_item::SceneItem;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("view.3d", json!({"light1":{"enabled":true}, "light2":{"enabled":true}})).unwrap();
        app.view3d.browser.selected = Some(SceneItem::Light(1));
        let previous = app.view3d.active_light();

        app.run("view.3d", json!({"light2":{"enabled":false}})).unwrap();

        assert_ne!(app.view3d.active_light(), previous);
        assert!(app.session.view3d.lights[app.view3d.active_light()].enabled);

        // Disabled lights remain visible. Selecting one again must survive unrelated edits.
        app.view3d.browser.selected = Some(SceneItem::Light(previous));
        app.run("view.3d", json!({"light1":{"intensity": 2.0}})).unwrap();
        assert_eq!(app.view3d.active_light(), previous);
    }

    #[test]
    fn removing_or_replacing_an_inspected_material_does_not_select_its_successor() {
        use serde_json::json;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let ctx = egui::Context::default();
        for name in ["Clay", "Metal", "Paint"] {
            app.run("view.3d.material.add", json!({"name": name})).unwrap();
        }
        app.view3d.material_index = 1;
        let remove = |index: usize| json!({"id": "view.3d.material.remove", "params": {"materialIndex": index}});

        let rejected = crate::control::handle(&mut app, &ctx, "command.run", &remove(9));

        assert!(rejected.get("error").is_some());
        assert_eq!(app.view3d.material_index, 1);

        let removed = crate::control::handle(&mut app, &ctx, "command.run", &remove(1));
        let edit = super::for_material(app.view3d.material_index, json!({"shader": "unlit"}));
        app.run("view.3d", edit).unwrap();

        assert!(removed.get("result").is_some());
        assert_eq!(app.session.view3d.shader, materialcraft_engine::geom::view::Shader::Unlit);
        assert_ne!(app.session.view3d.materials[0].shader, app.session.view3d.shader);

        app.view3d.material_index = 2;
        app.run("view.3d.material.remove", json!({"materialIndex": 1})).unwrap();

        assert_eq!(app.view3d.material_index, 0);

        app.run("view.3d.saveDefault", json!({})).unwrap();
        app.view3d.material_index = 1;
        app.run("view.3d.reset", json!({})).unwrap();

        assert_eq!(app.view3d.material_index, 0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn check_material_selection_after_activation(use_control: bool) {
        use serde_json::json;

        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let other = app.session.document_id;
        app.run("view.3d.material.add", json!({"name": "Other paint"})).unwrap();
        app.run("file.newPackage", json!({"name": "Second"})).unwrap();
        app.run("view.3d.material.add", json!({"name": "Paint"})).unwrap();
        let active = app.session.document_id;
        app.view3d.material_index = 1;
        crate::view3d::inspect(&mut app, Subject::Material);
        assert!(crate::properties::toggle_pin(&mut app));
        let ctx = egui::Context::default();

        let activate = |app: &mut MaterialCraftApp, document| {
            let params = json!({"document": document});
            if use_control {
                let reply = crate::control::handle(app, &ctx, "command.run", &json!({"id": "package.activate", "params": params}));
                assert_eq!(reply["ok"], true, "{reply}");
            } else {
                assert!(app.run("package.activate", params).is_some());
            }
        };

        activate(&mut app, active);
        assert_eq!(app.view3d.material_index, 1, "the active package still owns the selected material");
        assert!(crate::properties::is_pinned(&app));

        activate(&mut app, other);
        assert_eq!(app.session.document_id, other);
        assert_eq!(app.session.view3d.materials.len(), 1);
        assert_eq!(app.view3d.material_index, 0, "the same slot now belongs to another material");
        assert!(!crate::properties::is_pinned(&app));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn activating_the_active_package_keeps_the_selected_material() {
        check_material_selection_after_activation(false);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn control_activation_of_the_active_package_keeps_the_selected_material() {
        check_material_selection_after_activation(true);
    }

    #[test]
    fn opening_a_graph_resets_material_selection_only_across_documents() {
        let mut app = app_with_selected_material();
        let first = app.session.document_id;
        app.run("file.newPackage", json!({"name":"Second"})).unwrap();
        app.run("view.3d.material.add", json!({"name": "Clay"})).unwrap();
        app.view3d.material_index = 1;

        app.run("graph.open", json!({"document": app.session.document_id, "graph": 0})).unwrap();

        assert_eq!(app.view3d.material_index, 1);

        app.run("graph.open", json!({"document": first, "graph": 0})).unwrap();

        assert_eq!(app.session.document_id, first);
        assert_eq!(app.session.view3d.materials.len(), 1);
        assert_eq!(app.view3d.material_index, 0);
    }

    fn app_with_selected_material() -> MaterialCraftApp {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        app.run("view.3d.material.add", json!({"name": "Paint"})).unwrap();
        app.view3d.material_index = 1;
        app
    }

    fn check_background_close_keeps_the_selected_material(close: impl FnOnce(&mut MaterialCraftApp, serde_json::Value)) {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
        let background = app.session.document_id;
        app.run("file.newPackage", json!({"name": "Second"})).unwrap();
        app.run("view.3d.material.add", json!({"name": "Paint"})).unwrap();
        app.view3d.material_index = 1;
        let active = app.session.document_id;
        let default_shader = app.session.view3d.shader;

        close(&mut app, json!({"document": background, "discard": true}));
        let edit = super::for_material(app.view3d.material_index, json!({"shader": "unlit"}));
        app.run("view.3d", edit).unwrap();

        assert!(app.session.package(background).is_err());
        assert_eq!(app.session.document_id, active);
        assert_eq!(app.session.view3d.shader, default_shader, "the edit should leave the default material alone");
        assert_eq!(app.session.view3d.materials[0].shader, super::Shader::Unlit);
    }

    #[test]
    fn control_background_close_keeps_the_selected_material() {
        check_background_close_keeps_the_selected_material(|app, params| {
            let reply = crate::control::handle(app, &egui::Context::default(), "command.run", &json!({"id": "package.close", "params": params}));
            assert_eq!(reply["ok"], true, "{reply}");
        });
    }

    #[test]
    fn app_background_close_keeps_the_selected_material() {
        check_background_close_keeps_the_selected_material(|app, params| {
            app.run("package.close", params).unwrap();
        });
    }

    #[test]
    fn closing_the_active_package_clears_the_selected_material_when_a_package_takes_over() {
        let mut app = app_with_selected_material();
        let background = app.session.document_id;
        app.run("file.newPackage", json!({"name": "Second"})).unwrap();
        app.run("view.3d.material.add", json!({"name": "Clay"})).unwrap();
        app.view3d.material_index = 1;

        app.run("package.close", json!({"discard": true})).unwrap();

        assert_eq!(app.session.document_id, background);
        assert_eq!(app.view3d.material_index, 0, "the same slot belongs to another material");
    }

    #[test]
    fn closing_the_last_package_clears_the_selected_material() {
        let mut app = app_with_selected_material();

        app.run("package.close", json!({"discard": true})).unwrap();

        assert!(!app.session.has_package());
        assert_eq!(app.view3d.material_index, 0);
    }

    /// The 3D view's Camera page lays out inside the window: its part switcher, values and dropdown labels all show, each
    /// caption above its control.
    #[test]
    fn the_camera_page_fits_its_panel_and_labels_its_dropdowns() {
        let size = egui::vec2(1440.0, 900.0);
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), UiState::default());
        crate::view3d::inspect(&mut app, Subject::Camera);
        let mut harness = Harness::builder().with_size(size).build_eframe(|cc| {
            MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
            app
        });
        harness.run_steps(6);
        for label in ["Renderer", "Focal Length (mm)", "Near Clip Plane", "Far Clip Plane", "Render width"] {
            for node in harness.query_all_by_label(label) {
                assert!(node.rect().max.x <= size.x, "{label} ends inside the window: {:?}", node.rect());
            }
        }
        // A dropdown's caption is painted above it (review on #347), so the box starts at the panel's edge with the
        // sliders, not past a caption beside it.
        let left = harness.query_all_by_label("Focal Length (mm)").map(|node| node.rect().min.x).fold(f32::INFINITY, f32::min);
        for label in ["Projection", "Background Type"] {
            let dropdown = harness.get_by_label(label).rect();
            assert!((dropdown.min.x - left).abs() < 2.0, "{label} starts at the panel's edge under its caption: {dropdown:?} from {left}");
        }
    }
}
