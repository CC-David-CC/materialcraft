# Architecture

> **Last reviewed:** 2026-11-05 · **Last updated:** 2026-11-05 · **Change:** evaluator and editor organization · **Target:** the professional node-based material workflow

MaterialCraft is a Cargo workspace of small crates in strict layers (`cargo xtask layers` enforces
them). Everything below the UI is plain Rust with no UI toolkit and builds for
`wasm32-unknown-unknown`.

```text
L0  core      materialcraft-core in crates/core extends craft-material-document from storytold/craft-libs.
              The app owns Package, Graph, graph snapshots and indexes, Node, Resource, graph template
              settings, output usages and preview channels. Shared types include Value, function graphs,
              port metadata, base parameters, annotations, curves and gradients.
L0  image     the craft-texture crate from storytold/craft-libs: grayscale or RGBA f32 planes behind an
              Arc (free to share); repeat/clamp sampling, bilinear, box/bilinear resampling, sRGB, 8-bit display
L0  geom      meshes, primitives (rounded cube, sphere, cylinder, plane, torus, material ball), BVH, camera
L1  nodes     29 main-graph entries (NodeDefinition), 85 function operations, four pattern node kinds;
              shared image operations and iterative function/pattern execution
L2  eval      cooking: topological order, output sizes (relative to input / parent, absolute, preview
              cap), parameter resolution (defaults, overrides, bindings to exposed inputs), the
              content-addressed LRU cache, graph instances (sub-graphs, recursion-guarded)
L2  formats   native .sbs packages, .mcraft ZIP packages, .mcmat portable materials, bitmap/SVG decode,
              texture encode (PNG/JPEG/TGA/BMP/WEBP/EXR/HDR), atomic writes
L3  engine    Session (open packages, active graph, selection, 2D/3D view state, snapshot undo, cache),
              the command registry, inspect, sample materials and graph templates
L3  render    the 3D view: BVH ray casts, the height output displacing a subdivided mesh, the
              OpenPBR Surface model and simpler shaders with prefiltered IBL + SH diffuse, point
              lights with shadows, alpha transparency (layered ray compositing) and an alpha
              channel view, ACES or plain sRGB tone mapping; image-based lighting and backgrounds from bundled EXRs.
              Native Vulkan compute for eligible blurs, directional warps and connected grayscale Switch blends
L4  automation MCP server (rmcp), JSON-lines RPC (stdio/TCP with token), bridge client, workspace sandbox
L5  ui-egui   the egui shell: docking (craft-ui), graph editor, library, properties, 2D/3D views,
              dialogs, menus, control channel with synthetic input
apps          materialcraft (desktop), materialcraft-cli, materialcraft-web
```

MaterialCraft keeps `Graph`, `Node` and `Package` in `crates/core` while the project and
material file formats are being finalized. This lets the app change how these types handle
links, editing and publication without changing the shared API on each revision. Once
the formats are stable, a separate change can move reusable definitions into `craft-libs`.

### Rust source compatibility

Code that builds these public structs with struct literals needs to supply the new fields.

- For a manually named node, set `Node::automatic_output_label` to `false`. Use `Node::new(id, def, pos)` for the default. Set the flag to `true` only for a generated output label that may display its channel name. Older saved nodes default to `false`.
- When constructing `Cooked`, set `graph_base_error` to `None` for a successful graph or `Some((parameter, message))` for a failing graph driver. `Cooked::default()` starts without a driver error.
- In a `Cooked` literal, set `pattern_budget` to the FX-Map allowance used for the cook, including failed previews. `Cooked::default()` and `Options::new` use the ordinary allowance.

The public thumbnail types still accept `NodeThumb { cook, port }` and `NodeFace { image }`. Card previews use a separate internal store to keep the previous picture while a replacement renders. `UiState::new_graph_grouping` accepts `Some("package")`, `Some("folder")` or `None`. Settings serialize the folder choice as `"directory"`.

## Cooking

A node's cook is a pure function `fn(&CookContext) -> Result<Vec<Image>, String>`: `CookContext` carries the output
size, the seed, tiling, the inputs (by port order, `None` when unconnected), the resolved parameters,
a resource decoder and the graph's exposed values. `eval::cook` walks the graph in dependency order.
For each node it hashes the definition id, resolved parameters, size, seed, tiling, the keys of its
input images, resource bytes and (for instances) the sub-graph: equal keys hit the cache, so an edit
re-cooks only the nodes downstream of it, and undo finds earlier results again. A failing node shows
a magenta image and its error; nodes after it still cook.

