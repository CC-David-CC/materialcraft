//! Popup and dialog surfaces over the same application chrome.
use craft_ui::shell::embed::CloseDecision;
use egui::{Key, accesskit::Role, vec2};
use egui_kittest::{
    Harness,
    kittest::{By, NodeT as _, Queryable},
};
use materialcraft_ui_egui::{MaterialCraftApp, UiState, menus, unsaved};
use serde_json::json;

fn capture(h: &mut Harness<'static, MaterialCraftApp>, name: &str) {
    let Some(directory) = std::env::var_os("MC_SNAPSHOT_DIR").map(std::path::PathBuf::from) else { return };
    std::fs::create_dir_all(&directory).unwrap();
    super::spacing::record(h, &directory, &format!("dialog-{name}"));
    let frame = h.render().unwrap();
    let tree = format!("{:#?}", h.root());
    frame.save(directory.join(format!("dialog-{name}.png"))).unwrap();
    std::fs::write(directory.join(format!("dialog-{name}-accessibility.txt")), tree).unwrap();
}

/// Keep the selected control's tooltip clear of the page being reviewed.
fn capture_page(h: &mut Harness<'static, MaterialCraftApp>, name: &str) {
    if std::env::var_os("MC_DIALOG_REVIEW").is_some() && std::env::var_os("MC_SNAPSHOT_DIR").is_some() {
        h.hover_at(egui::Pos2::ZERO);
        h.run_steps(4);
        capture(h, name);
    }
}

fn unsaved_app() -> Harness<'static, MaterialCraftApp> {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def":"uniform"})).unwrap();
    let builder = Harness::builder().with_size(vec2(1360.0, 900.0)).with_pixels_per_point(1.0).with_render_cursor(false);
    let builder = if std::env::var_os("MC_SNAPSHOT_DIR").is_some() { builder.wgpu() } else { builder };
    let mut h = builder.build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).expect("runtime");
        app
    });
    h.run_steps(6);
    h
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn agent_preferences_fit_below_search_with_and_without_the_launcher() {
    use craft_automation::agents::AgentSwitch;
    use materialcraft_ui_egui::agents::Agents;

    for (launcher, name) in [(true, "preferences-agents-launcher"), (false, "preferences-agents")] {
        let mut h = unsaved_app();
        h.state_mut().agents = Some(Agents::new(
            None,
            "MaterialCraft test".into(),
            AgentSwitch::fixed(launcher, false),
            Default::default(),
            Box::new(|_| Err("This preview never saves agent settings".into())),
        ));
        h.state_mut().ui.windows.preferences = true;
        h.run_steps(8);
        let heading = h.get_by_role_and_label(Role::Heading, "Documents and history").rect();
        let recent = h.get_by_role_and_label(Role::SpinButton, "Recent packages list contains").rect();
        click(&mut h, Role::ListItem, "AI Agents");
        let access = h.get_by_role_and_label(Role::Heading, "Window access").rect();
        let port = h.get_by_role_and_label(Role::SpinButton, "Control Port").rect();
        assert!(heading.left_top().distance(access.left_top()) <= 1.0, "the first heading should stay in place when switching pages");
        assert!((recent.left() - port.left()).abs() <= 1.0, "the port should line up with General's field column");
        for compact in [false, true] {
            if compact {
                h.set_size(vec2(680.0, 510.0));
            }
            h.run_steps(8);
            let key = if compact { format!("{name}-compact") } else { name.to_owned() };
            capture_page(&mut h, &key);
            let dialog = h.get_by_role_and_label(Role::Dialog, "Preferences").rect();
            let search = h.get_by_role_and_label(Role::TextInput, "Search settings").rect();
            let port = h.get_by_role_and_label(Role::SpinButton, "Control Port").rect();
            let footer = h.get_by_role_and_label(Role::Button, "Apply").rect();
            assert!(dialog.contains_rect(port) && search.bottom() < port.top() && port.bottom() < footer.top(), "{key}: {port:?}");
            assert_eq!(h.query_by_role_and_label(Role::CheckBox, "Let AI agents use this window").is_some(), !launcher);
            if launcher {
                let closed = h.get_by_role_and_label(Role::ComboBox, "When MaterialCraft is closed").rect();
                assert!(dialog.contains_rect(closed) && closed.bottom() < footer.top(), "{key}: {closed:?}");
            } else {
                let rail = h.get_by_role_and_label(Role::ListItem, "AI Agents").rect();
                let access = h.get_by_role_and_label(Role::CheckBox, "Let AI agents use this window").rect();
                let control = h.get_by_role_and_label(Role::CheckBox, "Allow Agent Control").rect();
                assert!(access.left() > rail.right() && access.left() == control.left() && access.width() == control.width());
                assert!(access.is_positive() && access.top() > search.bottom() && access.bottom() < control.top() && control.bottom() < port.top());
            }
        }
        assert!(h.get_by_role_and_label(Role::Button, "Apply").accesskit_node().is_disabled());
        if launcher {
            click(&mut h, Role::ComboBox, "When MaterialCraft is closed");
            click(&mut h, Role::ListBoxOption, "Work without a window");
        } else {
            click(&mut h, Role::CheckBox, "Allow Agent Control");
            let consent = h.get_by_role_and_label(Role::CheckBox, "Let AI agents use this window");
            assert_eq!(consent.accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::False));
        }
        assert!(!h.get_by_role_and_label(Role::Button, "Apply").accesskit_node().is_disabled());
        click(&mut h, Role::Button, "Cancel");
        h.state_mut().ui.windows.preferences = true;
        h.run_steps(8);
        assert!(h.get_by_role_and_label(Role::Button, "Apply").accesskit_node().is_disabled(), "Cancel must discard the agent draft");
    }
}

