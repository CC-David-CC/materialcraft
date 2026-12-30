//! The 3D view: the assigned material channels on a mesh, rendered by `materialcraft-render`.
//! A menu bar (Scene, Materials, Lights, Camera, Environment, Display, Renderer), a strip of tool
//! and display buttons beside the picture with its helpers drawn over it, and a bar with the channels,
//! the color space and the render's progress. The parts of the view (material, lights, camera, environment,
//! renderer) open in the Properties panel.
//!
//! Dragging orbits the camera, the middle button pans, the wheel and the right button zoom; see
//! [`navigation`] for the rest. The picture is kept up to date by [`frame`].

mod area_edit;
#[cfg(not(target_arch = "wasm32"))]
mod build_job;
mod color_modes;
mod color_target;
mod display_bar;
mod environment_drag;
mod frame;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use frame::collect_builds;
mod frame_change;
mod frame_job;
mod frame_scene;
#[cfg(not(target_arch = "wasm32"))]
mod gpu_view;
mod material_name;
mod material_name_dialog;
pub(crate) mod property_colors;
pub(crate) use material_name_dialog::is_open as material_name_dialog_open;
pub(crate) use material_name_dialog::show as show_material_name_dialog;
mod menus;
mod navigation;
mod output;
mod pinned_material;

/// Keep editing in unscaled UV units while showing the model and values used by the renderer.
pub(crate) fn material_view(app: &crate::MaterialCraftApp) -> std::borrow::Cow<'_, materialcraft_engine::View3d> {
    let mut view = std::borrow::Cow::Borrowed(&app.session.view3d);
    if view.follow_graph_model
        && let Some(shader) = pinned_material::preview_model(app)
    {
        view.to_mut().shader = shader;
    }
    pinned_material::apply_scalars(app, &mut view);
    view
}
pub(crate) use output::displayed_mesh;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use output::{MeshExport, RenderExport, displayed_layers, poll_render};
pub(crate) use pinned_material::{active_material_nodes, cook_graphs, cook_previews, is_pinned, refresh_pin, toggle_pin};
mod overlay;
mod overlay_line;
mod overlay_mark;
mod overlays;
mod pending_pick;
pub(crate) mod properties;
mod relief_job;
mod scene_browser;
mod scene_item;
mod scene_row;
mod scene_rows;
mod sight;
mod subject;
mod tool;
mod tool_strip;
mod view3d_state;
#[cfg(not(target_arch = "wasm32"))]
mod viewport_job;

use craft_behavior::GesturePhase;
use craft_ui::canvas::{Canvas, NavigationOptions, ToolHost, tool_pass};
use craft_ui::contract::{Gap, LeastWidth, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::display::{Picture, PictureSize};
use craft_ui::layout_components::{Row, Stack};
use craft_ui::list::ThumbAspect;
use craft_ui::runtime::env::Env;
use craft_ui::sections::DropAction;
use craft_ui::style::{Ink, StyleCx, TypeRole};
use egui::{Rect, Ui, UiBuilder, pos2, vec2};
use materialcraft_engine::view_cmds::SCENES;
use serde_json::json;

pub(crate) use environment_drag::EnvironmentDrag;
pub use subject::Subject;
pub use tool::Tool;
pub use view3d_state::View3dState;

use crate::MaterialCraftApp;
use crate::commands::VIEW3D_SCOPE;
use crate::data_colors::ViewportInk;
use crate::graph_drag_payload::GraphDragPayload;
use crate::i18n::tr;
use crate::view_lettering;
use crate::viewport_toolbar::{self, Toolbar};

/// The name of the shown mesh: a loaded mesh's file name, else the built-in scene's label
pub fn scene_label(app: &MaterialCraftApp) -> String {
    let id = &app.session.view3d.scene;
    if id == "custom"
        && let Some((name, _)) = &app.session.custom_mesh
    {
        return name.clone();
    }

    SCENES.iter().find(|(scene, _)| scene == id).map_or(id.as_str(), |(_, label)| label).to_string()
}

/// The renderers the 3D view picks between, in menu order: (backend, English label)
pub(crate) const RENDERERS: [(&str, &str); 3] = [("gpu", "GPU ray tracer"), ("gpuPath", "GPU path tracer"), ("cpu", "CPU ray tracer")];

/// The English label of the renderer that drew the shown frame, `None` before the first frame
pub fn renderer_label(app: &MaterialCraftApp) -> Option<&'static str> {
    // A path tracer pass drew the shown GPU frame; a moving camera's frames come from the ray tracer
    let backend = match app.view3d.backend() {
        "gpu" if app.view3d.shown_scene.as_ref().is_some_and(|scene| scene.view.path_tracer) => "gpuPath",
        backend => backend,
    };
    RENDERERS.iter().find(|(id, _)| *id == backend).map(|(_, label)| *label)
}