The editor's output cache defaults to 256 MiB and allows up to 8192 entries. Users can change the memory limit under General → Cooker or through `session.resources`. It charges each shared pixel
allocation once across producers, forwarded outputs and bound bitmaps. A traversal can reuse
its completed nodes immediately. It admits new results to the session cache after the traversal
so an early miss leaves later hits available. A bounded weak index lets a cook borrow a result
that was evicted or too large for history while a displayed preview or another caller owns the
complete result. Setting the budget to zero clears both history and the weak index.
Each traversal also reuses the dependency hash
of a linked graph while its package snapshot is immutable. Decoded resource images have a
separate 128 MiB and 128-entry budget. Concurrent preview and export workers share a decode
by resource content and color space. Removing a resource retires its pending cache entry when
the live session refreshes the decoder. A worker can finish using the original bytes.
Both caches use least-recently-used eviction. Closing the last package clears the history and
releases the session's compute device once outstanding work finishes. The next package uses
the configured budget and GPU preference.
Active results, undo, open documents, driver buffers
and display textures have their own lifetimes.

Ordered access stamps let the history trim its oldest entries in one pass. Repeated hits compact
the stamps in batches. A linked graph's key includes its cooking fields and each caller's ordered
connector interface. Moving material nodes or editing graph annotations preserves linked outputs.
Session inspection calculates channel means once per immutable plane and image layout. Its index
holds weak references from the previous inspection, so releasing a preview releases its pixels.

Native editor and headless sessions can dispatch wide normalized Blur, axial Directional Blur and
normalized grayscale Directional Warp to Vulkan. In a single-output instance, the evaluator can
also submit connected same-size directional warps and unmasked grayscale Switch blends together.
Craft-Libs' `FilterPlan` schedules the dependent passes and assigns scratch planes after the last
reader. MaterialCraft submits that schedule on its cook device. Each pass stores its declared
precision. GPU warp input caching uses the shared `ImageBacking` identity, and packed inputs can
upload without creating a retained float view. The final plane is read back for delivery as a
graph image. The render crate owns the optional device, pipelines, sampling windows, and retained
warp inputs. The evaluator checks its output cache before submitting work.
A declined group continues through ordinary node evaluation. The browser and standalone engine use the CPU oracle.
For eligibility, controls and measurements, see the [optimization handoff](optimization/README.md).

Each cook builds a borrowed `core::GraphIndex` for node and connection lookups. `PreparedGraph`
resolves the needed nodes' ports once. For an output request in a supported image-only graph,
parameter evaluation on one-texel scratch images preserves the logical sizes, seeds and formats.
A normalized grayscale Switch at either endpoint requests pixels from the selected input and retains
the other input's drawing properties. Additional requested outputs still evaluate their dependencies.
For large native cooks, a ready queue prioritizes the visible
output's dependencies and the longest remaining chain. Finishing a node releases each consumer
whose last input is ready. Independent nodes share reservations for in-flight content keys.
`node_execution` handles a single node. Parameter resolution, graph instances, value execution, output collection and cache
keys have separate modules. The index lives only for the cook, so it needs no invalidation protocol.

Function execution shares one interpreter. Nested calls borrow wired arguments, defaults and
enclosing variables. Each call stores its own assignments. Pixel Processor keeps this state per
pixel and can reuse a row or column for pure arithmetic that reads one position coordinate.
On the native GPU, the compiler can inline bounded, pure calls and resolve uniform branches
before emitting the pixel shader. It checks image formats and arithmetic bounds on each cook.
Unsupported programs use the interpreter. Ordinary function evaluation retains the full
environment for callers such as FX-Map that read the resulting variables.

Generators take the graph's parent size and filters take their main input's size. Each node can
apply a power-of-two offset or specify absolute dimensions. Editing, the 2D view, 3D material maps
and exports use these same dimensions and share the cook cache. Each export starts with fresh
input sampling state. It can reuse a matching instance from the editor while preserving the
sampling levels of a fresh bake after a precision edit. Pixel-based parameters scale by
`w / 256`. Plain image export
takes its automatic depth from each output's resolved format. The native Export window runs
image batches and material publication on a worker using the document captured on submission.

The material graph's quick-node toolbar edits parent dimensions through `graph.size`. Width and
height start linked. Unlock them for a rectangular graph, or reset both to 256 × 256. The 3D
camera sets the rendered frame size independently of the material maps, using the panel's
physical pixel dimensions or an explicit camera resolution.
If the device supports smaller textures than the cooked image, the 2D view reduces only the
uploaded texture to that limit; source pixels, readout and screenshots retain the cooked size.

