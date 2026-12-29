//! Pointer shortcuts and navigation shared by the graph canvases and the material views.

mod drag;
mod gesture;
mod press;

pub(crate) use drag::Drag;
use gesture::Gesture;
pub(crate) use press::Press;

use craft_ui::canvas::{NavigationOptions, WheelScheme, pan};
use egui::{Event, PointerButton, Pos2, RawInput, Rect, Vec2};

use crate::MaterialCraftApp;
use crate::docking::Panel;
use crate::gesture::{Button, Pointer};
use crate::shell::modality::Modality;
use crate::state::{GraphCamera, ImageCamera};
use craft_keymap::{Key, Mods, Platform};

/// macOS identifies trackpad motion and its momentum separately from physical wheels.
/// Keep both axes of finger movement and let the canvas handle pinch and wheel zoom.
/// The source matters even when a mouse driver sends fine-grained motion in points.
pub(crate) fn graph_navigation(ctx: &egui::Context, invert_zoom: bool) -> NavigationOptions {
    let mut options = NavigationOptions::default();
    let scroll = ctx.input(|input| matches!(input.scroll_source(), Some(egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum)));
    options.wheel = if scroll { WheelScheme::Scroll } else { WheelScheme::Zoom };
    options.pinch_zooms = true;
    options.invert_wheel_zoom = invert_zoom;
    options
}

fn pan_graph(app: &mut MaterialCraftApp, area: Rect, delta: Vec2) {
    if let Some(editor) = &mut app.function_editor {
        pan(&mut editor.view, delta);
    } else if let Some(editor) = &mut app.pattern_editor {
        pan(&mut editor.view, delta);
    } else {
        let mut view = app.ui.graph_camera.view(area);
        pan(&mut view, delta);
        app.ui.graph_camera = GraphCamera::from_view(&view);
    }
}

fn start(app: &MaterialCraftApp, panel: Panel, pos: Pos2, input: Pointer, platform: Platform) -> Option<Drag> {
    let (area, pan) = match panel {
        Panel::Graph => (crate::annotation::camera(app).rect, Gesture::PanGraph),
        Panel::View2d => (app.view2d.viewport, Gesture::PanImage),
        _ => return None,
    };
    let active = |action: crate::gesture::Gesture| action.matches(&app.ui.prefs, platform, input);
    use crate::gesture::Gesture::{Pan, Zoom};
    let gesture = if active(Pan) {
        pan
    } else if active(Zoom) {
        Gesture::Zoom
    } else {
        return None;
    };
    Some(Drag { last: pos, area, gesture, button: input.button })
}

fn panel_at(app: &MaterialCraftApp, ctx: &egui::Context, pos: Pos2) -> Option<Panel> {
    let panel = app.ui.dock.panel_at(ctx, pos)?;
    let inside = match panel {
        Panel::Graph => crate::annotation::camera(app).rect.contains(pos),
        Panel::View2d => app.view2d.viewport.contains(pos),
        Panel::View3d => app.view3d.viewport.is_some_and(|rect| rect.contains(pos)),
        Panel::Explorer => true,
        _ => false,
    };
    inside.then_some(panel)
}

fn graph_button(app: &mut MaterialCraftApp, input: Pointer, platform: Platform, modifiers: &mut egui::Modifiers) -> bool {
    use crate::gesture::Gesture as Action;
    let active = |action: Action| action.matches(&app.ui.prefs, platform, input);
    let remapped = Action::GRAPH.iter().any(|action| active(*action));
    if input.button == Button::Left || remapped {
        app.pointer_press.input = Some(input);
        if app.ui.prefs.gestures.contains_key(&Action::Toggle) {
            let toggle = active(Action::Toggle);
            modifiers.shift = false;
            modifiers.command = toggle;
            if platform.is_mac() {
                modifiers.mac_cmd = toggle;
            } else {
                modifiers.ctrl = toggle;
            }
            app.pointer_press.selection = Some(*modifiers);
        }
    }
    remapped
}