#[test]
fn closing_the_window_asks_once_for_all_modified_packages() {
    let mut h = unsaved_app();
    h.state_mut().run("file.newPackage", json!({"name": "Second"})).unwrap();
    h.state_mut().session.modified = true;
    let active = h.state().session.document_id;

    assert_eq!(unsaved::close_requested(h.state_mut()), CloseDecision::Hold);
    h.run_steps(8);
    capture(&mut h, "unsaved-multiple");
    let prompt = h.get_by_role_and_label(Role::AlertDialog, "Unsaved Changes");
    assert!(prompt.query_by_label_contains("all 2 modified packages").is_some());
    assert!(prompt.query(By::new().role(Role::CheckBox)).is_none());
    prompt.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(4);

    assert!(unsaved::held(h.state()).is_none());
    assert_eq!(h.state().session.document_id, active);
    assert_eq!(h.state().session.open_packages().iter().filter(|entry| entry.3).count(), 2);

    assert_eq!(unsaved::close_requested(h.state_mut()), CloseDecision::Hold);
    h.run_steps(8);
    h.get(By::new().role(Role::AlertDialog)).get_by_role_and_label(Role::Button, "Don't Save").click();
    h.run_steps(4);

    assert!(unsaved::held(h.state()).is_none());
    assert!(!unsaved::needs_confirmation(&h.state().session));
    assert_eq!(unsaved::close_requested(h.state_mut()), CloseDecision::Close);
}

