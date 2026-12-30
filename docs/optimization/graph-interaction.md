# Graph interaction performance

A node could stop moving while the pointer continued across the canvas, then jump to the right place on release. On the 12-node filter project, dragging also redrew the Properties inspector and library category tree even when their contents had stayed the same. Both costs occur before material computation can help. [Interaction regression](../../crates/ui-egui/src/graph/interaction_tests.rs)

## Editor measurements

A material node card keeps one texture per cooked output and port, shared across zoom levels and display scales. Each axis is capped at 96 texels, so a 4096 × 2 strip uploads a 96 × 2 texture. Images that already fit are available at their native size, even during a cook. For larger images, the native thumbnail queue averages the source on a cache miss, including partial texels at the edges of each sample, and releases it. Drawing the card then uses the cached texture. Full-resolution preview and export keep their own evaluation-cache lifetime.

In nine cold native store requests for a 4096² grayscale plane, the median request took 0.032 ms and the 96² picture became available in 6.4 ms including frame polling. Changing the display scale from 0.625 to 2 reused the same texture in 0.0005 ms. On the 2048² test image with a one-texel stripe every 64 columns, both tested stripe offsets averaged 4/255 at 96². Before the fix they averaged 0 and 70.67/255.

The replay opened the same two-branch 2048 × 2048 material in locked Linux release builds. In each trial it sent a primary press and 48 pointer moves through eframe input, then released and panned for 32 moves. Timings cover input handling, app logic, egui passes and CPU tessellation. They exclude compositor presentation. The measured machine was a Ryzen 9 5950X with eight Rayon workers. Three before/after pairs alternated order. Both builds in the CPU comparison used the original 512-pixel editing setting to isolate interaction changes.

| Whole-editor event | Before, median | Drag and panel fixes, median | Before, p95 | With fixes, p95 |
| --- | ---: | ---: | ---: | ---: |
| Drag node, 144 moves | 22.2 ms | 13.6 ms | 44.5 ms | 19.4 ms |
| Pan, 96 moves | 21.6 ms | 13.7 ms | 46.6 ms | 26.0 ms |

The pointer traveled 72.1 screen points with grid snapping on. The card traveled 40.0 points before release in the original build and 63.1 with the fix, the snapped position. Both committed one undo entry. The cook epoch stayed constant throughout. Some frames also carried texture uploads as asynchronous previews completed. The raw event cost includes those frames.

In a separate native run, XTest sent 180 moves over three seconds to a selected node with snapping off. The sample counted changes in a screen region around the node during the middle 2.65 seconds. The original editor showed 7 changes, with a longest gap of 764 ms. The corrected editor with the original editing size showed 27 changes, with a longest gap of 113 ms. At the authored 2048 × 2048 resolution, the first uncapped build showed 35 changes with a longest gap of 101 ms. The shipping build showed 39 changes with a longest gap of 129 ms and a median gap of 67 ms. Each run moved the selected card the full 70 horizontal points. This private X11 display used software presentation. These counts describe the captured window on that display.

## Where the time went

Of 140 original main-thread stack samples during held drag and pan, 37 entered Properties, 21 the library, 18 the graph, 13 the 3D view, 11 the top toolbar, 7 the 2D view and 4 the Explorer. The remaining 29 landed in other paths. MaterialCraft now reuses the material node inspector and the library category tree while their inputs are stable. Input, focus, overlays, locale, edited parameters, newly published cooks and library changes can invalidate the relevant view. Thumbnail tiles can still finish and repaint independently. The material graph requests thumbnails when building visible node rows. [Node inspector](../../crates/ui-egui/src/property/mod.rs) · [Library](../../crates/ui-egui/src/library.rs) · [Material canvas](../../crates/ui-egui/src/graph/canvas.rs)

Material, function and pattern graphs calculate a node move from the current pointer and the original press in graph coordinates. The gesture handles selection, snapping, cancellation and the final undoable command. The editors resolve selected wires only for commands that use them. The material editor reuses port lists and connections across frames. Dragging a card updates its hit geometry and the geometry of its incident wires. The material editor still visits every node to prepare card descriptions and positions each frame. [Shared drag offset](../../crates/ui-egui/src/graph/graph_view.rs) · [Material graph](../../crates/ui-egui/src/graph/canvas.rs) · [Function graph](../../crates/ui-egui/src/function/canvas.rs) · [Pattern graph](../../crates/ui-egui/src/pattern/canvas.rs)

## Shared graph widget

The isolated workload exercises the pinned craft-libs widget on an 800 × 480 viewport, using fixed card geometry and a moving row, and includes CPU tessellation. Each cell below is a median of 15 frames after five warm-up frames. A chain has one fewer wire than nodes. The overview fits the entire chain. AccessKit was off except in its named column. [Reproducible workload](../../crates/ui-egui/tests/it/graph_performance.rs)

