//! One integration-test executable avoids linking the same dependencies for every feature.

mod agent_requests;
mod canvas_focus;
mod clipboard_shortcuts;
mod color_pickers;
mod dialog_chrome;
mod export_window;
mod graph_performance;
mod graph_properties;
mod graph_toolbar;
mod interface_scale;
mod library_layout;
mod menu_bar;
mod menus_review;
mod new_graph_dialog;
mod numeric_input;
mod panel_review;
mod preferences_window;
mod preview_resolution;
mod resolution;
mod slider_round_values;
mod spacing;
mod view2d;
mod view3d;

/// Keep the Library visible while testing input without rendering unrelated material previews.
fn input_test_ui() -> materialcraft_ui_egui::UiState {
    let mut ui = materialcraft_ui_egui::UiState::default();
    ui.library_category = "Graph items".into();
    ui
}
