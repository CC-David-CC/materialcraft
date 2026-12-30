//! Pointer feedback and keyboard focus for buttons and checkboxes.

use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::Component as _;
use craft_ui::style::UiTokens;
use egui::Ui;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, craft_ui::runtime::env::EnvValue, craft_ui::contract::MemoProps)]
#[env(style)]
pub(crate) struct ButtonNavigation(pub(super) bool);

/// Tab and the toolbar's arrow keys are consumed by Craft before egui draws the pass.
pub(crate) fn navigation(ctx: &egui::Context, raw: &egui::RawInput) -> ButtonNavigation {
    use egui::{Event, Key};
    let mode = raw.events.iter().rev().find_map(|event| match event {
        Event::PointerButton { pressed: true, .. } | Event::Touch { phase: egui::TouchPhase::Start, .. } => Some(false),
        Event::Key {
            pressed: true, key: Key::Tab | Key::F6 | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight | Key::Home | Key::End, ..
        } => Some(true),
        Event::AccessKitActionRequest(request) => match request.action {
            egui::accesskit::Action::Focus => Some(true),
            egui::accesskit::Action::Click => Some(false),
            _ => None,
        },
        _ => None,
    });

    let id = egui::Id::unique(("button keyboard navigation", ctx.viewport_id()));
    ctx.data_mut(|data| {
        if let Some(mode) = mode {
            data.insert_temp(id, ButtonNavigation(mode));
        }
        data.get_temp(id).unwrap_or_default()
    })
}

fn dock_focus_key(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("focused dock action", ctx.viewport_id()))
}

/// The focus overlay draws after leaving the dock rail and its local theme.
pub(crate) fn remember_dock_focus(button: &egui::Response) {
    let key = dock_focus_key(&button.ctx);
    button.ctx.data_mut(|data| data.insert_temp(key, button.id));
}

/// Use Craft's actual press target so a covered button or a disabled segment
/// cannot claim the cursor. A captured drag has no hover target.
fn button_cursor(ui: &Ui) {
    use craft_behavior::OwnerClass;
    use craft_ui::runtime::{overlay, pointer};

    let ctx = ui.ctx();
    let Some(at) = ctx.pointer_hover_pos() else { return };
    let Some((id, part)) = pointer::press_winner_at(ctx, at) else { return };
    if !pointer::hovers(ctx, id) || ctx.output(|out| out.cursor_icon != egui::CursorIcon::Default) {
        return;
    }

    // Nested popups share button click sense so check which popup owns the pointer
    if overlay::open_popups(ctx)
        .into_iter()
        .rfind(|(_, _, rect)| rect.contains(at))
        .and_then(|(popup, _, _)| overlay::entry(ctx, popup))
        .is_some_and(|popup| matches!(popup.keys, OwnerClass::Menu | OwnerClass::PassivePopup))
    {
        return;
    }

    let Some(control) = craft_ui::contract::response_of(ui, id) else { return };

    // Docks can register the click on the container and report only hover on each member
    let member = control.sense == egui::Sense::hover() && control.hovered() && ctx.read_response(id).is_none();
    let button = match part {
        None => control.sense == egui::Sense::click() || member,
        Some(part) => {
            // Mirror the action parts in craft-ui buttons, choice, text, panels and docks
            const ACTIONS: &[&str] = &["item", "more", "segment", "arrow", "clear", "action", "dismiss", "step_up", "step_down"];
            const PANEL: &[&str] = &["fold", "close", "panel_menu", "collapse", "float", "chevron", "overflow", "end"];
            let key = part.key.name();
            (control.sense.senses_click() || member) && (ACTIONS.contains(&key) || PANEL.contains(&key))
        }
    };

    if button && control.enabled() && control.interact_rect.is_positive() {
        request_hand(ctx);
    }
}

/// Only the item under the pointer gets the hand. The collection clears its
/// hover over gaps, during a drag and when a popup covers it.
pub(crate) fn collection_cursor<K, E>(out: &craft_ui::contract::CollectionResponse<K, E>) {
    if out.hovered.is_some() && out.response.enabled() {
        crate::toolbar::request_hand(&out.response.ctx);
    }
}

pub(crate) fn request_hand(ctx: &egui::Context) {
    if let Some(hand) = Checkbox::ROLE.hover_cursor() {
        // Explicit text, tool, resize and drag requests take precedence
        craft_ui::runtime::cursor::request(ctx, hand.into(), craft_behavior::CursorPriority::Default);
    }
}

/// Run after all cursor requests so explicit cursors take priority.
/// Button faces and checkbox wells clip their own paint. Put the ring outside the
/// focused control, in its own layer, once all the toolbar and dialog rows are laid out.
pub(crate) fn finish(ui: &Ui) {
    button_cursor(ui);
    let ctx = ui.ctx();
    let env = craft_ui::runtime::env::Env::of(ui);
    if !env.view().get::<ButtonNavigation>().0 || !crate::appearance::is_graphite(&env) || !ctx.input(|i| i.focused) {
        return;
    }

    let Some(focus) = craft_ui::runtime::focus::focused_rec(ctx) else { return };
    let stop = focus.stop;

    // Leave text fields, value controls and the active parts of composite controls alone
    let button = stop.keys == Button::KEYS || stop.keys == Checkbox::KEYS;
    if stop.host || stop.text || stop.part.is_some() || !button {
        return;
    }

    let Some(control) = craft_ui::contract::response_of(ui, stop.id) else { return };
    if !control.enabled() || !control.rect.is_positive() {
        return;
    }

    let layer = ctx.read_response(stop.root).map_or(control.layer_id, |root| root.layer_id);
    let tokens = &env.tokens;
    let face = crate::docking::title_controls::pixel_rect(ui, layer, control.rect);
    let gap = tokens.stroke.thin * 2.0;
    let key = dock_focus_key(ctx);
    let ink =
        if ctx.data(|data| data.get_temp::<egui::Id>(key)) == Some(stop.id) { crate::appearance::dock_title_ink(&env, true) } else { tokens.color.text.normal };
    let stroke = egui::Stroke::new(tokens.stroke.thin, craft_ui::style::rgba_color(ink));
    let radius = UiTokens::corner(tokens.shape.radius.control + gap);
    let painter = egui::Painter::new(ctx.clone(), layer, ui.clip_rect());
    painter.rect_stroke(face.expand(gap), radius, stroke, egui::StrokeKind::Outside);
}