#[test]
fn canceling_the_save_prompt_preserves_edits_and_releases_focus_for_the_next_dialog() {
    let mut h = unsaved_app();
    unsaved::guard(h.state_mut(), unsaved::Guarded::Quit);
    h.run_steps(8);
    capture(&mut h, "unsaved");
    let prompt = h.get_by_role_and_label(Role::AlertDialog, "Unsaved Changes");
    let save = prompt.get_by_role_and_label(Role::Button, "Save");
    assert!(prompt.rect().contains_rect(save.rect()) && save.is_focused());
    let cancel = prompt.get_by_role_and_label(Role::Button, "Cancel").rect();
    let discard = prompt.get_by_role_and_label(Role::Button, "Don't Save").rect();
    let prompt_margin = prompt.rect().right_bottom() - save.rect().right_bottom();
    let gap = save.rect().left() - cancel.right();
    assert!(gap > 0.0 && (gap - (cancel.left() - discard.right())).abs() <= 1.0);

    h.key_press(Key::Escape);
    h.run_steps(4);
    assert!(unsaved::held(h.state()).is_none() && h.state().session.modified);

    h.state_mut().ui.windows.preferences = true;
    h.run_steps(8);
    capture(&mut h, "preferences");
    let settings = h.get_by_role_and_label(Role::Dialog, "Preferences").rect();
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    let cancel = h.get_by_role_and_label(Role::Button, "Cancel").rect();
    let apply = h.get_by_role_and_label(Role::Button, "Apply").rect();
    let edge = ok.max.max(apply.max);
    let near = if ok.left() > cancel.right() { ok } else { apply };
    assert!((settings.right_bottom() - edge - prompt_margin).length() <= 1.0);
    assert!((near.left() - cancel.right() - gap).abs() <= 1.0);
    let field = h.get_by_role_and_label(Role::TextInput, "Search settings");
    assert!(settings.contains_rect(field.rect()));
    field.focus();
    h.run_steps(3);
    assert!(h.get_by_role_and_label(Role::TextInput, "Search settings").is_focused());

    if std::env::var_os("MC_SNAPSHOT_DIR").is_some() && std::env::var_os("MC_DIALOG_REVIEW").is_some() {
        review_app_windows(&mut h);
    }
}

#[test]
fn about_keeps_its_width_and_footer_when_switching_credit_tabs() {
    let mut h = unsaved_app();
    let ctx = h.ctx.clone();
    let title = "About MaterialCraft";
    let version = format!("Version {}", materialcraft_engine::VERSION);
    menus::invoke(h.state_mut(), &ctx, "ui.about");
    h.run_steps(6);
    let about = h.get_by_role_and_label(Role::Dialog, title);
    let initial = about.rect();
    assert!(about.query(By::new().role(Role::Label).label_contains(&version)).is_some());

    for page in ["Contributors", "Models", "Contributors", "About"] {
        click(&mut h, Role::Tab, page);
        let dialog = h.get_by_role_and_label(Role::Dialog, title);
        let tab = dialog.get_by_role_and_label(Role::Tab, page);
        assert_eq!(tab.accesskit_node().is_selected(), Some(true), "{page}");
        assert_eq!(dialog.query(By::new().role(Role::Label).label_contains(&version)).is_some(), page == "About");
        assert_eq!(dialog.rect().width(), initial.width(), "{page}");
        if page == "About" {
            assert_eq!(dialog.rect().size(), initial.size());
        }

        // The title bar also has a Close button.
        let footer = dialog.get_all(By::new().role(Role::Button).label("Close")).last().unwrap().rect();
        let visible = dialog.rect().intersect(h.ctx.content_rect());
        assert!(footer.is_positive() && footer.top() > tab.rect().bottom() && visible.contains_rect(footer), "{page}");
    }

    h.get_by_role_and_label(Role::Dialog, title).get_all(By::new().role(Role::Button).label("Close")).last().unwrap().click();
    h.run_steps(4);
    assert!(h.query_by_role_and_label(Role::Dialog, title).is_none());

    menus::invoke(h.state_mut(), &ctx, "ui.about");
    h.run_steps(6);
    click(&mut h, Role::Tab, "Models");
    escape(&mut h);
    assert!(h.query_by_role_and_label(Role::Dialog, title).is_none());
}