| Nodes | Visible at normal zoom | Without wires | With wires | With wires and AccessKit | All nodes visible with wires |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 12 | 12 | 0.54 ms | 0.56 ms | 0.66 ms | 0.55 ms |
| 128 | 35 | 0.83 ms | 1.00 ms | 1.27 ms | 2.52 ms |
| 512 | 35 | 0.84 ms | 1.26 ms | 1.54 ms | 7.85 ms |
| 2,048 | 35 | 0.87 ms | 2.86 ms | 4.16 ms | 52.25 ms |
| 8,192 | 35 | 1.00 ms | 11.38 ms | — | — |

At 8,192 nodes and 35 visible rows, the disconnected case submitted 319 shapes. Connecting the same nodes submitted 8,510, an increase of exactly 8,191. Both fit the same viewport. The widget samples each wire into 16 straight segments for its hit shape and again for painting. It scans the entire wire list to decorate each visible card with incoming connections. Free layout also copies card rectangles and scans them for bounds, visibility and hit testing. Zoomed-out paint, accessibility work and tessellation add further cost. [Wire geometry and node decoration](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/ui-widgets/src/graph/mod.rs#L526) · [Free layout](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/behavior/src/item_layout.rs#L850)

Run the isolated comparison from the repository root.

```sh
cargo test --locked --release -p materialcraft-ui-egui --test it shared_graph_scaling -- --ignored --nocapture
```

The keyboard and pointer regression fits nodes 32 million graph units apart in one viewport. The material, Function and FX-Map cameras accept every positive scale their drawing transform can represent. Wheel, pinch and keyboard zoom can continue below the fitted view. At these scales, a label shrinks with its card. Previously the fixed minimum screen font size requested a glyph larger than the font rasterizer could allocate. Image-producing nodes always request a thumbnail when visible. Clearing the thumbnail cache repopulates visible entries on the next draw.

## Deleting a mixed selection

The Delete key used to dispatch the link-only command as soon as it found a selected link. It now removes the selected nodes, their incident connections and any independently selected links in one undo entry. The keyboard regression selects a node and an unrelated link in the material graph. Standalone and embedded Function graphs and FX-Maps exercise the same command. An invalid node or link rolls the whole edit back. The link context menu still provides its explicit link-only command. [Keyboard regressions](../../crates/ui-egui/src/graph/interaction_tests.rs) · [Command and undo grouping](../../crates/engine/src/edit_cmds.rs)

A shipping CLI batch opened the 100,001-node structural fixture, added and connected a Blur, selected all 100,002 nodes, deleted them and the selected link, then undid the edit and selected the restored Blur. Using one membership set for nodes, links and selection reduced the complete batch from 5.13 to 2.74 seconds on four pinned cores, including import and undo. Both runs restored the same graph. [Structure fixture generator](graph_structure.py) · [Graph removal](https://github.com/storytold/craft-libs/blob/main/crates/material-document/src/graph.rs)

## Upstream handoff

1. **Retain the owner of a free-layout drag.** The shared collection re-tests the original screen point against current card positions on its ordinary row-drag path. Once the card leaves that point the branch stops emitting updates. Release still commits the full delta. The same branch exists on the main revision inspected, cbdd0f88. The separately captured part path already updates directly. Test long moves, reversal, multiple selected cards, zoom, cancellation and one commit. [Pinned drag implementation](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/ui-contract/src/contract/items/drag.rs#L796) · [Main revision inspected](https://github.com/storytold/craft-libs/blob/cbdd0f88cf9cab08d0c2134b4c497366414e3fab/crates/ui-contract/src/contract/items/drag.rs#L837)
2. **Index wire endpoints and reuse sampled geometry.** Build the incoming-wire lookup once per topology change. Keep each curve and its bounds until an endpoint, port layout or relevant style changes. Share those samples between painting, hit testing and marquee selection. Check wires crossing the viewport with both endpoints offscreen, folded curves, zoom-dependent hit tolerance and ports moved during a drag. [Shared graph](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/ui-widgets/src/graph/mod.rs#L407)
3. **Give spatial layouts reusable geometry.** Support a revisioned row layout that can answer viewport, point and marquee queries and update only moved rows. Consumers should retain stable keys, navigation order, focus, keyboard actions and accessible names. Compare the same connected and disconnected workloads, including normal zoom and a whole-graph overview. MaterialCraft can use the same revisions for its port descriptions and automation hit map. [Layout construction](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/ui-widgets/src/graph/mod.rs#L729)
4. **Bound glyph rasterization in local coordinates.** A fixed minimum screen label size becomes an arbitrarily large font in the transformed graph layer. Review glyph allocation at extreme scales and shape text at screen scale or let a label shrink with its card. Applying the zoom before narrowing the camera offset to screen precision also keeps very distant coordinates finite. [Node text sizing](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/ui-widgets/src/graph/kind.rs#L232) · [Canvas layer transform](https://github.com/storytold/craft-libs/blob/b8c299587211efa43d6dc7891924670b997d75ed/crates/behavior/src/canvas/view.rs#L181)