pub(crate) fn route(app: &mut MaterialCraftApp, ctx: &egui::Context, raw: &mut RawInput) {
    if app.navigation_drag.is_none()
        && app.pointer_press.selection.is_none()
        && !raw.events.iter().any(|event| {
            matches!(
                event,
                Event::PointerButton { .. }
                    | Event::WindowFocused(false)
                    | Event::Zoom(_)
                    | Event::MouseWheel { source: egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum, .. }
            )
        })
    {
        return;
    }

    let blocked = Modality::capture(app, ctx).is_blocked();
    let platform = craft_ui::runtime::windows::os_of(ctx);
    let mut held = ctx.input(|input| input.keys_down.clone());
    let mut pointer = ctx.input(|input| input.pointer.hover_pos());
    let mut selection = app.pointer_press.selection;
    for event in &mut raw.events {
        match event {
            Event::Key { key, pressed, .. } => {
                if *pressed {
                    held.insert(*key);
                } else {
                    held.remove(key);
                }
            }
            Event::PointerButton { button, pos, pressed, modifiers } => {
                let Some(physical) = Button::from_egui(*button) else { continue };
                if !*pressed {
                    if let Some(logical) = app.pointer_press.selection
                        && app.pointer_press.input.is_some_and(|input| input.button == physical)
                    {
                        *modifiers = logical;
                        app.pointer_press.selection = None;
                    }

                    if app.navigation_drag.as_ref().is_some_and(|drag| drag.button == physical) {
                        app.navigation_drag = None;
                        *event = Event::PointerMoved(*pos);
                    } else if let Some((original, consumed)) = app.pointer_press.capture
                        && original == physical
                    {
                        app.pointer_press.capture = None;
                        if consumed {
                            *event = Event::PointerMoved(*pos);
                        } else {
                            *button = PointerButton::Primary;
                        }
                    }
                    continue;
                }

                if blocked {
                    continue;
                }

                if physical == Button::Left {
                    app.pointer_press.input = None;
                }

                if let Some(view) = app.ui.dock.graph_view_at(ctx, *pos) {
                    crate::graph::view_tabs::activate(app, view);
                }

                let Some(panel) = panel_at(app, ctx, *pos) else { continue };
                let mut keys = held.iter().filter_map(|key| Key::from_egui(*key));
                let key = keys.next();
                let mut input = Pointer { button: physical, key, mods: Mods::from_egui(modifiers, platform) };
                if input.key.is_some()
                    && (keys.next().is_some()
                        || !app
                            .ui
                            .prefs
                            .gestures
                            .values()
                            .chain(app.ui.prefs.pointer_shortcuts.values())
                            .flatten()
                            .any(|binding| binding.matches(input, platform)))
                {
                    input.key = None;
                }

                if crate::commands::pointer_shortcut(app, ctx, panel, *pos, input, platform) {
                    app.pointer_press.capture = Some((physical, true));
                    *event = Event::PointerMoved(*pos);
                } else if panel == Panel::View3d {
                    if let Some(slot) = app.pointer_press.view.get_mut(physical as usize) {
                        *slot = Some(input);
                    }
                } else if matches!(panel, Panel::Graph | Panel::View2d) {
                    // A frame intercepts presses before the canvas background can begin its middle drag.
                    // Route that press through the same pan as the other navigation bindings.
                    let middle = physical == Button::Middle;
                    if middle
                        && crate::gesture::Gesture::Pan.matches(&app.ui.prefs, platform, input)
                        && input.mods.is_none()
                        && input.key.is_none()
                        && !(panel == Panel::Graph && app.graph.frames.iter().any(|(_, frame)| frame.contains(*pos)))
                    {
                        continue;
                    }

                    if let Some(drag) = start(app, panel, *pos, input, platform) {
                        app.navigation_drag = Some(drag);
                        *event = Event::PointerMoved(*pos);
                    } else if panel == Panel::Graph && graph_button(app, input, platform, modifiers) && physical != Button::Left {
                        app.pointer_press.capture = Some((physical, false));
                        *button = PointerButton::Primary;
                    } else if middle {
                        app.pointer_press.capture = Some((physical, true));
                        *event = Event::PointerMoved(*pos);
                    }
                    selection = app.pointer_press.selection;
                }
            }
            Event::Zoom(_) | Event::MouseWheel { source: egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum, .. } if !blocked => {
                if let Some(pos) = pointer
                    && panel_at(app, ctx, pos) == Some(Panel::Graph)
                {
                    use crate::gesture::Gesture::{Pan, Zoom};
                    let (action, button) = if matches!(event, Event::Zoom(_)) { (Zoom, Button::Pinch) } else { (Pan, Button::Scroll) };
                    if !action.matches(&app.ui.prefs, platform, Pointer::plain(button)) {
                        *event = Event::PointerMoved(pos);
                    }
                }
            }
            Event::PointerMoved(pos) if !blocked => {
                pointer = Some(*pos);
                let Some(drag) = &mut app.navigation_drag else { continue };
                let delta = *pos - drag.last;
                if delta == Vec2::ZERO {
                    continue;
                }

                drag.last = *pos;
                let area = drag.area;
                match drag.gesture {
                    Gesture::PanGraph => pan_graph(app, area, delta),
                    Gesture::PanImage => {
                        let Some(mut view) = crate::view2d::current_view(app, area) else { continue };
                        pan(&mut view, delta);
                        app.ui.image_camera = ImageCamera::from_view(&view, false);
                    }
                    Gesture::Zoom if area.contains(*pos) => {
                        // Keep the zoom anchor fixed until release and respect the wheel limits
                        const POINTS_PER_NOTCH: f32 = 24.0;
                        let lines = -delta.y / POINTS_PER_NOTCH;
                        *event = Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Line,
                            delta: egui::vec2(0.0, lines),
                            phase: egui::TouchPhase::Move,
                            modifiers: egui::Modifiers::NONE,
                            source: egui::MouseWheelSource::Wheel,
                        };
                    }
                    Gesture::Zoom => {}
                }
            }
            Event::WindowFocused(false) | Event::PointerGone => {
                app.navigation_drag = None;
                app.pointer_press = Press::default();
                selection = None;
            }
            _ => {}
        }
    }

    // The graph reads both the button event and the runtime's frame-level modifiers
    if let Some(logical) = selection {
        // The runtime defers everything after the first press to the next frame
        let at = raw.events.iter().position(|event| matches!(event, Event::PointerButton { pressed: true, .. })).unwrap_or(raw.events.len());
        let physical = raw.events[..at]
            .iter()
            .rev()
            .find_map(|event| match event {
                Event::ModifiersChanged(modifiers) => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_else(|| ctx.input(|i| i.modifiers));
        if logical != physical {
            app.pointer_press.restore = Some(physical);
            raw.events.insert(at, Event::ModifiersChanged(logical));
        }
    }
}