#[test]
fn contributors_controls_align_and_sort_order_follows_the_selected_view() {
    let mut h = unsaved_app();
    let ctx = h.ctx.clone();
    menus::invoke(h.state_mut(), &ctx, "ui.about");
    h.run_steps(6);
    click(&mut h, Role::Tab, "Contributors");
    let about = h.get_by_role_and_label(Role::Dialog, "About MaterialCraft");
    let show = about.get_by_role_and_label(Role::RadioButton, "Username").rect();
    let sort = about.get_by_role_and_label(Role::ComboBox, "Sort").rect();
    let reverse = about.get_by_role_and_label(Role::Button, "Reverse the order").rect();
    let view = about.get_by_role_and_label(Role::RadioButton, "Grab bag").rect();
    assert!(show.bottom() < sort.top() && sort.bottom() < view.top(), "{show:?} {sort:?} {view:?}");
    assert!(reverse.left() >= sort.right() && sort.y_range().contains(reverse.center().y));
    for editor in [show, view] {
        assert!((editor.left() - sort.left()).abs() <= 1.0, "editor {editor:?} should line up with {sort:?}");
    }

    let names = |h: &Harness<'_, MaterialCraftApp>| {
        h.get_by_role_and_label(Role::Dialog, "About MaterialCraft")
            .query_all(By::new().role(Role::Link))
            .filter_map(|node| node.accesskit_node().label())
            .filter(|name| name.starts_with('@'))
            .map(|name| name.to_lowercase())
            .collect::<Vec<_>>()
    };
    let mut expected = names(&h);
    assert!(expected.len() > 1);
    expected.sort();

    click(&mut h, Role::RadioButton, "Table");
    assert_eq!(h.get_by_role_and_label(Role::RadioButton, "Table").accesskit_node().data().toggled(), Some(egui::accesskit::Toggled::True));
    click(&mut h, Role::ComboBox, "Sort");
    capture_page(&mut h, "about-contributors-sort");
    click(&mut h, Role::ListBoxOption, "Name (A–Z)");
    click(&mut h, Role::Button, "Reverse the order");
    capture_page(&mut h, "about-contributors-table");
    // The table can fill the remaining body height. Its divider must stay
    // above the pinned actions even when the table needs a scrollbar.
    let website = h.get_by_role_and_label(Role::Button, "Website").rect();
    let community = h.get_by_role_and_label(Role::Button, "Community").rect();
    let rule = h
        .output()
        .shapes
        .iter()
        .filter_map(|part| match &part.shape {
            egui::Shape::Rect(r) if r.rect.left() < website.left() && r.rect.right() > community.right() && r.rect.height() < website.height() => Some(r.rect),
            _ => None,
        })
        .filter(|r| r.top() > view.bottom() && r.top() < website.bottom())
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("divider above the footer");
    assert!(rule.bottom() < website.top(), "footer divider {rule:?} overlaps the action row {website:?}");
    click(&mut h, Role::RadioButton, "Grab bag");
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Sort").value().as_deref(), Some("Name (A–Z)"));
    assert!(names(&h).iter().eq(expected.iter().rev()), "Grab bag should preserve the reversed table order");
    click(&mut h, Role::Button, "Reverse the order");
    assert!(names(&h) == expected, "reversing again restores alphabetical order");
}