/// The editing target stays selected while a preview or fallback draws an individual frame
fn selected_renderer(app: &MaterialCraftApp) -> &'static str {
    if !app.viewport_gpu_available() {
        "CPU ray tracer"
    } else if app.session.view3d.path_tracer {
        "GPU path tracer"
    } else {
        "GPU ray tracer"
    }
}

/// The frame's rect inside the area.
pub(crate) fn picture_rect(app: &MaterialCraftApp, area: Rect) -> Rect {
    frame::shown_rect(app, area)
}

pub(crate) use navigation::fired;

/// `view.3d` parameters `params` for material `index`: the default (0) takes them as they are, an added one (1 onward)
/// with its index
fn for_material(index: usize, mut params: serde_json::Value) -> serde_json::Value {
    if index > 0 {
        params["materialIndex"] = serde_json::json!(index);
    }
    params
}

/// Show a part of the 3D view in the Properties panel, until something else is selected
pub(crate) fn inspect(app: &mut MaterialCraftApp, subject: Subject) {
    crate::properties::clear_breadcrumb(app);
    if let Subject::Point(index) = subject {
        app.view3d.browser.selected = Some(scene_item::SceneItem::Light(index));
    }
    app.view3d.inspected = Some((subject, crate::properties::panel_context(app)));
    app.ui.dock.focus(crate::docking::Panel::Properties);
}

/// Stop showing a part of the 3D view in the Properties panel
pub(crate) fn uninspect(app: &mut MaterialCraftApp) {
    app.view3d.inspected = None;
}

/// The part of the 3D view the Properties panel shows, if it still shows one
pub(crate) fn inspected(app: &MaterialCraftApp) -> Option<Subject> {
    let (subject, context) = app.view3d.inspected?;
    (context == crate::properties::panel_context(app)).then_some(subject)
}

pub(crate) fn clear_stale_inspection(app: &mut MaterialCraftApp) {
    if app.view3d.inspected.is_some_and(|(_, context)| context != crate::properties::panel_context(app)) {
        app.view3d.inspected = None;
    }
}

pub(super) fn frame_view(app: &mut MaterialCraftApp, ctx: &egui::Context) {
    let rect = app.view3d.viewport.unwrap_or_else(|| Rect::from_min_size(pos2(0.0, 0.0), vec2(1.0, 1.0)));
    let (width, height) = frame::frame_pixels(&app.session.view3d, rect, ctx.pixels_per_point());
    let aspect = width as f32 / height as f32;

    app.run("view.3d.frame", json!({"aspect": aspect}));
}

/// Make the current view the one a reset and a new document start from, now and after a restart
fn save_default(app: &mut MaterialCraftApp) {
    if app.run("view.3d.saveDefault", json!({})).is_some() {
        app.ui.prefs.default_view3d = app.session.default_view3d.clone();
        app.toast(tr("Saved as the default 3D view"), false);
    }
}

/// The view with menus, movable tools and display bars, and the scene browser beside the picture.
pub fn show(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let _ = Stack::new().gap(Gap::None).sizing(Sizing::Fill).show(ui, |ui, _| {
        menus::show(app, ui);

        let env = Env::of(ui);
        let side = env.tokens.size.control.sm;
        let bars = [(Toolbar::Display, display_bar::floating_width(side)), (Toolbar::Tools, tool_strip::floating_width(side + env.tokens.space.gap.tight))];
        viewport_toolbar::show(
            app,
            ui,
            &bars,
            |bar, app, ui, vertical| {
                if bar == Toolbar::Tools { tool_strip::show(app, ui, vertical) } else { display_bar::show(app, ui) }
            },
            scene,
        );
    });
}