Undo, autosave and cook snapshots share each graph’s immutable contents. Editing a graph gives
the writer its own copy, so a submitted backup or export continues to see its original document.

The desktop UI cooks on a worker thread (`ui-egui/src/cook.rs`) from a snapshot of the package.
Node progress, a fitted preview and completion wake the editor. An intervening edit cancels the
old cook and releases its queued pictures.
It publishes progress and completed visible node images while the remaining branches cook. When
Parent Size changes, the 2D canvas resizes the selected port's cached RGBA pixels to its new
dimensions on the first frame. The default zoom lock holds the last magnification, even from
Fit. With the lock off, Fit continues to frame the entire image. The size line shows the
displayed dimensions and identifies the source of a temporary resize. Another resize samples
the original source again. For a large integer enlargement of a small texture, the GPU can draw
the original texels across the new extent. When the source has too little detail for the viewport,
the native worker also evaluates a screen-sized draft of the selected branch. Fixed-size outputs
keep their dimensions. Outputs with a size function keep their previous extent until an evaluation
resolves it. Copy and Save become available with the exact picture. The 3D material switches when
its maps are ready. On a graph switch,
the editor can immediately use a result already cooked for that graph's 3D material assignment.
Otherwise it waits for the selected graph's first result. The browser polls its preview cook across animation frames. Between
nodes, including inside instances, the evaluator yields once its 8 ms slice expires. A newer
edit discards the suspended job. Each individual CPU kernel still runs to completion.

## Commands and automation

`Session` exposes the active package and keeps inactive editing state in `OpenDocument`. Switching
packages retains their undo histories, selections and previews and invalidates pending cook results.
Linked main and Function graph instances store a source path, graph name and cached connector interface.
`linked_packages` publishes source snapshots and refreshes dependent packages; `linked_files`
resolves saved references on native open. Source snapshots share a flat registry of `Arc<Package>`
values whose own registries are empty, so cross-file references cannot create ownership cycles.
The registry is runtime state; SBS serializes the file references and connectors instead.
Function instances share resolved source bodies during a document refresh. Each compiled call
owns its program and reuses its evaluation storage. Straight-line programs receive an execution
budget based on their compiled instructions. Repeated call expansion and loops have separate work
budgets. Material instances suspend on a heap stack, and publication walks reachable definitions
iteratively. Both detect cycles. See the [large graph round trips](optimization/graph-structure.md).
SBS Function nodes store the source URI in their instance data; a `materialcraftInterface` cache
preserves unconnected input pins when a source file is unavailable.

Package folders are part of each graph's SBS identity. Exact paths take priority over leaf names;
a leaf name is accepted only when it is unambiguous. Unconnected function-instance inputs use
the source's declared defaults. Unknown function operations retain their connector names, data
and output designation so an unavailable implementation does not erase the containing graph.
Missing external resources retain their paths for repair on a later load.

Empty folders also persist as native SBS groups. Explorer renders these groups as a collapsible
tree, including resources in their original folders. Folder creation, rename, removal, copying
and moving use engine commands with snapshot undo. Renames and moves update local instance paths;
copies retarget references between copied graphs. The Explorer clipboard survives document changes.
Single clicks select Explorer rows. Double clicks open their graph or input/output preview.
Double-clicking an output or pressing Enter on it also selects its node and centers it at
the current graph zoom. Asking whether to save the active package keeps its camera in place.
The Explorer New submenu creates items immediately with numbered default names, advancing past
name conflicts in the destination folder. Rename remains an explicit context-menu action.