/// Keep the full multi-window render out of routine keyboard checks. Request it with
/// MC_DIALOG_REVIEW=1 and MC_SNAPSHOT_DIR when reviewing app-wide theme changes.
fn review_app_windows(h: &mut Harness<'static, MaterialCraftApp>) {
    let ctx = h.ctx.clone();
    for (page, name) in
        [("Projects", "projects"), ("Graph", "graph"), ("3D View", "3d"), ("Library", "library"), ("Shortcuts", "shortcuts"), ("General", "general")]
    {
        h.get_by_role_and_label(Role::List, "Pages").get_by_role_and_label(Role::ListItem, page).click();
        h.run_steps(8);
        capture(h, &format!("preferences-{name}"));
        if name == "shortcuts" {
            for (tab, key) in [("Node creation shortcuts", "nodes"), ("Mouse", "mouse"), ("Reference", "reference")] {
                click(h, Role::Tab, tab);
                capture_page(h, &format!("preferences-shortcuts-{key}"));
            }
            click(h, Role::Tab, "Application shortcuts");
        }
    }
    h.get_by_role_and_label(Role::TextInput, "Search settings").hover();
    h.run_steps(18);
    capture(h, "preferences-search-hover");
    h.hover_at(egui::Pos2::ZERO);
    let mut missing = Vec::new();
    let mut review = |h: &mut Harness<'static, MaterialCraftApp>, name: &str, role: Role, label: &'static str| {
        if h.query_by_role_and_label(role, label).is_some() {
            capture(h, name);
        } else {
            missing.push(label);
        }
    };
    h.state_mut().ui.windows = Default::default();
    h.run_steps(3);
    let source = h.state().session.selection[0];
    h.state_mut().run("graph.node.add", json!({"def": "output", "at": [300, 0], "connectFrom": {"node": source}})).unwrap();
    for (command, name, label) in [
        ("ui.home", "home", "Home"),
        ("ui.about", "about", "About MaterialCraft"),
        ("ui.export", "export", "Export Outputs"),
        ("ui.newFunctionGraph", "function", "New Function Graph"),
        ("ui.newGraph", "graph", "New Graph"),
    ] {
        h.state_mut().ui.windows = Default::default();
        h.run_steps(3);
        menus::invoke(h.state_mut(), &ctx, command);
        h.run_steps(6);
        review(h, name, Role::Dialog, label);
        if command == "ui.about" {
            for tab in ["Contributors", "Models"] {
                click(h, Role::Tab, tab);
                capture_page(h, &format!("about-{}", tab.to_lowercase()));
            }
        }
        if command == "ui.export" {
            for (tab, name) in [("Batch textures", "batch"), ("MaterialX", "materialx"), ("MCMAT", "mcmat"), ("Textures", "textures")] {
                click(h, Role::Tab, tab);
                capture_page(h, &format!("export-{name}"));
            }
            for field in ["Format", "Bit depth", "Pattern"] {
                h.get_by_role_and_label(Role::Dialog, label).get_by_role_and_label(Role::ComboBox, field).click();
                h.run_steps(6);
                capture(h, &format!("export-{}", field.to_lowercase().replace(' ', "-")));
                escape(h);
            }
        }
    }
    h.get_by_role_and_label(Role::Label, "Graph name").hover();
    h.run_steps(5);
    assert!(h.query_by_label("Graph name help").is_none());
    assert!(h.query_by_role_and_label(Role::Button, "Learn more").is_none());
    h.state_mut().ui.windows = Default::default();
    h.run_steps(4);

    click(h, Role::MenuItem, "Materials");
    review(h, "materials-menu", Role::Menu, "Materials");
    click(h, Role::MenuItem, "Add");
    review(h, "material-name", Role::Dialog, "Enter Material Name");
    escape(h);

    // An unused filter gives the cleanup report a node to remove.
    h.state_mut().run("graph.node.add", json!({"def":"blur", "at":[0, 270]})).unwrap();
    h.run_steps(6);
    click(h, Role::Button, "Expose as graph input");
    review(h, "parameter-menu", Role::Menu, "Expose as graph input");
    click(h, Role::MenuItem, "Intensity");
    review(h, "expose", Role::Dialog, "Expose Parameter");
    escape(h);

    click(h, Role::Button, "Remove unused nodes");
    review(h, "cleanup-menu", Role::Menu, "Remove unused nodes");
    click(h, Role::MenuItem, "Remove unused nodes for this graph only");
    review(h, "cleanup", Role::AlertDialog, "Clean Graph(s)");
    escape(h);

    click(h, Role::Button, "Tools");
    review(h, "tools", Role::Menu, "Tools");
    click(h, Role::MenuItem, "Export layered PSD...");
    review(h, "layers", Role::Dialog, "PSD Exporter");
    assert!(missing.is_empty(), "expected open surfaces were absent: {missing:?}");
}

fn click(h: &mut Harness<'static, MaterialCraftApp>, role: Role, name: &str) {
    h.get_by_role_and_label(role, name).click();
    h.run_steps(5);
}

fn escape(h: &mut Harness<'static, MaterialCraftApp>) {
    h.key_press(Key::Escape);
    h.run_steps(4);
}