fn scene(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let _ = Row::new().gap(Gap::None).sizing(Sizing::Fill).show(ui, |ui, _| {
        if app.view3d.scene_browser {
            let browser = Stack::new().sizing(Sizing::FillHeight).width(LeastWidth::SideMenu);
            let _ = browser.show(ui, |ui, _| {
                scene_browser::show(app, ui);
            });
        }
        picture(app, ui);
    });
}

/// The picture: the rendered frame on a canvas whose tool gives the gestures, the helpers over it, the notices, and
/// the drop of a graph that applies its outputs.
fn picture(app: &mut MaterialCraftApp, ui: &mut Ui) {
    let slot = DropAction::new(|_: &EnvironmentDrag| true).sizing(Sizing::Fill).show(ui, |ui, _| {
        let accepting_environment = DropAction::<EnvironmentDrag>::accepting(ui);
        picture_with_graph_drop(app, ui, accepting_environment);
    });
    if let Some(environment) = slot.output.dropped {
        app.run("view.3d", json!({"environment": environment.0}));
    }
}

fn picture_with_graph_drop(app: &mut MaterialCraftApp, ui: &mut Ui, accepting_environment: bool) {
    let mut navigation = NavigationOptions::default();
    navigation.invert_wheel_zoom = app.ui.prefs.invert_zoom;
    let mut dropped = None;

    let _ = Stack::new().sizing(Sizing::Fill).command_scope(VIEW3D_SCOPE).show(ui, |ui, _| {
        let slot = DropAction::new(|_: &GraphDragPayload| true).sizing(Sizing::Fill).show(ui, |ui, _| {
            let accepting = DropAction::<GraphDragPayload>::accepting(ui);
            let canvas = Canvas::new(tr("3D view")).pasteboard(crate::data_colors::pasteboard(ui)).navigation(navigation).show(ui, |ui, body| {
                // Only the drawing pass has a tool host
                let Some(pass) = tool_pass(&body.env) else { return };
                let ctx = ui.ctx().clone();
                let rect = body.rect;
                app.view3d.viewport = Some(rect);

                navigation::settle_click(app);
                let mut tool = navigation::tool_for(app, &ctx, rect);
                let reply = ToolHost::new().run(ui, &pass, &mut tool);
                let wheeled = tool.wheeled;
                let moving = wheeled || reply.gesture.is_some_and(|phase| matches!(phase, GesturePhase::Begin | GesturePhase::Update));
                let env = Env::of(ui);
                app.view3d.studio_background = crate::appearance::is_graphite(&env).then_some(env.tokens.color.surface.canvas);
                frame::render(app, &ctx, rect, moving, wheeled);

                let style_cx = StyleCx::of_env(&ctx, &env);
                let ink = ViewportInk::of(&style_cx);
                let typography = &style_cx.tokens.tokens().typography;
                let (caption, body_style) = (typography.get(TypeRole::Caption), typography.get(TypeRole::Body));

                let area = frame::shown_rect(app, rect);
                let prepared = overlays::prepare(app, area, rect, ctx.pixels_per_point());
                let texture = app.view3d.texture();
                let mut notices = Vec::new();
                if accepting {
                    notices.push((tr("Drop to apply graph outputs"), body_style, None));
                }
                if accepting_environment {
                    notices.push((tr("Drop to set the environment"), body_style, None));
                }
                if app.session.view3d.alpha_view {
                    notices.push((tr("Alpha channel"), caption, None));
                }
                if pinned_material::outputs(&app.view3d.pinned, &app.session).is_empty() {
                    notices.push((
                        tr("Assign an image with View in 3D view, or connect Output nodes with material usages"),
                        caption,
                        Some(tr("Assign an image")),
                    ));
                }
                let aspect =
                    ThumbAspect::new(area.width().round().clamp(1.0, f32::from(u16::MAX)) as u16, area.height().round().clamp(1.0, f32::from(u16::MAX)) as u16);

                ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                    let picture = Picture::painter(tr("Rendered frame"), aspect, |painter, shown| {
                        if let Some(texture) = texture {
                            painter.painter.image(texture, shown, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), egui::Color32::WHITE);
                        }

                        if let Some(prepared) = &prepared {
                            overlays::paint(painter, &ink, typography, prepared, rect, area);
                        }
                    })
                    .extent(PictureSize::Fill);
                    let statistics = prepared.iter().flat_map(|p| p.statistics.iter().map(String::as_str));
                    let description = notices.iter().map(|&(text, ..)| text).chain(statistics).collect::<Vec<_>>();
                    let picture = if description.is_empty() { picture } else { picture.description(description.join("\n")) };
                    picture.show(ui);
                });

                // A fitted frame can be narrower or shorter than the viewport. Notices belong to the viewport
                if !notices.is_empty() {
                    let painter = craft_ui::primitives::ContentPainterCx::new(ui.painter_at(rect), &env, Ink::OnPanel);
                    view_lettering::notices(&painter, &ink, &notices, caption.line_height / 2.0);
                }
            });
            let ended_drag = ui.input(|input| {
                let button = egui::PointerButton::Secondary;
                input.pointer.button_released(button) && !input.pointer.button_clicked(button)
            });
            if !ended_drag {
                menus::context(app, ui, &canvas.output.response);
            }
        });
        dropped = slot.output.dropped;
    });

    if let Some(graph) = dropped
        && (graph.document == app.session.document_id || app.run("package.activate", json!({"document": graph.document})).is_some())
    {
        app.run("view.3d.outputs", json!({"graph": graph.name}));
    }
}