For a graph package such as `sbs://materials/pbr/bricks_001.sbs`, a project first checks
its own directory for `bricks_001.mcraft`, then `bricks_001.sbs`. If neither exists, it
checks `assets/sbs/materials/pbr/bricks_001.mcraft`, then the corresponding `.sbs` file.
The resolver identifies local files by their full paths so projects in different directories
can override the same library link independently. Saved links keep the original `sbs://`
alias and `.sbs` spelling. Both storage formats share one catalog entry.
Native installations can place the library beside the executable or set `MATERIALCRAFT_SBS_DIR`.
Installed and browser builds also embed the standard library. Alias paths cannot escape that root. The Function
Library lists these source graphs and inserts references into Function and processor canvases.
The engine embeds the editable project archives in `assets/sbs/starters/` directly for desktop,
headless and browser builds. Starters link to reusable graphs under `assets/sbs/components/`.
The node library omits the built-in `starters/` folder from disk scans and its embedded
fallback. A separate user library can still organize its own packages under `starters/`.
Library aliases and packages under the app's `assets/` directory (in the source tree or beside
the executable) are read-only on disk. The Explorer marks them with a lock on the package icon.
You can edit a graph in memory. Save asks for a new
destination and Save all lists the package as needing Save as. A separate user library configured
with `MATERIALCRAFT_SBS_DIR` remains writable by its filesystem path.
Resource paths resolve beside their owning package: `resources/tile.png` in
`sbs://functions.sbs` reads `assets/sbs/resources/tile.png`, also addressable as
`sbs://resources/tile.png`. Nested library packages can use `../resources/` paths within
the library root. Filesystem resolution checks the canonical target to prevent escaping that root.
Native SBS saves inside a user library retain loaded resource links and write ordinary relative paths.
Ordinary project saves copy resource bytes alongside the package, and byte-only saves embed them.
Unavailable resources retain their reference and missing state. Font resources first load their
embedded data or their file relative to the SBS package, including user-supplied `cour.ttf`.
Only a missing font uses `sbs://resources/LiberationMono-Regular.ttf`. The same precedence applies
to direct Text font references and unresolved package font references; a blank reference leaves the background untouched. Empty embedded data and empty files do not hide later font sources. If the
fallback is also unavailable, the original SBS font name and reference remain available for repair.
The Text cook rasterizes resolved package fonts. Selecting the built-in stroke font stores the
explicit `materialcraft://font/stroke` reference in the model. A MaterialCraft SBS extension
preserves this option on reopen. To share visible lettering across applications, assign a package font.
Older MaterialCraft builds that predate this extension may discard the explicit stroke-font choice
when resaving SBS or MaterialCraft archives. Keep the original file when exchanging with such builds.

The formats build reads Liberation Mono Regular and its OFL notice from the optional
`CRAFT_FONTS_DIR/fonts/latin-manifest.txt` catalog, verifies its checksum, and embeds only that
face for native and web builds. Font binaries stay in craft-fonts. Set `CRAFT_FONTS_REQUIRED=1`
for releases to fail on an unavailable fallback. Without the optional input, builds still work;
a missing font produces a repairable resource and a load warning. A checkout with the Latin
catalog is required (for example craft-fonts revision `c1db6d1a8ed772191241c3d185e2104be84d8691`).
The [asset attribution](../ATTRIBUTION.md) credits the bundled `.sbs` packages, including nested
materials, to the ArtCraft Team and the MaterialCraft contributors. It records the maintainer's
authorship confirmation for the collection and credits the accompanying resources separately.
Bitmap/SVG references into another package import only the requested resource declarations,
resolving asset paths beside that owner. These become local resource snapshots with distinct
names on collisions; saving retains shared asset links inside the library or carries their bytes
in portable saves. The owning package's graphs are not recursively imported for resource lookup.

Sessions share the process’s parsed library (`engine::node_library`). On native startup,
independent files parse concurrently and the results are assembled in catalog order. A reload checks each file’s content and
each sidecar requested by its parser, including missing files. Matching inputs retain the parsed
package or layout. Each package joins every session's dependencies, so its graphs can be
instanced, and the Library lists them: function graphs under Functions, sorted into its
sub-categories by their folder (`Functions/Math/Pi` → Constant), other graphs under the category
their attributes name: the category picks the top level (`Generator` → Texture generators, `Filter`
→ Filters, `Mesh Adaptive` → Mesh-based generators…) and the first matching tag the sub-category
(`Noise` → Noises, `Blur` → Blurs). Graphs marked `hideInLibrary`, and uncategorized functions
beside material graphs, are helpers and stay out of the Library. A package whose titled frames name Library categories ("Filters - Blurs") can also lay
the tree out (`formats::sbs::read_layout`): each node inside a frame becomes an entry there, listed
as missing until a package in the folder provides it. Installed and browser builds embed all SBS
packages and shared resources, compressed at build time. Library packages share a flat dependency
registry; only sources reachable from open packages refresh their instance interfaces on edits.

Library thumbnails cook one visible native node or graph at a time, with 32 MiB of output caching and 16 MiB
of decoded-image caching. Only output dependencies are evaluated. Editing takes priority, and
leaving a tile or invalidating its source cancels its cook between nodes. A document switch
keeps the installed library's texture revisions. On an explicit library reload, requested
graphs keep their revisions when their preview inputs match. The next job waits for
that worker to finish. The texture store limits retained previews by entry count and pixel bytes.