#[test]
fn short_forms_align_actions_with_the_fields_and_submit_once() {
    let mut h = unsaved_app();
    let ctx = h.ctx.clone();
    menus::invoke(h.state_mut(), &ctx, "ui.newGraph");
    h.run_steps(6);
    let graph = h.get_by_role_and_label(Role::Dialog, "New Graph");
    let create = graph.get_by_role_and_label(Role::Button, "Create").rect();
    let cancel = graph.get_by_role_and_label(Role::Button, "Cancel").rect();
    let margin = graph.rect().bottom() - cancel.bottom();
    let gap = cancel.left() - create.right();
    assert!(gap > 0.0 && margin > gap && (graph.rect().right() - cancel.right() - margin).abs() <= 1.0);
    escape(&mut h);

    let count = h.state().session.view3d.materials.len();
    click(&mut h, Role::MenuItem, "Materials");
    click(&mut h, Role::MenuItem, "Add");
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.key_press(Key::Backspace);
    h.run_steps(4);
    let form = h.get_by_role_and_label(Role::Dialog, "Enter Material Name");
    let ok = form.get_by_role_and_label(Role::Button, "OK");
    let cancel = form.get_by_role_and_label(Role::Button, "Cancel").rect();
    assert!(ok.accesskit_node().is_disabled());
    let first = ok.rect().left().min(cancel.left());
    let last = ok.rect().right().max(cancel.right());
    let field = form.get_by_role_and_label(Role::TextInput, "Name").rect();
    assert!((last - field.right()).abs() <= 1.0 && (form.rect().bottom() - cancel.bottom() - margin).abs() <= 1.0);
    assert!((last - first - ok.rect().width() - cancel.width() - gap).abs() <= 1.0);
    h.event(egui::Event::Text("Copper".into()));
    h.run_steps(4);
    click(&mut h, Role::Button, "OK");
    assert!(h.query_by_role_and_label(Role::Dialog, "Enter Material Name").is_none());
    assert_eq!(h.state().session.view3d.materials.len(), count + 1);
}

#[test]
fn canceling_a_material_name_does_not_hide_a_parameter_draft_or_prevent_reopening() {
    let mut app = MaterialCraftApp::headless(materialcraft_engine::new_session(), UiState::default());
    app.ui.windows.home = false;
    app.run("graph.node.add", json!({"def":"blur"})).unwrap();
    let mut h = Harness::builder().with_size(vec2(1360.0, 900.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        MaterialCraftApp::install_headless_runtime(&cc.egui_ctx, None).unwrap();
        app
    });
    h.run_steps(6);
    click(&mut h, Role::MenuItem, "Materials");
    click(&mut h, Role::MenuItem, "Add");
    assert!(h.get_by_role_and_label(Role::TextInput, "Name").is_focused());
    escape(&mut h);

    for (button, item) in [("Expose as graph input", "Intensity"), ("Parameter actions: Intensity", "Expose as graph input")] {
        click(&mut h, Role::Button, button);
        click(&mut h, Role::MenuItem, item);
        let dialog = h.get_by_role_and_label(Role::Dialog, "Expose Parameter");
        assert!(dialog.get_by_role_and_label(Role::TextInput, "Identifier").is_focused());
        let help = dialog.get(By::new().role(Role::Label).label_contains("MCMAT"));
        assert!(dialog.rect().contains_rect(help.rect()));
        escape(&mut h);
        assert!(h.query_by_role_and_label(Role::Dialog, "Expose Parameter").is_none());
        assert!(h.state().session.graph().unwrap().exposed.is_empty());
    }
    h.get_by_role_and_label(Role::Button, "Expose as graph input").focus();
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::MenuItem, "Intensity").is_focused());
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(h.query_by_role_and_label(Role::Dialog, "Expose Parameter").is_some(), "Enter on Intensity opens its draft");
    click(&mut h, Role::Button, "OK");
    assert!(h.query_by_role_and_label(Role::Dialog, "Expose Parameter").is_none());
    assert_eq!(h.state().session.graph().unwrap().exposed.len(), 1);
}