#[cfg(test)]
mod inspection_tests {
    use super::*;
    use egui_kittest::kittest::{NodeT as _, Queryable};
    use materialcraft_engine::core::NodeId;

    #[test]
    fn assignment_notice_fits_the_view_when_the_render_is_letterboxed() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
        app.run("view.3d", json!({"overrideResolution":true,"viewportResolution":false,"renderResolution":[128,128]})).unwrap();
        let mut h = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            })
            .build_ui_state(|ui, app| picture(app, ui), app);
        for (size, wrapped) in
            [(vec2(640.0, 130.0), Some(false)), (vec2(240.0, 340.0), Some(true)), (vec2(240.0, 108.0), Some(true)), (vec2(240.0, 38.0), None)]
        {
            h.set_size(size);
            h.run_steps(4);
            let frame = h.get_by_label("Rendered frame");
            let message = frame.accesskit_node().description().unwrap();

            assert!(message.contains("connect Output nodes"));
            let (clip, run) = h
                .output()
                .shapes
                .iter()
                .find_map(|part| match &part.shape {
                    egui::Shape::Text(run) if run.galley.text().starts_with("Assign an image") => Some((part.clip_rect, run)),
                    _ => None,
                })
                .expect("assignment notice");
            let bounds = run.galley.rect.translate(run.pos.to_vec2());

            assert!(clip.contains_rect(bounds), "{size:?}: {bounds:?} clipped by {clip:?}");
            if let Some(wrapped) = wrapped {
                assert_eq!(run.galley.text(), message);
                assert_eq!(run.galley.rows.len() > 1, wrapped);
            } else {
                assert!(run.galley.text().len() < message.len());
            }
        }
    }

    #[test]
    fn another_selection_discards_the_previous_3d_inspection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        inspect(&mut app, Subject::Camera);

        let previous = app.session.selection.clone();
        app.session.selection = vec![NodeId(u64::MAX)];
        app.reconcile_editors();
        app.session.selection = previous;

        assert_eq!(inspected(&app), None);
    }

    #[test]
    fn pattern_selection_discards_the_previous_3d_inspection() {
        let mut app = MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        app.pattern_editor = Some(crate::pattern::PatternEditor::new(app.session.graph, NodeId(0)));
        inspect(&mut app, Subject::Camera);
        assert_eq!(inspected(&app), Some(Subject::Camera));

        if let Some(editor) = &mut app.pattern_editor {
            editor.selection.push(1);
            editor.inspected_node = Some(1);
        }

        assert_eq!(inspected(&app), None);
    }
}