Native Library previews and the studio spheres on Home and New Graph persist as PNGs under
`previews/` in the platform cache selected by `craft_update::Paths::per_user("materialcraft").cache`: `%LOCALAPPDATA%` on
Windows, `$XDG_CACHE_HOME` or `~/.cache` on Linux/BSD, and `~/Library/Caches` on macOS.
This follows the [Craft storage policy](https://github.com/storytold/craft-libs/blob/main/docs/settings-storage.md).
The stores share one disk budget. Edit → Preferences → Library → Library preview cache stores
the disk limit (default 64 MiB, 0 disables persistence) and maximum stored previews (default 4096).
The supported ranges are 0–65536 MiB and 1–65536 previews. Settings apply immediately to running
workers, with background eviction when lowering either limit, including when all previews are warm.
Older files are evicted first (access times refresh at most hourly). These disposable thumbnails are
independent of projects, autosaves and temporary render storage.

**Rebuild thumbnails** removes stored previews and loaded Library and template textures, cancels pending
previews and discards their results. Each store rebuilds visible tiles one at a time. A job from before
the request cannot write its old result back. One maintenance worker handles trimming and clearing
without blocking the UI. Cleanup failures report an error and disable disk persistence until the next
limit change, rebuild request or restart.
The app also accepts `library.cache.configure` and `library.cache.clear`.
`session.inspect` exposes `libraryCachePreferences`. These commands never edit package contents.

Background workers do all reads, encoding, atomic writes (`craft-atomic`) and eviction; none run
on the UI thread. Keys include the source content, preview size and an explicit renderer revision.
Compatible builds reuse previews. Bump the revision when a cooking or display change can make old pixels stale.
Template sphere keys use the built-in graph contents in a separate namespace from Library tiles.
For a complete SBS material, the key follows connected outputs through graph and function references
and includes the bytes of the referenced resources. Moving graph nodes or editing an independent
sibling leaves the tile reusable.
Dynamic resource bindings and incomplete materials use a conservative package key. Changes
to installed files become visible after `library.reload` or
the next launch, just like the in-memory library. Corrupt, oversized or unavailable cache files
are misses; failed or cancelled renders are never persisted. Concurrent writers use a
nonblocking file lock to share the disk budget. The browser keeps previews in memory only.

`MATERIALCRAFT_CACHE_DIR` overrides the app cache folder (`previews/` is appended); an empty
value disables persistence. Scripted `MATERIALCRAFT_NO_PREFS` runs leave the user's cache
untouched unless that explicit override is provided. Headless UI harnesses keep persistence off.

The local `sbs_library_build` example converts native XML without a model round trip, checking that
computational fields survive presentation edits and reference rewriting. It generates independent
resource substitutes without reading source resource files. It retains supplied graph implementations;
these edits do not establish redistribution rights. Native dependency closure and XML preservation do
not establish runtime compatibility. The `sbs_library_audit` engine example separately reports import
warnings and standalone function compilation failures; it does not validate every graph's output.

Importing a user-supplied function package preserves its graph bodies, connections and positions;
it does not replace them with the bundled library. Redundant legacy instance connectors are retained
on save and evaluated only through the declared inputs. Conflicting obsolete connections remain
visible errors. A shared typed system-variable catalog drives Get-node suggestions and execution.
Ordinary functions expose size, log2 size, pixel ratio, tiling, physical size, UV tile, time and
normal-format variables. Pixel Processor adds `$pos`; FX-Map adds `$pos`, `$depth`, `$depthpow2`
and `$number`. Reusable function instances inherit their caller's scope. Out-of-scope variables
remain undefined even if a user input has the same name, and Set cannot overwrite system variables.
Get properties offer a type-filtered dropdown and accept typed custom names.

Node tiling and pixel ratio resolve from absolute values, the first connected image input or the
parent graph. SBS preserves these inheritance modes and the graph's `physicalSize` attribute.
The host supplies time, UV tile and a raw normal-format integer through `EvaluationEnvironment`;
the static authoring defaults are zero. These values propagate through nested graph instances
without becoming constants in saved functions. Relevant variable changes invalidate cached cooks.
The normal-format integer is passed through without assigning a convention label to an unverified code.

Numeric, Boolean, color, enum and text value parameters can own a Function graph, including
inputs on material graph instances. The six base parameters store their functions separately from
node-specific parameters so native identifiers cannot collide. Size and seed functions establish
the evaluation context before other parameters run; downstream nodes inherit evaluated nominal
sizes rather than capped previews. SBS writes these functions as native dynamic values, including
incomplete graphs. Exposing a parameter creates a typed Get-node function. Properties offers the
same function creation, editing and reset actions for base parameters and instance inputs.
Only Specific Parameters offer exposure: a modal drafts the identifier, label, group, description,
editor, default, limits, clamp and step before one undoable command creates the input and function.
Inheritance buttons show distinct icons for input, parent and absolute modes.

The local `assets/sbs/functions.mcraft` is converted from a user-supplied package with
`cargo run -p materialcraft-formats --release --example standard_function_library -- <source.sbs> assets/sbs/functions.mcraft`.
The converter preserves all 171 function bodies (2,334 nodes), folder paths, identifiers, inputs,
defaults and internal references. It writes new interface-based descriptions, generates node
positions and omits source parameter descriptions, annotations and icons. It rejects import warnings and functions that
cannot compile instead of substituting empty graphs. The source graph bodies are retained;
rewritten metadata does not establish redistribution rights.
Local tests compare every converted body and evaluate all 171 functions against the supplied
package with valid inputs and caller context. External runtime import and numerical compatibility
still require validation. New SBS files use schema revision `1.1.0.202401`. Saving a package
with a three-part numeric app release in `formatVersion` writes that schema revision too.
Other imported format headers carry through subsequent saves. `updaterVersion` records the
workspace release that wrote the file.

A release number in a linked SBS header opens quietly. Saving the source itself
corrects the header. Opening or saving a caller leaves external files untouched.

For ordinary paths the loader tries the saved path first. For a missing external package it tries
the same filename beside the referring file, then the same stem with the other
project extension (`.sbs` or `.mcraft`). Package reads use the caller's access rules
and shared dependency read budget. A library link keeps its `.sbs` spelling when
the underlying file is a `.mcraft` archive. A relative asset can also be found
beside its owner. Inside a legacy `.mcraft` archive, a missing member can match a unique filename
elsewhere in that archive. A member reference never falls back to a disk file.
Reloading replaces the archive's private members so a cached copy cannot hide a
broken link.

A substitute package must provide every referenced graph with the right kind.
An exact graph path wins. A graph that moved to another folder can be found by
its unique identifier. A successful repair stays in memory until the referring
package is saved. Missing, unreadable or ambiguous links leave the affected
instances disconnected and report a warning on open. Cached connectors and
wires remain available for repair. Opening a partial project does not relax
the checks on the root document, archive entries or saving missing content.

Every user-visible action is a `CommandSpec` (`engine/src/*_cmds.rs`): id, label, menu, shortcut,
params doc, `enabled`, `run`. The UI calls them through `MaterialCraftApp::run`; the CLI, the JSON
control channel and MCP dispatch the same ids. `Session::edit` snapshots the package before running
an edit and restores it on error; `edit_merged` folds repeated edits with the same key (a slider
drag) into one undo step. See [control-protocol.md](control-protocol.md).

## The UI

`MaterialCraftApp` owns the session and `UiState` (serde, persisted by eframe, readable and writable
through `ui.inspect` / `ui.set`). The dock (craft-ui) hosts eight panels around the protected graph
panel. The graph editor lays nodes out in graph space, draws cards with thumbnails from the cook
results (uploaded once per cache key), wires as cubic beziers between typed ports (hit-tested
against the curve, so wires can be selected, deleted, swapped or split with a reroute dot), and turns
gestures into commands only when they complete. See [wires-and-alpha.md](wires-and-alpha.md). In a
compatible desktop window, `materialcraft-render` ray traces the 3D view on the same GPU device
that cooks its material. It converts device planes to sampleable textures on the device and
presents the frame through egui. Save Render, copy and screenshots read back the displayed frame.
Tessellation uses the height map on the CPU worker to build the mesh used by the viewport,
picking and geometry export. Wireframe, mesh diagnostics, ray-traced occlusion and shadows,
and windows without a compatible GPU use the CPU renderer.

The view adjusts render quality while the camera moves and uses the configured sample count at
rest. Its state is
`materialcraft_geom::view::View3d` (L0), so the engine edits it through `view.3d` and the renderer
turns it into its settings (`Settings::for_view`) without either depending on the other. The
grid, bounding box, light helpers and tangent space are lines the UI draws over the frame, cut
where a ray from the camera meets the mesh first.

The 3D material has its own `MaterialPreview` assignment state. Automatic graph output usages and
explicit `MaterialSource` overrides resolve to channels from `core::MaterialChannel`, shared with the
renderer and menus. A source records its graph, node and named port; selection and 2D preview do not
change it. `PreviewCook` publishes the editor cook and any other assigned graphs together through
the existing worker/cache, so opening a Function Graph preserves the material. Render invalidation
includes both source assignments and cooked content. Snapshot undo and graph deletion retain or
adjust source ownership; package replacement clears old assignments.

`core::ComponentUsage` defines output metadata once for node properties, SBS and exports. Its
indices stay stable as choices are added; renderable channels remain a separate capability.
Explorer and canvas node labels share display formatting without rewriting identifiers. Explorer
lists every graph input/output, and graph drops dispatch the existing material assignment command.

The regular and function canvases separate drawing, geometry, navigation and input handling.
Shared modules own node cards, selection and annotation gestures. The regular canvas borrows the
document while drawing, then dispatches edits. Graph Properties follows the same pattern; its
`property/` modules separate panel routing, node and graph settings, parameter controls, curves
and gradients. Function and pattern Properties dispatch value edits without cloning graphs in the UI.
Explorer inspection uses a document-and-graph target independent of the canvas. Shared graph
attribute controls retain text drafts until focus changes, then dispatch targeted engine commands.
Inactive packages record those edits in their own snapshot history. Both graph kinds share the SBS
attribute codec; display labels are resolved separately from reference identifiers.

The properties panel builds every parameter editor from the node catalog; the Levels node adds a
histogram editor with range handles on top of its sliders ([levels-editor.md](levels-editor.md)).

### Shared graph editing

The graph panel renders one toolbar before dispatching to the material, Function Graph or FX-Map
canvas. Framing, alignment, distribution and snapping occupy the same positions. Image inserts,
parent texture size, annotations and parent-graph navigation appear only where the graph supports
them. Alignment uses the same engine command for all three models, with explicit embedded node IDs
and an explicit Function target or FX-Map owner ID, so overlapping IDs cannot move the parent material nodes.
Pixel Processor, Value Processor and parameter functions use that same main panel and function node
catalog, with one target-aware availability rule shared by node creation, Library and Add node.
Both processor types accept Sample gray and Sample color to read their image inputs.
A breadcrumb and parent action return from nested functions, FX-Maps and local graph instances
while retaining the parent view and material preview.

The material canvas (`ui-egui/graph/canvas.rs`, a `Canvas` with `ViewTarget::unbounded`) owns framing,
pointer-centered scroll/pinch zoom and navigation shortcuts. `node_selection.rs` keeps `inspected`, the
node the properties show; `port_hit.rs` keeps `PortHit`, the published port record. Node movement uses the engine's `graph_grid::translate`
for both previews and commits.

`engine/graph_edit/` owns Function/FX-Map selection commands, clipboard remapping, deletion and
connected-node traversal. Its small model adapters supply node fields, link direction, ID allocation
and result/root handling. Material clipboard commands retain their named-port connections and
cross-graph clipboard rules. Rendering and connection validation remain specific to each model;
all document changes still pass through engine commands and snapshot undo. `selection_commands.rs`
routes the existing selection and clipboard command IDs to these adapters, including headless calls.
Read-only selection actions borrow the graph. Document, selection and clipboard updates are published
only after validation succeeds; clipboard provenance prevents external links crossing graph targets.
`graph_validation.rs` supplies the same checks to creation, legacy setters and targeted edits.

`graph/editor_target.rs` resolves command ownership for the material canvas, standalone Function
Graphs, FX-Map canvases and embedded Function Graphs. Menus, keyboard shortcuts and
`ui.menu.invoke`, Library and Properties use that resolver; `ui.inspect` reports the same editor and
its canvas coordinates. Embedded editors record their owning graph and close when undo or another
command makes that owner unavailable.
Common context-menu entries live in `graph/edit_menu.rs`. Pointer gestures finish only when their
initiating button is released; Escape or focus loss cancels pending canvas movement.

The Function and FX-Map editors show a `NodeGraph` and dispatch edits from its events. The engine's `graph.function.edit` and `graph.pattern.edit` commands own creation,
movement, connections, values and result/root changes. Function targets identify standalone,
parameter, dynamic-parameter or nested FX-Map functions explicitly. Value updates may request
`merge: true`; `edit.finish` closes that undo group. The UI closes groups at gesture boundaries,
while discrete edits always receive their own undo entry.


## Files

SBS XML is the document representation. The default `.mcraft` project is a ZIP with a single
`package.sbs` and its non-SBS assets under `resources/`. A plain `.sbs` saves assets in an
adjacent `resources/` directory and references them with relative paths. Both project formats
retain references to other packages. Publishing a `.mcmat` material resolves those links,
writes each reachable graph once in `source.sbs` and stores the required assets under
`resources/` in the same ZIP. The same clean-room SBS codec writes native filters,
ports, parameters, function graphs, pattern graphs and resources. Unsupported imports produce
warnings; unknown nodes remain placeholders.

Dynamic Gradient maps native `coordinate` and `uvselector` fields to position and orientation,
including parameter functions. Earlier `position`/`orientation` spellings remain readable.

FX-Map maps the native `hurst` parameter to Roughness, including parameter functions and SBS
round trips. Rendering uses Hurst octave attenuation `2^(-roughness * quadrant_depth)` on each
pattern's opacity, including alpha blending, while retaining the background. Switch, Iterate and
Dot nodes do not increase that depth. Omitted roughness stays neutral for existing documents.
This is an independent depth-weighting model; exact external-runtime pixel parity is unverified.
The default traversal budget of 1,048,576 visits permits full 512-by-512 quadtrees.
The [command line](control-protocol.md#command-line) can raise the traversal, repetition and
raster sample budgets for each FX-Map. Resident GPU raster counters retain their ordinary limits.
Levels channel controls and FX-Map background functions
can return either a scalar or Float4; scalar backgrounds keep opaque alpha. Other vector
parameters retain exact output-type checks. Library conversion qualifies known bare standard
function calls through an existing declared dependency, preserving local definitions and explicit
references. It never chooses an unknown function target.

`formats::project::ProjectFiles` builds either representation without changing the live package.
Imports retain original bytes in snapshot history, including before the first save. Content-based
asset filenames avoid overwriting resources shared by another SBS and allow the XML to be replaced
last. Missing assets cause saving to fail. Existing unreferenced files are left in place. Archives
are read in memory and validate paths, duplicate entries, symlinks and malformed data. Project I/O
and resource imports impose no fixed file-size, resource-count or linked-package-count ceilings.
Autosaves use `.mcraft`. Older archives can contain private packages with no external
file to link to. A disk save extracts those members under `resources/packages/` beside
the project and records their relative paths. Keep these extracted files with the project.
Existing filesystem links and library aliases stay external.

Explorer shows its reserved Resources folder once it contains assets or subfolders. Its Import
submenu accepts bitmaps or SVG vector graphics into the selected asset folder. Subfolders can be
created, renamed and removed; graph creation and graph-folder moves into this tree are rejected.
The root Resources name is reserved regardless of capitalization and cannot be renamed, copied, moved or
removed. Import creates an asset; dragging it onto the canvas or choosing Add to graph creates the
appropriate bitmap or SVG node. Drops from another open package copy the asset into the destination
in one undo step. Imported native SBS groups retain their original resource placement for round-trip
fidelity. Folder Properties exposes Identifier and Description; descriptions persist in native SBS
group `desc` elements, including inside MCRAFT. The reserved root identifier is read-only.

Bitmap imports support DDS, WebP, GIF, HDR, EXR, JPEG, PGM, PNG, TIFF, Targa and BMP. DDS uses the
MIT OR Apache-2.0 `dds` decoder; GIF and ASCII/binary PGM use `image`. GIF loads its first frame;
DDS loads its first surface at the largest mip level. Each bitmap format has its own picker filter,
and vector import offers SVG only. Both pickers include All formats, restricted to their supported
extensions, and descriptive names with extension patterns. Open offers SBS XML Package and
MaterialCraft Project plus All formats; Save As offers those two formats separately.

The browser downloads `.mcraft` directly. SBS downloads use a transport ZIP containing the named
SBS and its adjacent resources; extract it to work with the native files. Both forms can be opened
in the browser. A bare SBS can load embedded assets, but browser file pickers cannot automatically
read adjacent files; use the SBS transport ZIP to include those assets.

The SBS `read` and `write` modules expose codec entry points. `SbsReader` and `SbsWriter` own
serialization state; focused helpers handle values, functions, patterns and canvas annotations.
Native value type codes come from `core::ValueType` rather than a second scalar type table.

See [atomic-workflow.md](atomic-workflow.md) for the tested scope and remaining limitations.

## Other apps

The MCMAT v3 publisher (`formats/src/material/`) copies a selected graph, its reachable graph and function definitions, and their resource bytes into a single SBS document with local references. The shared `craft-mcmat` crate writes the ZIP. The reader selects the sole root graph by its location. `engine/src/material_bake.rs` evaluates variations through the session's cook engine. The CLI exposes the same entry for inspection, TextureCraft's labeled map export and the MaterialX OpenPBR export. Supplied images override the graph's saved input previews for that cook.

Preview cooks publish the editor graph and assigned material graphs together. A synchronous cook
invalidates older worker results. Displacement uses the assigned Height source even while another
graph or an embedded function is open. Native image loading checks dimensions before decoding;
bitmap resources and graph input previews can request linear data-map reads.
