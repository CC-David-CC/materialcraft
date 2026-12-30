//! Release workload for the upstream node widget, with a fixed viewport and no document, previews or editor panels.

use craft_behavior::{CanvasTransform, Selection, keyed};
use craft_ui::contract::{Bind, ShowCollection};
use craft_ui::graph::{Node, NodeGraph, NodeId, NodeKind, PortDirection, PortRef, Wire};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2, pos2, vec2};
use materialcraft_ui_egui::MaterialCraftApp;
use std::time::Instant;

struct BenchNode;

impl NodeKind<()> for BenchNode {
    fn title(&self) -> &str {
        "Node"
    }
    fn port_count(&self) -> usize {
        2
    }
    fn port_name(&self, port: usize) -> String {
        if port == 0 { "Input" } else { "Output" }.into()
    }
    fn port_offset(&self, port: usize, size: Vec2) -> Vec2 {
        vec2(if port == 0 { 0.0 } else { size.x }, size.y * 0.5)
    }
    fn port_direction(&self, port: usize) -> PortDirection {
        if port == 0 { PortDirection::Any } else { PortDirection::Output }
    }
}

/// Frame cost of the widget, interaction, AccessKit generation when enabled, and CPU tessellation.
/// Geometry is generated once. A captured node follows the pointer, as it does in an editor.
fn sample(count: usize, wired: bool, overview: bool, access: bool) {
    let ctx = egui::Context::default();
    if access {
        ctx.enable_accesskit();
    }
    let _fonts = MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
    let ids: Vec<_> = (0..count).map(|at| NodeId::new(at as u32)).collect();
    let source = keyed(&ids, |id| *id);
    let kind = BenchNode;
    let kinds = vec![&kind as &dyn NodeKind<()>; count];
    let columns = count.isqrt().max(4);
    let mut cards: Vec<Rect> =
        (0..count).map(|at| Rect::from_min_size(pos2(12.0 + (at % columns) as f32 * 120.0, 12.0 + (at / columns) as f32 * 94.0), vec2(88.0, 64.0))).collect();
    let first = cards[0];
    let wires: Vec<_> =
        ids.windows(2).filter(|_| wired).enumerate().map(|(at, pair)| Wire::new(at as u64, PortRef::new(pair[0], 1), PortRef::new(pair[1], 0))).collect();
    let zoom = if overview { (480.0 / (count.div_ceil(columns) as f32 * 94.0)).min(1.0) } else { 1.0 };
    let mut pick = Selection::single(ids[0]);
    let origin = (first.center().to_vec2() * zoom).to_pos2();
    let mut times = Vec::new();
    let mut rows = 0usize;
    let mut shapes = 0usize;
    let mut total_passes = 0usize;
    for frame in 0_u32..21 {
        let by = vec2(frame.saturating_sub(4_u32) as f32 * 1.5, 0.0);
        let at = origin + by;
        let mut events = vec![Event::PointerMoved(at)];
        if frame == 3 || frame == 20 {
            events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: frame == 3, modifiers: Modifiers::NONE });
        }
        cards[0] = first.translate(by / zoom);
        let input = RawInput {
            events,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 480.0))),
            time: Some(f64::from(frame) / 60.0),
            ..Default::default()
        };
        let start = Instant::now();
        let mut built = 0;
        let mut output = ctx.run_ui(input, |ui| {
            let _ = NodeGraph::new(&cards, &kinds, &wires).zoom(CanvasTransform::new(zoom, Vec2::ZERO)).selection(Bind::bound(&mut pick)).show_items(
                ui,
                &source,
                &mut |id, _| {
                    built += 1;
                    Node::new(*id, &kind)
                },
            );
        });
        let primitives = output.shapes.len();
        let passes = output.platform_output.num_completed_passes;
        let _mesh = ctx.tessellate(output.shapes, output.pixels_per_point);
        if (5..20).contains(&frame) {
            times.push(start.elapsed().as_secs_f64() * 1000.0);
            rows += built;
            shapes += primitives;
            total_passes += passes;
        }

        // This workload times tessellation and has no painter to apply texture updates
        output.textures_delta.clear();
    }
    times.sort_by(f64::total_cmp);
    let frames = times.len();
    assert!(rows > 0 && shapes > 0);
    println!(
        "widget,{count},{},{overview},{access},{:.2},{:.2},{:.1},{:.1},{:.1}",
        wires.len(),
        times[frames / 2],
        times[(frames * 95).div_ceil(100) - 1],
        rows as f64 / frames as f64,
        shapes as f64 / frames as f64,
        total_passes as f64 / frames as f64
    );
}

#[test]
#[ignore = "release workload for the graph performance review"]
fn shared_graph_scaling() {
    println!("surface,nodes,wires,overview,accessibility,median_ms,p95_ms,rows_per_frame,shapes_per_frame,passes_per_frame");
    for count in [12, 128, 512, 2048, 8192] {
        for wired in [false, true] {
            sample(count, wired, false, false);
        }
        if count <= 2048 {
            sample(count, true, true, false);
            sample(count, true, false, true);
        }
    }
}