#[test]
fn buttons_share_the_checkbox_cursor_without_claiming_disabled_or_text_controls() {
    use crate::toolbar::dropdown::Picker as _;
    use craft_ui::buttons::{IconButton, ToggleButton};
    use craft_ui::contract::{Bind, Entry, Props as _, Show as _};
    use craft_ui::runtime::cursor;
    use craft_ui::value_drag::AngleDial;
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut h = Harness::builder()
        .with_context_setup(|ctx| {
            crate::MaterialCraftApp::install_headless_runtime(ctx, None).unwrap();
            craft_ui::shell::embed::before_input(ctx, |_| craft_ui::runtime::frame::FrameInput::new(crate::appearance::root_env(&Default::default())));
        })
        .build_ui(|ui| {
            Checkbox::new(Bind::given(false)).label("Check").show(ui);
            Button::new("Create").show(ui);
            ToggleButton::new("Sqrt", Bind::given(true)).show(ui);
            IconButton::new(craft_behavior::IconId::new("mc-close")).label("Close").show(ui);
            Button::new("Disabled").enabled(false).show(ui);
            let choices = [Entry::new(0, "Color"), Entry::new(1, "Grayscale"), Entry::new(2, "Unavailable").enabled(false)];
            crate::properties::button_choices(ui, "Mode", Bind::given(0), &choices);
            craft_ui::text::TextField::new("Name", Bind::given(String::new())).show(ui);
            let names = [Entry::new(String::from("One"), "One"), Entry::new(String::from("Two"), "Two")];
            craft_ui::pickers::ComboBox::new("Variable", Bind::given(String::from("One")), &names).show_picker(ui);
            let _ = super::angle_dial(ui, || AngleDial::new(Bind::given(0.0)).label("Rotation"));
            let _ = super::angle_dial(ui, || AngleDial::new(Bind::given(0.0)).label("Locked angle").enabled(false));
            finish(ui);
        });
    h.run();

    let mut cursor_at = |label: &str| {
        let point = h.get_by_label(label).rect().center();
        h.hover_at(point);
        h.run();
        cursor::current(&h.ctx)
    };
    let hand = cursor_at("Check");

    assert!(hand.is_some());
    for button in ["Create", "Sqrt", "Close", "Color", "Grayscale", "Rotation"] {
        assert_eq!(cursor_at(button), hand, "{button}");
    }
    for other in ["Disabled", "Unavailable", "Name", "Locked angle"] {
        assert_ne!(cursor_at(other), hand, "{other}");
    }
    let dial = h.get_by_label("Rotation").rect();
    h.hover_at(dial.left_top() + dial.size() * 0.05);
    h.run();

    assert_ne!(cursor::current(&h.ctx), hand, "outside the round dial");
    let combo = h.get_by_label("Variable").rect();
    h.hover_at(combo.right_center() - egui::vec2(10.0, 0.0));
    h.run();

    assert_ne!(cursor::current(&h.ctx), hand, "editable combo chevron");
}

#[test]
fn dropdowns_and_menus_keep_the_normal_pointer() {
    use egui::{Key, accesskit::Role};
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::new_session(), crate::UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", serde_json::json!({"def":"input_value"})).unwrap();
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 960.0)).build_eframe(move |cc| {
        crate::MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(6);
    let check = |h: &mut Harness<'_, crate::MaterialCraftApp>, label: &str| {
        h.run_steps(5);

        assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::Default, "{label}");
    };
    let field = h.get_by_role_and_label(Role::ComboBox, "Value type").rect();
    h.hover_at(field.center());
    check(&mut h, "dropdown");
    h.hover_at(field.right_center() - egui::vec2(10.0, 0.0));
    check(&mut h, "dropdown arrow");
    h.get_by_role_and_label(Role::ComboBox, "Value type").click();
    h.run_steps(4);
    h.query_all_by_role(Role::ListBoxOption).next().unwrap().hover();
    check(&mut h, "dropdown item");
    h.key_press(Key::Escape);
    h.run_steps(3);

    h.get_by_role_and_label(Role::MenuItem, "File").hover();
    check(&mut h, "menu bar");
    h.get_by_role_and_label(Role::MenuItem, "File").click();
    h.run_steps(4);
    for label in ["Open...", "New", "Graph..."] {
        h.get_by_role_and_label(Role::MenuItem, label).hover();
        check(&mut h, label);
    }
    for _ in 0..2 {
        h.key_press(Key::Escape);
        h.run_steps(3);
    }
    let graph = h.state().session.graph().unwrap().name.clone();
    h.get_by_role_and_label(Role::TreeItem, &graph).click_secondary();
    h.run_steps(4);
    h.get_by_role_and_label(Role::MenuItem, "Open").hover();
    check(&mut h, "context menu");
}
