# Control protocol and MCP

> **Last reviewed:** 2026-11-02 · **Last updated:** 2026-12-06 · **Change:** minor (set up MCP with `materialcraft-cli` alone, for the open window or without one) · **Target:** the professional node-based material workflow

Agents drive MaterialCraft three ways, all dispatching the same engine commands:

1. **MCP** ([Setting up an MCP client](#setting-up-an-mcp-client)): plain `materialcraft-cli mcp` drives the open window
   while Edit › Preferences › AI Agents › Let AI agents use this window is on; `mcp --headless` is an
   in-process session, files only below `--automation-read-root` / `--automation-write-root` (also
   spelled `--read-root` / `--write-root`; `serve` takes them too). Bridging to an app started with
   `--control` (`--bridge <port>`) is deprecated.
2. **JSON lines** (`materialcraft-cli serve`): the same methods on stdio, or on `127.0.0.1:<port>`
   behind a token.
3. **The app's control channel** (`materialcraft --control <port>`): one JSON request per line,
   `{"id", "method", "params"}` → `{"id", "ok": true, "result"}` or `{"id", "ok": false, "error"}`.
   The transport and its authentication are the Craft framework's. A connection authenticates
   first, within 10 s: with `{"method":"auth","params":{"token":"…"}}`, or with the challenge
   handshake (`auth.challenge`, then `auth` with the proof), which never sends the token. Until then
   nothing else is answered. The token is 64 hexadecimal characters: `MATERIALCRAFT_CONTROL_TOKEN`
   (the desktop app refuses any other form and starts no server; the headless `serve --port`
   still takes 16 to 1024 printable ASCII characters; versions before the Craft framework took those in
   the desktop app too, so a script that sets a shorter token must now set 64 hexadecimal characters,
   for example from `openssl rand -hex 32`, or leave the variable unset), or else the token in
   `<temp>/materialcraft-control-<bound port>.token`. That file is read when it exists (it must be
   a regular file the owner alone can read) and otherwise created with a fresh random 256-bit
   token (mode 0600 on Unix); a file that cannot be trusted keeps the control server off, with
   `MATERIALCRAFT_CONTROL_TOKEN` as the alternative. Clients (`materialcraft-cli mcp --bridge`)
   refuse a token file that is a symlink, not a regular file, not owned by them, or accessible to
   group or others. A request line is at most 1 MiB, at most 16 connections are served at once,
   and a connection idle for 30 s is closed. A request the app has not answered within 60 s
   gets a `timeout` error. Whoever holds the token has full engine-command authority, including
   host file access.
   Set `MATERIALCRAFT_NO_PREFS=1` for scripted runs so the user's layout is left alone.

SBS saves, Save As and archive packaging use `formatVersion` to declare the file schema and
`updaterVersion` to record MaterialCraft's workspace release. New files and earlier files with
a three-part numeric release header use schema `1.1.0.202401`. Other imported format revisions
carry through subsequent saves.

## Setting up an MCP client

Install the CLI with `cargo install --path apps/materialcraft-cli --locked` (into
`~/.cargo/bin`; `which materialcraft-cli`, or `where.exe` on Windows, shows the path), or build it with
`cargo build --release -p materialcraft-cli` (`target/release/materialcraft-cli`). Then register
it in your agent tool's MCP configuration as a stdio server the tool starts itself, with the
absolute path of the binary as the command. Two setups:

**The open window.** In MaterialCraft turn on Edit › Preferences › AI Agents › Let AI agents use this window
(off by default; Allow Agent Control below it must stay on, as it is by default; with the suite's
`AI-MCP` flag, ArtCraft Launcher › Settings › AI agents instead), and register plain `mcp` (no arguments besides it):

```json
{ "mcpServers": { "materialcraft": { "command": "/path/to/materialcraft-cli", "args": ["mcp"] } } }
```

While it is on, the window serves agents on a loopback port with a token only
your user can read, and publishes where in `agent-connection.json` in its settings folder; the CLI
reads that file on every tool call, so the configuration holds no port and no token, and the app
may start, quit or restart while the client stays connected. Files are opened and saved only in
the agent folders ([Open-window sessions](#open-window-sessions)). Turning it off stops the server
at once; the same entry then works without a window, with no file access (or the roots, when
given). A session that started without a window (the setting off at its first tool call) stays
without one until the MCP client restarts the server, also after the setting is turned on.

**Without a window.** The arguments are
`mcp --headless --automation-read-root <dir> --automation-write-root <dir>`, and both folders must
already exist (the server stops at start otherwise). For a client that reads a JSON configuration:

```json
{
  "mcpServers": {
    "materialcraft": {
      "command": "/path/to/materialcraft-cli",
      "args": ["mcp", "--headless",
               "--automation-read-root", "/work/materials",
               "--automation-write-root", "/work/materials"]
    }
  }
}
```

The roots confine the agent: path tools take forward-slash paths relative to them, files are read
only below the read root and written only below the write root, and without roots there is no file
access. `--headless` keeps the session without a window, an in-process session on the atomic
sample. The tools are listed in [MCP tools](#mcp-tools).

## Methods

| Method | Where | What |
|---|---|---|
| `ping` | all | `"pong"` |
| `command.list {filter?}` | all | every command: id, label, menu, shortcut, params doc, enabled |
| `command.run {id, params?}` | all | run one command (programmatic: never opens a dialog) |
| `command.batch {steps}` | headless | run `[{id, params}]` in order, stop at the first error |
| `session.inspect` | all | package, graphs, the open graph's nodes (def, params, bindings, base, ports, cook error/size/mean/ms), wires, frames, comments, pins, exposed inputs, views, history |
| `package.open {path}` / `package.save {path?}` | headless | workspace-scoped package I/O |
| `bitmap.import {path, name?}` | headless | embed an image as a resource |
| `outputs.export {dir, format?, pattern?, depth?, size?, graph?, outputs?, colorSpaces?, profile?, preset?, values?, inputs?, normalFormat?, displacementScale?}` | headless | cook at full size and write the outputs: `size` is the larger side or `[width, height]`, `outputs` lists identifiers (default all), `colorSpaces` maps identifiers to `srgb`, `linear` or `raw` (default by usage) |
| `material.export {path, graph?}` | headless | write a portable `.mcmat` below the write root |
| `render {view?, width?, height?, yaw?, pitch?, scene?, node?, port?, full?, tiling?, hq?, displacement?}` | headless | `{width, height, base64, png, mime: "image/png"}`: a PNG of the 3D view or of one node (`png`, the original key, carries the same base64 as `base64`); `hq` is the beauty render (displaced mesh, ray-traced AO, shadowed key light, 3×3 supersampling), `displacement` its depth in scene radii |
| `ui.inspect {query?, role?, focused?, limit?}` | app | the on-screen widgets (`widgets`, `count`, `truncated`: the window's accessibility tree, filtered by the four keys; absent before the window drew a frame). The default list shows up to 500 widgets and prioritizes open menus when truncated. An explicit `limit` preserves tree order. The reply also includes the UI state (`state`), the held unsaved-changes prompt (`unsaved`: the action it holds, or null), the graph view rectangle, every node's screen rectangle, every port's identifier, display label and screen position, the open subgraph editor with its selected nodes and wires, fps, the toasts on screen (`toasts`: `{text, error}`), the open framework dialogs (`dialogs`: `{id, parent, key, fields}`), and the [capture hooks](#capture-hooks)' fields |
| `ui.menu.list` / `ui.menu.invoke {id}` | app | the menu catalog with each item’s current primary shortcut (null when unbound). Invoke behaves like a click. App dialogs, including Preferences, the unsaved-changes prompt, file dialogs and update prompts or result windows disable menu items. `ui.menu.invoke` returns an error naming the blocker. Home and the update installation notice leave the menus available. When a file dialog is the only blocker, commands that show a file dialog stay enabled and have no effect until it closes |
| `ui.set {...}` | app | recursively merge fields into the UI state; the [capture hooks](#capture-hooks)' keys are applied after the merge |
| `ui.input {events}` | app | event descriptions run as the framework's input methods, below; replies `null` once the input is processed |
| `ui.click`, `ui.focus`, `ui.move`, `ui.wheel`, `ui.key`, `ui.type`, `ui.release`, `ui.drop` | app | the framework's synthetic input, below |
| `ui.dialog.set {dialog, field, value}` or `{dialog, fields: [{field, value}]}`, `ui.dialog.confirm {dialog, choice?}`, `ui.dialog.cancel {dialog}` | app | answer a framework dialog as its controls would; `dialog` is an id from `ui.inspect`'s `dialogs` or `"top"` |
| `view.screenshot {view?: "3d"\|"2d"}` | app | The displayed image as `{base64, mime, width, height}` with PNG data and dimensions in pixels. The legacy `png` alias is included when both copies fit the 8 MiB reply. If one copy exceeds the budget or the agent's image limits, the app reduces the image proportionally and reports `sourceWidth` and `sourceHeight` alongside the returned dimensions. |
| `ui.screenshot {region?}` | app | the whole window, or `region` `[x0, y0, x1, y1]` of it in points, once it has settled: `{base64, mime: "image/png", width, height, pixels_per_point}`. The app has no automation write root, so a `path` is refused |
| `ui.resize {width, height}` | app | window size in points |
| `ui.graph.openTab {breadcrumb?}` | app | open a separate view of the current editor or of the indicated breadcrumb (zero-based from the root). Returns `{tab}` with the new view ID |
| `ui.graph.activateTab {tab}` | app | switch to the view with this ID from `graphTabs`. Returns `{tab}` |
| `ui.panel.titleAction {panel, action, tab?}` | app | invoke a panel title button (`pin`, `undock`, `maximize`, or `close`). For `panel: "graph"`, `tab` chooses a view by ID. The 2D view tools use `histogram` and `information`. Open them with the corresponding `view.2d` flags. Closing either panel clears its flag. Returns `open`, `pinned`, `floating`, and `maximized` |

### Undo preferences and document history

`session.history {undoLimit?}` reads or sets the number of retained undo steps per package
(1–10,000; default 200). This is an app preference, independent of SBS contents. The desktop and
web app expose it under **Edit → Preferences → Undo history (steps)** and persist it with UI
preferences (`prefs.history.undoLimit`). Changing it applies to every open package and future
edits; lowering it drops the oldest excess states from the undo and redo stacks.

`edit.undo {document?}` and `edit.redo {document?}` default to the active package. An explicit
document id operates on that package without switching the canvas. UI Undo/Redo target the
package whose graph is being inspected in Explorer, or the canvas package when no graph is
being inspected.

### Cook resources

`session.resources {}` reports the cook-history limit in `cacheMib`, whether filters may use the
GPU in `gpuFilters`, and the current history size in `retainedBytes` and `entries`. Provide a
setting to update it. For example, `{"cacheMib":512,"gpuFilters":false}` gives CPU cooks a
512 MiB history. The accepted range is 0–2048 MiB and the default is 256 MiB. Lowering the cap
evicts the least recently used entries immediately. Changing the cap invalidates in-flight
preview work so the next cook extracts packed channels within the new budget. Zero disables
reuse and clears history. The active preview still owns its displayed pixels. The cap applies
to history separately from undo, codecs and driver allocations. Closing the last package
releases cook history. The next package
starts with the session's configured limit and GPU preference.

Native sessions also report the following settings under **Edit → Preferences → General → Resources**.

- `workThreads` sets the desktop CPU worker limit at the next launch. The maximum slider
  position stores zero for automatic sizing, which respects `RAYON_NUM_THREADS`.
- `reservedCores` leaves that many logical processors available when preparing bundled
  dependencies for a save. The default is one. A save always has at least the calling thread.
  Small packages run serially. Large batches use at most four writers and may use fewer
  to limit memory use. Archive writes remain sequential.

Both fields take integers from zero through `availableThreads`. The reply distinguishes
the configured values from the current Rayon pool size in `activeWorkerThreads`.
`saveWorkerLimit` reports the CPU budget before the package-size and memory limits.
For example, `{"workThreads":1,"reservedCores":0}` limits save preparation immediately.
A running session keeps its existing shared pool. A CLI session does not save desktop settings.
These limits do not set process affinity or limit GPU work.

The editor saves these controls under **Edit → Preferences → General → Cooker**. In the CLI and
confined MCP server the command sets the current session. Single CLI commands cook on the CPU by
default. CLI batches, the editor and native servers automatically select eligible GPU filters and
can reuse the device across cooks. Set `MATERIALCRAFT_COMPUTE=auto` to enable that selection for
one command. A native editor sharing its presentation queue also admits small producers in
automatic mode. Standalone automatic jobs without resident inputs use size thresholds.
Set `gpu` to prefer eligible jobs regardless of size, or `cpu` to force CPU cooking.
An unavailable device falls back to the CPU. Disabling GPU filters releases the session's device when outstanding
work finishes. Already computed, compatible outputs stay reusable. The browser uses CPU filters.

### Synthetic input

The framework's input methods queue input for the window and reply `null` once the app has
processed all of it (or `input cancelled: …` when the window dropped it), so a following
`ui.inspect` sees the effect. Points are window points (take them from `ui.inspect`'s `widgets`,
`nodes` and `ports`). Modifiers are `shift`, `alt`, `command` and `ctrl` flags, top-level or under
`modifiers` (`command` is Command on macOS and Ctrl elsewhere; elsewhere `ctrl` counts as it).

| Method | Params |
|---|---|
| `ui.click` | `{x?, y?, button?, count?, hold?, modifiers…}` at a point, or `{id \| label, button?}` on a widget of `ui.inspect`'s `widgets` (its own click, or its context menu for `right`); `button` is `left`, `right` or `middle`; `count: 2` is a double click; `hold` keeps the last press down until `ui.release` |
| `ui.focus` | `{id \| label}`: move the keyboard focus to that widget |

`ui.click` and `ui.focus` also take the earlier app's target forms: the fields wrapped in `target`, and `index` with a `label`. A label that names several widgets, none that takes the action, or only a description names the `index`th (default the first) in reading order, as the earlier app picked it; a click then presses the pointer at that widget's centre.
| `ui.move` | `{x, y, rest?, modifiers…}`; `rest` seconds the pointer stays (at most 10) |
| `ui.wheel` | `{x?, y?, dx?, dy?, unit?, modifiers…}`; `unit` is `points` (the default) or `lines` |
| `ui.key` | `{key, hold?, modifiers…}` with key names `A`, `Enter`, `Space`, `Delete`, `F5`, … |
| `ui.type` | `{text}` |
| `ui.release` | `{button? \| key?, x?, y?}`: what a `hold` kept down; with neither, everything held |
| `ui.drop` | `{paths, hover_only?, x?, y?}`: hover files over the point and drop them |

### Event lists (`ui.input`)

`ui.input` takes a list of event descriptions and runs each as the input methods above, checked
as a whole before any of it is queued (at most 10,000 calls). Positions are window points.

```json
{"method": "ui.input", "params": {"events": [
  {"type": "drag", "from": [512, 140], "to": [600, 220], "steps": 12},
  {"type": "click", "pos": [700, 300], "button": "left", "modifiers": ["ctrl"]},
  {"type": "doubleClick", "pos": [640, 180]},
  {"type": "scroll", "pos": [640, 300], "delta": [0, -120]},
  {"type": "key", "key": "Space"},
  {"type": "text", "text": "perlin"},
  {"type": "key", "key": "Enter"}
]}}
```

Types: `move` (`ui.move`), `down` (a held `ui.click`), `up` (`ui.release`), `click` (`ui.click`),
`doubleClick` (two), `drag` (a held press at `from`, `steps` moves, default 8, and a release at
`to`), `scroll` (`ui.wheel`, `delta` `[dx, dy]` in points, default `[0, -120]`), `key`
(`ui.key`), `text` (`ui.type`). Buttons: `left`, `right`, `middle`. `modifiers` is a list of
`ctrl`, `shift`, `alt` and `cmd`; `ctrl` and `cmd` are the shortcut modifier, Command on macOS.

### Capture hooks

Methods that drive the app into a state a capture shows, or report what is on screen. A target is
`{id | label, index?}` or `{target: {id | label, index?}}`, an `id` from `ui.inspect`'s `widgets`.

| Method | What |
|---|---|
| `ui.toast {text, error?}` | post a toast as the app does |
| `ui.update.status {status, version?, message?}` | show an updater outcome without the network: `idle`, `checking`, `upToDate`, `available`, `failed` (desktop only) |
| `ui.explorer.select {target}` | select an Explorer row as a click does |
| `ui.explorer.menu {target, open?, pick?}` | open the row's context menu, then hover the submenu labelled `open`, or run the menu command `pick`. Save and imports are refused for bundled packages. `ui.explorer.exportMaterialX` requires a material graph row. |
| `ui.explorer.rename {target, name?}` | open the rename field with `name` typed in; replies once the input is processed, so read the text with a following `ui.inspect` |
| `ui.properties.parameterMenu {id, param, base?, menu?}` | open a parameter's actions menu, or with `menu: "inheritance"` a base parameter's inheritance menu |
| `ui.properties.expose {id, param, identifier?, label?, group?, description?, open?}` | open the Expose Parameter dialog with fields filled; `open: "group"` opens its group list |
| `ui.library.select {entry, menu?}` | select a library entry, and open its context menu |
| `ui.library.filter {open}` | open or close the Library filter popup |
| `ui.graph.openFunction {node?, parameter, base?, document?, graph?}` | Open a node function. On a pattern canvas, `node` is the pattern node. Omit `node` and pass `base:true` with `randomseed` or `outputsize` to open an existing graph driver in its owning document and graph. |
| `ui.drag.hold {graph, document?, pos}` / `ui.drag.release {drop?}` | hold a graph drag payload with the pointer at `pos`; release it there (`drop`, default true) or cancel it |

To open **Preferences → Shortcuts**, call `ui.set` with `{"preferencesPage":"shortcuts","windows":{"preferences":true}}`.

`ui.set` keys: `preferencesPage`, `cookHold` (holds cooking and thumbnails), `view3d
{sceneBrowser, tool, navigationTool, selectionTool, displayToolsHidden, selected, inspected, materialIndex}`.
The `inspected` key accepts `scene`, `mesh`, `material`, `lights`, `ambient`, `light1`, `light2`,
`camera`, `environment`, `renderer`, or `null` to release 3D inspection. Choose a specific material
input with, for example, `{"view3d":{"materialIndex":0,"inspected":"material.specularRoughness"}}`.
The suffix is the shader parameter ID for an image or scalar input. For example,
`material.scatteringRedShift` opens the Red shift control. Slot 0 is the default material. The patch is rejected
if the slot does not exist or its shader lacks the requested input.
`navigationTool` chooses the camera or light for dragging. `selectionTool` enables mesh picking
on click. The legacy `tool` field also accepts `select`. `shortcutOverrides` takes keys; a mouse
press in it, such as `Shift+MMB`, is an error and nothing changes. `ui.inspect` adds `wires`,
`nodeSearch`, `view3d`, `view2dImage`, `view3dPicture`, `cookProgress` (parent dimensions, completed and total nodes during a native editor cook), `preferencesPage`, `cookHold`,
`librarySelected`, `explorerRows`, `drag` and `hookErrors` (requests no panel served, drained by
the read).

## Key commands

| Command | Params |
|---|---|
| `graph.function.variables` | `{id, target?: FunctionGraphTarget}` lists names for Get, Set and Is Defined. Get filters by result type and scope. Set offers local names matching its connected value. |
| `session.environment` | `{timeSeconds?, uvTile?: [int, int], normalFormat?: int}` updates host evaluation values without modifying the package; `{}` reads them; defaults are zero and the normal-format code is passed through |
| `graph.context` | `{physicalSize?: [x, y, z], pixelSize?: [width, height], pixelRatio?: 0\|1, tiling?: [horizontal, vertical], pixelSizeMode?, pixelRatioMode?, tilingMode?, document?, graph?}` edits a material graph with undo. Pixel size scales sampling on each axis within ±8192 and leaves the image dimensions unchanged. Supplying a value selects `absolute`. An explicit mode takes precedence and can restore `relativeToParent` without changing the literal. `{}` reads the context. Reusable functions receive their caller's context. |
| `graph.outputSize` | `{document?, graph?, value: [width, height], inheritance?: absolute\|relativeToParent\|relativeToInput}` edits local output dimensions. Use integer log2 exponents from 0 to 13 for absolute dimensions. Both relative modes accept signed offsets from −12 to 13. For example, `{"inheritance":"relativeToInput","value":[-1,-1]}` halves both dimensions of the input image. Omit `inheritance` to preserve the existing mode. The command leaves the parent dimensions set by `graph.size` unchanged and rejects function graphs or function-driven sizes. |
| `graph.templates` | Lists 29 editable projects embedded from `assets/sbs/starters/`, the empty graph and templates in open packages. Each includes `id`, `label`, `description`, `kind`, `category`, `section`, `graphType`, `materialModel`, `aspect` and `capabilities`. A local entry also gives its `source` package, document, graph path, size and icon. Use its session-local ID with `file.new` while the source is open. Standalone blank functions and packages have separate actions. |
| `file.new` | `{template?, name?, folder?, kind?, size?, height?, document?, newPackage?}`. The starter determines the kind. An explicit `kind` must agree (`material`, `function` or `package`). For compatibility, `{"kind":"function","template":"empty"}` also creates a standalone function. For older calls, `pbr` (the command default) resolves to `standard`, and `atomics` resolves to `loop`. Only the current starter IDs appear in the catalog. New Graph opens on `layered` at 128 × 128 with a new package selected. Image dimensions are powers of two from 1 to 8192. Height defaults to the template aspect, normally square or 2:1 for `panorama`. Explicit height overrides it. `document` selects an open package by ID. `newPackage: true` cannot be combined with `document` or a nonempty `folder`. |
| `file.newPackage` | `{name?, empty?}`. For compatibility, the default includes one graph with six connected material outputs. `empty: true`, `file.new {"template":"package"}` and the Empty package menu action create a package with no graphs. The `empty` template creates one empty material graph. |
| `graph.node.edit` | `{}` resolves the selected FX-Map, processor or graph instance to `{kind, node, parameter?, graph?, document?, path?}`; use `ui.menu.invoke` to open its reference in the graph panel |
| `graph.node.info` | `{id}` returns `{text}` describing a main-graph node without changing the document or node clipboard |
| `graph.instance.add` | `{document or package, graph, function?: FunctionGraphTarget, at?, snapToGrid?, connectFrom? or connectTo?: {node, port, instancePort}}` adds a linked graph instance from an open or library package; requires a source output and rejects dependency cycles. Material graph connections use the existing node and port plus the selected instance port, and are part of the same undo step as insertion |
| `package.activate` | `{document}` activates an open package while retaining each package's selection, views and undo history |
| `package.close` / `package.closeAll` | `{document?, discard?}` / `{discard?}` closes one/all packages; modified packages require explicit discard. In confined automation, omit `discard: true` for `package.close` and save modified packages before closing them individually. |
| `folder.create` / `folder.rename` / `folder.remove` | `{parent?, name?}` / `{folder, name}` / `{folder}` edits SBS folders, including empty folders; removal includes descendants and supports undo |
| `explorer.copy` / `explorer.paste` | `{graph? index, folder?}` / `{folder?}` copies a graph, folder subtree, or package contents and pastes into a folder or the package root; internal references follow the copies |
| `explorer.move` | `{graph? index, folder?, parent?}` moves a graph or folder within the active package and updates local graph references |
| `file.reload` | `{discard?}` reloads the active document in place; unsaved changes require explicit discard |
| `file.saveCopyAs` | `{path}` writes a copy without changing the active document's path, modified flag, or history |
| `graph.pattern.set` | `{id, pattern}` replaces an FX-Map subgraph with cycle validation and undo |
| `graph.node.add` | `{def, at?, params?, connectFrom?: {node, port?}, label?}` |
| `graph.connect` / `graph.disconnect` | `{from, fromPort?, to, toPort?}` / `{to, toPort}` |
| `graph.wire.insertDot` | `{to, toPort, at?}`: split the wire feeding `to.toPort` with a reroute Dot node at `at` (graph point, default midway), selected |
| `graph.wire.swap` / `graph.wire.delete` | `{wires: [{to, toPort}, ...]}`: exchange the sources of exactly two wires / delete any listed wires, one undo step each |
| `graph.node.param` | `{id?, document?, graph?, param, value}`: numbers, `[x, y]`, `"#rrggbb"`, enum index, curve `[[x, y], …]`, gradient `[[pos, color], …]`, or a typed value `{"t": "function", "v": {...}}` |
| `graph.node.value_input` | `{id, name, type?, rename?, remove?, document?, graph?}` edits an extra typed socket. Renaming updates its wire and local function references. Disconnect and remove local references before changing type or removing the socket. |
| `graph.node.input_setting` | `{id?, setting, value}` edits a value input's editor, choices, limits, step, clamp or visibility. A list keeps its selected stored value if present, otherwise it selects the first remaining entry. |
| `graph.node.fx_map.auto_level` | `{id?}` updates the global opacity of an FX-Map from its cooked luminance, in one undo step. |
| `graph.node.port_settings` / `graph.node.output_settings` | `{id?, usages?, visibleIf?, metadata?, document?, graph?}` edits a graph port. Each usage has a `name` and optional `components` and `colorSpace`. Metadata entries have a `type` (`string` or `url`), `key` and `value`. A resource URL uses its path within the package and optionally the external `package` file. Passing an empty list clears that list. The output-specific command accepts only outputs. |
| `graph.node.portal` | `{id?, name?, source?, document?, graph?}` names a Dot or links its input to a named Dot in the same graph. A null source clears the portal connection. Function graphs accept the equivalent `portalName` and `portalInput` edits through `graph.function.edit`. |
| `graph.node.base` | `{id?, document?, graph?, param, value?, inheritance?}` edits one base parameter; legacy `{sizeMode?, size?, format?, seed?, tiling?}` fields remain supported |
| `graph.selection.copyBase` | `{id, ids, param, document?, graph?}` copies the specified node's value and inheritance to the other nodes in `ids` as one undo step. Include the source in `ids`. A missing node, incompatible port or driven setting aborts the whole copy. |
| `graph.port.add` | `{def, type?, document?, graph?}` creates an `input_color`, `input_grayscale`, `input_value` or `output` node. Only a value input accepts a `type`. The result contains the node `id` and generated `identifier`. |
| `graph.port.remove` | `{id, document?, graph?}` removes an unwired interface node. Disconnect or reset instance references first. Remaining ports keep their names and order. |
| `graph.primaryInput` | `{id, document?, graph?}` selects an image input as the source for input-relative settings. Pass `null` as the ID to clear the selection. |
| `graph.baseFunction` | `{param, function, document?, graph?}` attaches a function to the material graph. Use `randomseed` with an integer result or `outputsize` with an integer pair. A null function restores the stored literal. |
| `graph.exposed.prepare` | `{bind: {node, param}, default?}` returns editable input settings without changing the graph; only Specific Parameters can be exposed |
| `graph.exposed.add` / `graph.exposed.set` | `{document?, graph?, id?, label?, group?, description?, userData?, visibleIf?, connectable?, default?, min?, max?, editor?, clamp?, step?, bind?: {node, param}}` / `{id, value, document?, graph?}`. With `bind`, the identifier can be generated automatically. Authored numeric clamps apply to overrides. The `editor` is `slider`, `angle`, `input`, `color`, `dropdown`, `toggle` or `text`, subject to the parameter type |
| `graph.node.function` | `{id?, document?, graph?, param, base?, mode?: empty\|constant, value?, function?, remove?}` attaches an owned parameter function; constant creation captures its current value, or uses the supplied `value`; empty creation has no output |
| `graph.node.bind` | `{id?, document?, graph?, param, base?, input}` attaches a typed input function; `input: null` clears the driver |
| `graph.node.function.edit` | `{id?, param, base?}` resolves the function target and opens it when dispatched by the UI |
| `graph.node.parameterInfo` | `{id?, document?, graph?, param, base?}` returns the expected type, current value or error, function, input link, inheritance and warnings |
| `graph.node.reset` | `{id?, document?, graph?, param?, base?}` removes the driver and restores defaults; omit `param` to reset the selected parameter section |
| `graph.exposed.edit` | `{id, document?, graph?, identifier?, label?, description?, group?, userData?, connectable?, visibleIf?, default?, type?, editor?, min?, max?, clamp?, step?, choices?, widgetOption?, index?}` updates the declaration. Use ordered `[integer, label]` pairs for `choices`, a single `[key, value]` pair for `widgetOption` and a zero-based index for reordering. |
| `graph.exposed.reset` / `graph.exposed.delete` | `{document?, graph?, id?}` clears an override. Omitting `id` resets all overrides. Delete requires `id` and removes the declaration. |
| `graph.preset.save` / `.apply` / `.delete` | `{name, document?, graph?}` stores, applies or removes a preset. Save accepts optional `ids` to store a subset of inputs. |
| `graph.preset.edit` | `{name, document?, graph?, rename?, duplicate?, index?}` renames, copies or reorders a preset. Supply the new name in `rename` or `duplicate`. |
| `graph.createFromSelection` | `{name?, ids?}`: move nodes into a sub-graph and replace them with an instance |
| `view.2d` | `{node?, port?}` picks what the 2D view shows. Display: `channel` (`rgba`\|`r`\|`g`\|`b`\|`a`), `tiled` (repeat the image across the view), `checkerboard` (behind transparent pixels, else black), `premultiplied` (colors already multiplied by alpha), `srgb` (values are sRGB encoded, the default; false shows them as linear light), `physicalSize` (proportions of the graph's physical size), `maintainZoom` (keep the zoom when the image size changes, the default; false keeps the image's size on screen), `uv` (overlay the UV layout of the 3D view's mesh), `background` (an image file stretched over the image, or null to clear it). The window reloads an explicitly supplied path and rejects an unreadable replacement before applying any settings. The headless engine stores the path without decoding it. `backgroundMix` sets the share of the background from 0 (the source alone) to 1 (the background alone), default 0.5. Information panel: `information`, `sampler` (`[x, y]` in 0..1 from the top-left corner, or null). Histogram panel: `histogram`, `histogramChannel` (`luminance`\|`red`\|`green`\|`blue`\|`rgb`\|`alpha`), `histogramBits` (8\|16\|32; 0 follows the image), `histogramSqrt`, `histogramSelection` (`[low, high]` in 0..1, or null). A rejected parameter changes nothing; the result and `session.inspect` (`view2d`) hold every setting. Pan and zoom are UI state: `ui.set {imageCamera: {zoom, center, fit}}` (`zoom` in points per image pixel, `center` the image point at the middle of the view); a field left out keeps its value. `offset` is a legacy field: a state that sets it is read with the default centre and refits once, and it is no longer written |
| `view.3d` | Every setting of the 3D view, each optional; the reply is the whole view. See [3D view settings](#3d-view-settings) |
| `view.3d.viewpoint` | `{name}`: `default`, `front`, `right`, `back`, `left`, `top` or `bottom` turns the camera to look from there, at the same distance |
| `view.3d.frame` | `{}` centers the mesh and moves the camera to where all of it is in view |
| `view.3d.resetCamera` | `{properties?}` puts the camera back where a new view has it; with `properties` also the lens, projection, background, resolution and clip planes |
| `view.3d.resetLights`, `view.3d.resetEnvironment` | `{}` the lights, or the environment, of a new view |
| `view.3d.resetMaterial` | `{common?, materialIndex?}` puts the material model back to its defaults; with `common` only the parameters several shaders share, and the shader stays. The assigned images stay. With `materialIndex` (1 onward) an added material resets its shader and values only |
| `view.3d.material.add` | `{name?}` adds a material (default name `Material`) to the scene, on no mesh part yet, and returns its `materialIndex`. A scene holds at most 7 added materials. Add, rename and assignment reject edits exceeding the 1 MiB encoded state limit. |
| `view.3d.material.remove` | `{materialIndex}` removes an added material; its mesh parts show the default material again |
| `view.3d.saveDefault` | `{}` makes the current view the one `view.3d.reset` and a new package start from. The app keeps it in its preferences |
| `view.3d.saveState`, `view.3d.loadState` | `{path}` writes version 2 JSON to a `.mcview` file. `{path, mesh?}` applies settings from version 1 or 2 and switches scenes only with `mesh`. Part assignments require the saved scene. For a custom mesh, load the original source bytes first. The saved SHA-256 must match, so legacy custom assignments without that identity are refused. Numbers are clamped to range. Invalid files leave the view unchanged. |
| `view.3d.reset` | `{}` back to the saved default view, or the built-in one |
| `view.3d.loadMesh` | `{path}` shows an OBJ, glTF or GLB mesh (scene `custom`) |
| `view.3d.useResource` | `{resource}` shows a 3D resource of the package (OBJ, glTF, GLB) like `view.3d.loadMesh`; double-clicking it in the Explorer does the same |
| `view.3d.exportLayers` | `{path, replaceMaterials?}` writes the displayed mesh including displacement to OBJ. Each part uses its displayed material name or its original group name when unassigned. The MTL uses matte definitions without baking shaders or graph textures. The command returns the library path in `materials` and the source part count in `parts`. Overlapping ranges use the first matching part at each triangle start. Gaps use the default material. The picker selects a numbered companion if needed. A command requires `replaceMaterials: true` to replace the same-stem library. Both files are staged. If OBJ publication fails, the command rolls back the library and reports any rollback error. The two renames cannot be atomic across a process interruption. |
| `view.3d.createResource` | `{name?}` stores the mesh the 3D view shows, displacement included, as an OBJ resource in `Resources` (one undo step). The app supplies the displayed mesh; the menu entry is Scene > Create 3D Resource From Current Scene... |
| `library.list` | `{filter?, category?}`: every node with ports and parameters |
| `library.tree` | `{filter?, category? (Top or Top/Sub), canvas? (material\|function\|pattern\|view3d)}`: the Library panel's category tree and its entries. The category "FxMap nodes" is now "FX-Map nodes"; the old spelling is still accepted. Each entry has `id`, `label`, `category`, `type` (`node`, `comment`, `frame`, `pin`, `instance`, `operation`, `functionInstance`, `pattern`, `imageResource`, `bitmap`, `environment`), the `canvas` that takes it (`any` for shared graph items), `missing` when MaterialCraft lacks the library package it needs, and `warning` when it can be added but is incomplete |
| `library.add` | `{entry, at?, snapToGrid?, function?: FunctionGraphTarget, pattern?: owner node id}`: assign an environment to the 3D view or add a `library.tree` entry to the open graph (function entries to a Function canvas; FX-Map nodes use `graph.pattern.edit`). Entries with `missing` refuse with the reason |
| `library.reload` | `{}`: read the SBS library folder again |
| `graph.cook` | `{full?, graph?: index}` cooks now and returns per-node timings, execution backend and errors. Another material graph of the package cooks at full size into the cache. |

`session.inspect.previewWork` reports the last instrumented cook of the active graph, including
nested instances. `gpuOperations` counts submitted operations by definition. `hostImageOperations`
counts fresh host image results where the node had no GPU execution, including host bridges.
Cache hits, disabled nodes, instance wrappers and device aliases add no host operation. The
counters can be empty when instrumentation is inactive. The completed snapshot of `dispatches`,
`inputUploadBytes` and `readbackBytes` stays unchanged when display or inspection later reads
a result. For a resident Value Processor result, the first cook consumer that collects its
readback flag accounts for the transfer once. This can include a display read from an earlier
cook when the editor reuses the result.

`session.inspect.previewDeviceImages` counts the distinct GPU image planes in the published
editor and material graph outputs (`planes`) and their storage size (`bytes`). Shared planes count
once. This includes compact GPU thumbnails and excludes temporary buffers, viewport textures,
allocator overhead and other processes.

For the active native editor graph, `cachePlanes` and `cacheBytes` describe the optional
full-resolution subset. `cacheBudgetBytes` is its retention limit. `cacheAdmissionBytes`
limits new optional storage. `cacheMissingSamples` counts retirement decisions without
a current VRAM reading during this cook. Previously charged, unchanged planes can
survive missing readings even when admission is zero. Required material
outputs and selected images can remain resident at zero allowance. These counters
exclude separate renderer upload and scratch reuse. To constrain the graph cache,
set `MATERIALCRAFT_GPU_CACHE_MIB` to a non-negative integer before launching the
native GPU editor in either automatic or forced mode. Zero disables optional full-image retention. The setting can only
lower the dynamic allowance. See [GPU cache policy](optimization/gpu-preview-history.md).

In the native GPU editor, `node.cooked.thumbnailOnly` indicates that the first output keeps a
small image for the node card. Its `size` and `kind` still describe the full output. Selecting
the node for display recovers the full image on the cook worker. Inspection can take extra time
because `mean` is calculated from full pixels, which can require recomputing discarded intermediates.
A `cache` result can mean that an unchanged card was reused without needing its full image.

`graph.cook` reports each node’s `backend` directly. In `session.inspect`, read `node.cooked.backend` when `cooked` is present. It can be null for an inactive or unevaluated graph. The reported routes are `cpu`, `gpu` and `cache`.
The editor status bar shows that route for the selected node. While an updated result is pending,
the selection reads “Awaiting result”. The graph progress shows completed GPU operations,
including work in nested graphs. The last compute readout shows the graph total after completion.
Native GPU compute supports pure Pixel Processor programs that produce normalized color or
grayscale images and full-precision (F32) grayscale images. They can sample normalized images
and call other functions with wired inputs. Examples include 3D Perlin Noise, 3D Perlin Noise
Fractal, 3D Ridged Noise Fractal, 3D Simplex Noise, 3D Worley Noise and 3D Linear Gradient.
Check `gpuOperations.pixel_processor` in `graph.cook` for work inside graph instances.
Programs with state changes, unsupported arithmetic or calls that exceed the shader limits
continue through the CPU evaluator.
Eligible FX-Maps rasterize grayscale and color procedural or image stamps on the native GPU,
including additive and alpha blending, nearest/bilinear/automatic image filtering and normalized
or floating point outputs. Connected same-device backgrounds and image stamps stay resident;
input resizing and mip levels are computed on the device. Large ordered stamp streams retain
their full precision accumulator between device batches and apply output precision only at the end.
GPU traversal handles deep quadrant trees, switches, repetitions, scoped assignments, nested
function calls and loops. Parameters can sample resident images. The traversal stack and local
values persist across dispatches. The host uses compact visit records to preserve compositing
order and build tile lists. A single constant stamp needs only rasterization.
With GPU filters enabled and `MATERIALCRAFT_COMPUTE=gpu`, the native evaluator reports an FX-Map
error if the program cannot compile, exceeds the work budget or cannot execute on the device.
In this mode, resident images release their CPU retry closures so a final output cannot keep
all upstream GPU buffers alive. A failed download returns no image. A local readback deadline
leaves the shared device available for subsequent cooks unless the driver reports a fault.
Automatic mode retains a deferred CPU recovery path for unavailable devices and unsupported
jobs. The recovery path shares lazy host results and uses weak references to upstream device
planes so the last GPU reader can release them. Explicit CPU mode remains available for
reference comparisons.
The `gpuOperations` object in `graph.cook` counts completed GPU evaluations by node definition
across the entire traversal, including nested graph instances. An unchanged cook can return an empty object.
The `gpuDispatches` count includes each completed kernel in a multi-pass filter and counts a resident group once per kernel.
The `gpuTransfers` object totals `inputUploadBytes`, `reusedInputBytes`, `deviceCopyBytes` and `readbackBytes`
for those evaluations. A shared input already on the device counts once per operation that consumes it.
`deviceCopyBytes` counts copies between device buffers. Blur reads its input and its first axis in place
and reports zero, except on an adapter with fewer than five storage buffers per shader stage.
Native normalized filters can share device images between nodes and across graph instances.
For power-of-two grids, Blend can resize color, grayscale and mask inputs. Warp and Directional
Warp sample source and displacement grids independently. A larger displacement grid keeps
its own texel spacing. Levels can use a resized input. Tiled nearest and bilinear transforms
can sample diagonal or axis-swapping matrices. Grayscale Blur also handles positive subpixel
radii. Emboss can combine same-size grayscale height with a grayscale or color image.
The graph input cache checks the upstream key and image properties before requesting pixels.
Supported Uniform nodes can create a device image directly. The shader stores the
node's integer output precision before the next stage samples it. A CPU consumer requests a full
readback. Native node thumbnails use a separate small device readback. A device operation with a
deferred result records its dispatch and uploads immediately. The cook counts the readback when the
evaluator first requests the host image.
`outputs_export` reports `gpuOperations` and `gpuDispatches` for the full-resolution cook that supplied its written maps.
A completed device filter includes a `gpu` object with its adapter, dispatch count, input upload
and readback bytes, and the number of sampling-window uploads. `setupMs` counts synchronous device
setup for that node. In automatic mode the first eligible warp uses the CPU. A subsequent eligible cook opens the device on its cook worker. `encodeMs` runs through host preparation, and `submitToHostMs`
ends when the stored pixels are available on the host. Set `MATERIALCRAFT_COMPUTE_TIMESTAMPS=1`
before launch to collect `devicePassMs` on adapters supporting timestamp queries. Other routes
return `gpu: null`. A graph instance reports its own host orchestration. Cook its source graph
to inspect the child nodes individually. A node's existing `error` field reports evaluation failures.

In the desktop window, `ui.inspect` reports the displayed 3D frame's `render3dBackend`
(`gpu`, `cpu`, or `none`), its render time in `render3dMs`, `render3dFrames`,
`render3dGpuFrames` and whether a frame, a relief mesh, or a new scene or
environment lighting is still in flight (`render3dBusy`).
These fields describe the live view without downloading its pixels.

## Node library

The library loads once per process from `assets/sbs`, `MATERIALCRAFT_SBS_DIR` or the embedded
packages. Each project can supply its own version of a linked package. Keep the `.sbs`
extension in `sbs://` links even when the file on disk is a `.mcraft` project.

For a package reference such as `sbs://crystal_1.sbs`, MaterialCraft tries these files in order.

1. `crystal_1.mcraft` beside the referring `.mcraft` or `.sbs` file
2. `crystal_1.sbs` in that same directory
3. `assets/sbs/crystal_1.mcraft` in the configured library
4. `assets/sbs/crystal_1.sbs` in the configured library

Local lookup uses the filename. Library lookup keeps any subdirectories in the alias.
Opening a file through automation restricts local reads to the authorized workspace.
If a file exists but cannot be parsed, MaterialCraft reports the failure. Saving preserves
the alias so the same lookup applies when the project moves.

Function graphs are listed under Functions using recognized Tags, then
Category or package-path fallbacks (`Functions/colorValues` → Color, `Functions/easings` → Easings).
Other graphs use the category in their attributes. A package whose graphs group nodes in titled frames lays the library
out instead: a frame titled `Top - Sub` (or `Top`) is a Library category, and every node inside it
becomes an entry there, `missing` until its package is in the folder. Function frames name only the
sub-category. The older category name "SDF functions" reads as MCF functions.

## Linked packages

Opening an SBS file or creating a package retains the other open packages. `session.inspect`
includes `documents` with each package's document id, path, active state, modified state and graphs.
Package writes (`file.save`, `file.saveAs`, `file.saveCopyAs` and `package.save`) refuse library
aliases and destinations inside MaterialCraft's own `assets/` directories. Save edits to a path
outside those folders. `file.saveAll` lists modified bundled packages in `withoutFile`.

Explorer graph drags use that document id and graph name with `graph.instance.add`.

A single click on an Explorer graph inspects its properties without changing the open canvas.
Attributes show the identifier, the descriptive texts and an **Include in Library scans** checkbox
for every graph. Material graphs also show their Type. Clearing the checkbox sets `hideInLibrary`
to true. This hides the graph from automatic Library scans. An explicit placement in a Library
layout takes precedence and keeps the graph listed in the category chosen by the layout.
`graph.properties`, `graph.attributes`, and `graph.rename` accept optional `document` and `graph`
targets, including graphs in inactive packages. Attribute edits use `label`, `description`,
`category`, `author`, `authorUrl`, `tags`, `group`, `userData`, `hideInLibrary` (true or false), and `type`; the identifier uses
`graph.rename` with `name`. Labels are display text, while identifiers remain the SBS reference
names. Graph metadata is saved in native SBS attributes for both material and function graphs.
`type` is one of the ids in `GRAPH_TYPES` (`""` none, `material`, `decal_material`,
`atlas_material`, `light`, `light_texture`, `filter`, `mesh_based_generator`, `texture_generator`). It labels
the graph and changes no inputs, outputs or nodes; SBS stores it as `<graphtype>`, and a graph without a type
writes no line. Other ids read from a file are kept and shown as they are. A function graph has no graph type: `type` on one is refused.
Edits belong to the target package's undo history. Size, format, and seed commands accept the same
optional targets.

`graph.attributes` accepts a `materialModel` shader ID on a material graph.
`graph.properties` reports `identityWarnings` and the available `materialModels`.
Each model lists its image `channels` and scalar `valueUsages`. The default 3D material
follows the model of the graph being previewed. When a `metallicRoughness` graph has
a connected anisotropy, sheen, coat
or scattering weight, the automatic preview uses `openPbr` to show those layers.
This leaves the graph's saved `materialModel` unchanged. The 3D shader control and
`session.inspect.effectiveShader` report the preview choice. Other declared models
keep their own shader. Choosing a shader explicitly with `view.3d` disables automatic selection until
`view.3d {"followGraphModel":true}` or a full reset of the default material.
An empty ID uses the view shader. Unknown IDs read from a file are preserved
and reported, with the view shader used for display.

For either graph kind, `icon` takes the name of a bitmap or vector image in the
same package. Empty text restores the default icon. `template` accepts partial
updates to `enabled`, `category` and `description`. These fields are independent
of library metadata. For example, `graph.attributes {"template":{"enabled":true,"category":"Stone"}}`
makes the graph available in New while the package is open. The copy receives
its own identifier, helper graphs, functions and image resources. It starts
unlisted. Missing dependencies fail creation before the destination changes.
Material model, icon and template settings are MaterialCraft extensions saved
with the graph in both SBS and MaterialCraft archives.

`graph.properties` reports the package, graph path, interface nodes, exposed declarations,
overrides, presets, preview bindings and base settings. On a standalone function inspect
`result` for its declared and resolved type, output node and any type error.
`graph.attributes` also accepts ordered `metadata` entries in the same format as
`graph.node.port_settings`. Referenced resources travel with reachable graphs in portable
materials. With `allowPublication: false`, a material graph remains usable by other graphs
but cannot be the root of a portable publication. This setting is independent of Library visibility.

`graph.properties` includes every port declaration and its current `ports[].visible` flag.
A port's `visibleIf` expression can refer to an exposed input or a value input,
for example `input.enabled && input.mode == 2`. Preview uses the graph's current
overrides and defaults. An instance also uses its own arguments, including values
from functions, bindings and connected inputs. An empty expression, a missing input,
an unavailable value or an invalid expression leaves the port visible.
A false condition hides the preview row, the 2D output menu entry and the unused
instance socket. A pinned preview stays pinned. Connected sockets stay available
for disconnection. The Inputs and Outputs sections still
show every declaration for editing. Visibility changes leave wiring and cooking intact.

Before renaming or deleting an exposed input, update any surviving `visibleIf`
conditions that refer to it. Renaming a value input port updates references to that
port automatically, including quoted identifiers such as `input["gate"]`.

Main graphs with outputs can be instanced in other main graphs. Cross-file sources must be saved
first; the target stores a file reference and connector metadata, not a copy of the source nodes.
Unsaved source edits update open instances and mark dependent packages modified, including
transitive dependencies. Each package keeps its own undo history.

For ordinary file paths, reopening checks the saved link first. If the source is missing, MaterialCraft tries its
filename beside the referring file, including a conversion between
`.sbs` and `.mcraft`. A missing bundled file can match a unique filename inside its archive.
A graph moved to another folder can reconnect by its unique identifier. A successful save
records the recovered paths.

Older `.mcraft` files may contain a private package that has no other file on disk.
When saving one of these projects to disk, MaterialCraft extracts that package to
`resources/packages/` beside the project and records a relative link. Keep the extracted
folder with the project. Ordinary links to files and library packages need no extra copies.

A missing reference leaves the project open. Check `warnings` in the `file.open` result
or `package.warnings` in `session.inspect`. Unresolved graph instances stay disconnected
from their source, retain cached connectors and wires, and report a cook error. A save
that would need to bundle missing content still reports the missing dependency.

Function Graphs with designated outputs can be instanced in Function canvases, including Pixel
Processor, Value Processor and parameter functions. Pass `function` for embedded canvases; the
active standalone Function Graph is inferred when it is omitted. FX-Map canvases reject instances.
The source's exposed inputs become typed connectors; missing connections warn when the instance
feeds the designated output. An instance can itself be designated as the output. Function calls
retain separate variable scopes and share the evaluator's execution budget.

`graph.instance.reference {id, function?: FunctionGraphTarget}` resolves the source document, path
and graph index without changing the package. The UI's Open reference action uses this command
and retains the parent Function/processor canvas for return navigation. Double-clicking an instance
has no additional action. Ctrl+E (Command+E on Mac) follows the selected reference unless disabled
in Graph preferences. It also opens embedded Pixel Processor, Value Processor and FX-Map graphs.

Source-file watching is not implemented yet. The global Function Library reads `sbs://functions.sbs`.
References currently identify graphs by name; renaming an external source graph requires recreating
its instances. Save As creates a separate file and does not redirect references to the original.

## 3D view settings

`view.3d` takes any of the settings below and leaves the rest as they are. A number out of range
is held at the nearest limit; an unknown name (a scene, a shader, a material parameter) is an error
and changes nothing. One mesh unit is 50 scene units; a built-in mesh is 100 across, one meter.

| Group | Parameters |
|---|---|
| Scene | `scene` (`cube`, `cylinder`, `hollow_box`, `inner_box`, `plane`, `plane_hi_res`, `sphere`, `cloth`, `material_ball`, `rounded_cube`, `rounded_cylinder`, `sphere_2_tiles`, `torus`, or `custom` after `view.3d.loadMesh`) |
| Camera | `yaw`, `pitch` (degrees), `distance` (mesh radii), `target` (`[x, y, z]` in mesh radii from the center, within the pan limit preference), `focalLength` (mm on a 36 × 24 frame, 0.01 to 100), `projection` (`perspective`, `orthographic`), `background` (`studio`: the default, a gray backdrop that darkens toward the corners; `color`: one uniform color; `environment`), `backgroundColor` (linear `[r, g, b]`, for `color`), `backgroundAlpha` (0 to 1, default 1), `autoClip`, `nearClip`, `farClip` (scene units) |
| Render resolution | `rendererResolution` accepts individual edits to `viewport`, `size` (width and height, 8 to 4096), and `scale` (25, 50, 66, 100 or 200 percent). New scenes use the viewport at 100 percent. A saved resolution object without `viewport` keeps the older fixed mode. An edit omitting `viewport` keeps the current mode. Set `viewport` to false to use a fixed size, initially 1920 by 1080. The camera has independent `viewportResolution`, `renderResolution` and `renderScale` settings that take precedence while `overrideResolution` is on. A resolution of its own is shown fitted in the view, with bars around it |
| Environment | `environment` accepts the EXR filename from `library.tree` with `{"canvas":"view3d"}`. The saved IDs `studio`, `sunset`, `overcast` and `night` also work. `envEnabled` controls image-based lighting, `envRotation` rotates the panorama in degrees (0 to 360 inclusive) and `exposure` adjusts exposure in stops (-10 to 10). In the desktop app, drag an EXR from Library → 3D view → HDRI environments onto the viewport. |
| Lights | `ambient` (`{enabled?, color?, alpha?}`), `light1`, `light2` (`{enabled?, color?, alpha?, intensity?, yaw?, pitch?, distance?}`: a point light that orbits the scene's center), `shadows` (the point lights cast them; on by default), `shadowSamples` (rays toward each light per shaded point, 1..16, default 4: more give softer edges), `shadowOpacity` (how much light a shadow takes away, 0..1, default 0.75) |
| Display | `wireframe`, `backfaceCulling` (on by default), `axis` (the world axes with a scale), `grid`, `boundingBox`, `lightHelpers`, `vertexTangentSpace`, `sceneStats`, `resolution`, `fps`, `renderTime` and `showSamples` (both off by default) |
| Material model | `shader` (`openPbr`, `blinn`, `lambert`, `meshInfo`, `metallicRoughness`, `metallicRoughnessCoated`, `metallicRoughnessSss`, `specularGlossiness`, `unlit`), `technique` (`tessellation`, `parallax`: how the height output shows), `meshInfo` (`normal`, `tangent`, `binormal`, `uv`, `uvTile`, `vertexColor`, `position`) |
| Material values | `material` (`{parameter: number, [r, g, b] or bool}`) overrides a value. Use `null` to restore the graph value or the shader default. `channels` (`{parameter: bool}`) switches a parameter and its assigned image on or off. |
| UVs | `tiling`, `uvScale` (`[u, v]`), `physicalSize` (size the material by the physical size of its graph: a graph a meter wide covers a built-in mesh once) |
| Height | `displacement` (raise the mesh), `heightScaleFactor` (0 to 10, default 1, where 1 is 0.04 mesh radii), `heightScale` (stored depth in mesh radii, 0 to 0.5), `heightLevel` (0 to 1, default 0.5, the height that stays on the surface), `tessellation` (1, 2, 4 or 8, default 1, other numbers snap to the nearest factor by ratio), `normalYFlip` (DirectX normal maps; default false, OpenGL) |
| Materials | `materialIndex` (1 onward: an added material; absent: the default) makes `shader`, `material` and `channels` in the same call edit that material. With it, `materialName` renames it and `parts` (list of the mesh's material group names: OBJ `usemtl`, glTF materials, the built-in meshes' parts) gives it those parts, taking them from any other added material. Only the first 64 mesh material groups can be assigned. Assigning a later group fails without changing the view. The default material paints every part no added material has. Another `scene` removes the added materials |
| Path tracer | `pathTracer` (the GPU path tracer: while the camera rests the frame keeps adding rays, with one diffuse bounce between surfaces, until it has `pathSamples` per pixel, 1 to 4096, default 256; a moving camera shows the ray tracer, and a view without a GPU shows the CPU ray tracer), `groundReflections`, `reflectionsOpacity` (0 to 1, default 1), `reflectionsRoughness` (0 to 1, default 0): the ground plane mirrors the scene in the path tracer |
| Renderer | `samples` (rays per pixel of a resting frame, 1 to 16), `diagnosticMode` (shown in place of the lit material: `none`, `emission`, `vertexColors`, `uvs`, `geometricNormals`, `interpolatedNormals`, `shadingNormals`, `shadingTangents`, `shadingBitangents`, `primitives`; normals and tangents as 0.5 + 0.5 × direction, a color per triangle for `primitives`), `ambientOcclusion` (rays, 0 to 32), `ambientOcclusionOpacity` (how strongly occlusion darkens, 0 to 1), `sss` (allows subsurface scattering in materials with Scatter enabled), `groundPlane`, `groundLocalLights` (point lights reach the floor, enabled by default), `groundHeight` (scene units above the mesh's lowest point), `groundShadowIntensity` (0 to 1), `transparency` (see through where the alpha is below one), `alphaView` (show the alpha channel), `viewChannels` (`rgb`, `r`, `g`, `b`), `colorSpace` (`aces`, `srgb`) |

Each tessellation factor sets a budget of 125,000 triangles times the factor. The highest
setting and high quality renders allow up to 1,000,000 triangles. Older scenes set to 16
load at 8. The browser keeps its lower budget of 120,000 triangles. A source mesh already
above the budget keeps all its faces. OBJ export writes the full displayed mesh.

The camera and light color editors save alpha with the swatch. It has no effect on illumination
or the rendered image, including PNG exports. The sRGB switch changes how RGB numbers are
displayed and entered. Hex colors and screen samples always use sRGB.

The material parameters follow the public OpenPBR Surface model: `baseWeight`, `baseColor`,
`baseMetalness`, `baseDiffuseRoughness`, `specularWeight`, `specularColor`, `specularRoughness`,
`specularAnisotropy`, `specularAnisotropyAngle`, `tangent`, `coatTangent`, `specularIor`,
`transmissionWeight`, `transmissionColor`, `transmissionScatter`, `transmissionScatterAnisotropy`,
`transmissionDispersionScale`, `transmissionDispersionAbbeNumber`, `subsurfaceWeight`,
`subsurfaceColor`, `subsurfaceRadiusScale`, `coatWeight`, `coatColor`, `coatRoughness`, `coatIor`,
`coatDarkening`, `fuzzWeight`, `fuzzColor`, `fuzzRoughness`, `emissionLuminance`, `emissionColor`,
`thinFilmWeight`, `thinFilmThickness`, `thinFilmIor`, `geometryOpacity`, `geometryNormal`,
`ambientOcclusion`, `height`, `transmissionDepth`, `subsurfaceRadius`, `subsurfaceAnisotropy`,
`coatAnisotropy` and `geometryThinWalled`. The glossy shaders add `specular` and `glossiness`.
Each shader lists its material parameters. The two height options `phongTessellation`
and `phongTessellationFactor` are saved for later use. Mesh subdivision currently
supports height displacement without Phong smoothing.

In the app the view's menus (Scene, Materials, Lights, Camera, Environment, Display, Renderer) and
its tool strip run these commands, and Edit properties shows the material, the lights, the camera,
the environment or the renderer in the Properties panel. Drag in the view to orbit. Middle drag or
Ctrl+right drag (Command+right drag on Mac) pans. The wheel and Alt+right drag zoom.
Physical Control+Shift+right drag turns the environment. Hold Shift to move the point light selected in the scene browser
(Point Light 1 by default) with the left or right button, or Shift+click a mesh to select it. V toggles mesh selection
on click. The active camera or light still handles drags. F frames the mesh,
R resets position, and Shift+R resets the selected camera or light. Alt+S saves the render
and Alt+C copies it. See the [platform shortcut guide](keyboard-shortcuts.md).

## 3D material assignment

`view.3d.outputs {graph?, reset?}` applies a material graph's image outputs by their usage.
`graph` accepts an index or name and defaults to the open graph. Ordinary application preserves
unmatched channel assignments; `reset: true` clears them while preserving the scene, camera and lighting.
Outputs with unsupported usages or scalar/vector results cannot supply material textures.
Automatic preview considers all usages in declaration order. The first supported image
for each channel wins. Packed outputs accept component masks `R`, `G`, `B`, `A`, `RG`, `RGB`
or `RGBA`. An empty mask uses the full image. Single components supply grayscale, `RG`
fills blue with zero, and `RG` and `RGB` supply opaque alpha. These operations affect only
the 3D preview. The original graph pixels remain available in 2D.

`view.3d.assign {graph?, node?, port?, channel, reset?}` assigns an individual image to `baseColor`,
`normal`, `roughness`, `metallic`, `height`, `ambientOcclusion`, `emissive`, `opacity`,
`scattering` or `scatteringColor`. The following additional inputs are available in both automatic and explicit assignment.

| Model or layer | Usage IDs |
| --- | --- |
| Specular Glossiness and Blinn | `specular`, `glossiness` |
| Metallic shaders | `specularLevel`, `specularWeight`, `specularEdgeColor` |
| OpenPBR specular | `specularColor`, `anisotropyLevel`, `anisotropyAngle` (turns), `tangent`, `IOR` |
| OpenPBR and subsurface | `scatteringDistance`, `scatteringDistanceScale` |
| OpenPBR transmission | `transmissive`, `transmissionColor`, `absorptionColor`, `absorptionDistance` |
| OpenPBR scatter and dispersion | `transmissionScatter`, `transmissionScatterAnisotropy`, `transmissionDispersionScale`, `transmissionDispersionAbbeNumber` |
| OpenPBR base and thin film | `baseWeight`, `diffuseRoughness`, `thinFilm`, `thinFilmThickness`, `thinFilmIOR` |
| OpenPBR and coated | `coatOpacity`, `coatColor`, `coatRoughness`, `coatSpecularLevel`, `coatNormal`, `coatIOR` |
| OpenPBR coat and fuzz | `coatAnisotropy`, `coatTangent`, `sheenOpacity`, `sheenColor`, `sheenRoughness` |

The `tangent` and `coatTangent` RGB maps orient the specular and coat highlights independently.
Red and green encode the planar direction as `0.5 + 0.5 × (cos θ, sin θ)`. Blue is unused.
For example, `[1, 0.5, 0.5]` follows the mesh tangent and `[0.5, 1, 0.5]` turns it a quarter turn.
The specular rotation in turns adds to the main tangent direction. A centered, disabled or
absent map uses the mesh direction by default. At zero anisotropy, orientation has no effect.

The preview accepts separate maps for `specularLevel` and `specularWeight`. The Specular
Weight switch controls both. A level of 0.5 preserves dielectric reflectance (4% at
normal incidence with the default IOR). Changing the level leaves metals unchanged.
A weight of 1 preserves the specular response of both dielectrics and metals.

The preview resolves equivalent usages such as `diffuse` to `baseColor` and
`subsurfaceWeight` or `translucency` to `scattering` while preserving
the authored names. When several usages target one channel, the first supported image
and component mask win unless an explicit assignment overrides them.

Transmission and absorption colors both tint transmitted light.
The preview receives linear RGB and raw vector data from the cook. Scalar inputs use the
selected component or luminance of an RGB image. Export color encoding leaves the preview
unchanged. A normal or RGB radius scale uses its raw components. Generic masks and user
channels remain available for export without acquiring an automatic rendering role.

The automatic material graph can also supply connected values to each shader that supports
the corresponding parameter. The first successfully cooked value of the right type wins.
Each material keeps its own parameter overrides and channel switches. A texture assigned
to the same parameter takes precedence over the scalar. Previewing a graph leaves saved
view settings unchanged. `session.inspect` reports these connected numeric and boolean
results by parameter ID in `material3d.graphValues`, before the preview limits them to
the control range or applies manual overrides. `view3d.material` holds the saved overrides.

| Output usage | 3D parameter |
| --- | --- |
| `IOR` or `specularIOR` | `specularIor` |
| `absorptionDistance` or `transmissionDepth` | `transmissionDepth` |
| `transmissionScatterAnisotropy` | `transmissionScatterAnisotropy` |
| `transmissionDispersionScale` | `transmissionDispersionScale` |
| `transmissionDispersionAbbeNumber` | `transmissionDispersionAbbeNumber` |
| `scatteringDistance` or `subsurfaceRadius` | `subsurfaceRadius` |
| `subsurfaceScatterAnisotropy` or `subsurfaceAnisotropy` | `subsurfaceAnisotropy` |
| `scatter` (boolean) | `scatter` |
| `scatteringRedShift` | `scatteringRedShift` |
| `coatIOR` | `coatIor` |
| `coatDarkening` | `coatDarkening` |
| `emissionLuminance` | `emissionLuminance` |
| `thinFilmIOR` | `thinFilmIor` |
| `thinWalled` or `geometryThinWalled` (boolean) | `geometryThinWalled` |
| `opacityThreshold` | `opacityThreshold` |

The SSS starter connects `scatter` and `scatteringRedShift` with initial values of
`true` and `0.4`. OpenPBR and Metallic Roughness - SSS accept these controls. A material
without a red shift output starts at zero. The renderer setting `sss: false` turns
scattering off across all slots, including those with `scatter: true`. The individual
material switch, its graph value and the red shift are retained when SSS is off.
Increasing red shift attenuates blue and green in the scattered backlight, leaving
red unchanged. At zero, the backlight keeps its original tint.

OpenPBR and Metallic Roughness also accept `opacityThreshold` from a connected scalar
output. The default zero preserves continuous opacity. A positive threshold makes
samples below it transparent and samples at or above it opaque. The opacity map
takes precedence over base color alpha. The Alpha view shows the resulting mask.

Use `view.3d.outputs` with `reset: true` to replace the automatic graph and its scalar
values. Applying just the matching images keeps the existing automatic graph. Luminance
always follows the graph that supplies the emissive image. The 3D view and starter preview
scale the emissive color by that value. Zero turns off the glow. A missing or disconnected
luminance output leaves the image at its own brightness unless the view overrides it.
An explicit `view.3d` setting such as `{"material":{"emissionLuminance":0}}` survives a
save and reload. Set the parameter to `null` to use the graph value again. In material
Properties or an individual input inspector, **Use graph value** clears the override
on that material only. The controls follow the pinned graph whenever the view is pinned.

Both renderers approximate subsurface backlighting from radius and anisotropy. For transmission
they use a one-unit slab with [OpenPBR Surface](https://academysoftwarefoundation.github.io/OpenPBR/)
absorption and scattering coefficients. A positive depth enables RGB single scattering.
Black scatter leaves only absorption. Anisotropy ranges from backward scattering (−1) through
isotropic scattering (0) to forward scattering (1). Zero depth uses the tint directly.

With environment lighting enabled, positive dispersion scale splits the refracted sky into
red, green and blue samples. A higher Abbe number or a rougher surface reduces the visible
spread. Scale zero disables dispersion. Thin walls skip both volume scattering and dispersion.
Other objects behind the surface remain visible along the original viewing direction.

A desktop frame using more than four RGB or six scalar textures falls back to the CPU
with all maps intact. The renderer panel and `ui.inspect.view3d.materialMapLimit`
report this limit.


The node defaults to the selection only in the open graph. The port accepts an identifier or index;
terminal Output nodes use `output` or index 0. Assignments refer to their source graph and named port,
update when that source changes, and remain active while editing a Function Graph.
`view.3d.unassign {channel}` removes a single override and reveals any automatic source.
`view.3d.clear {}` removes assignments without resetting the scene.

Opening a material graph automatically previews its output usages. Selecting or previewing a node
in 2D does not reassign the 3D material. Dragging a graph from Explorer onto the 3D view applies its outputs without opening the graph.
Canvas and Explorer context menus use the same assignment
commands; the 3D view's material properties mark each parameter a graph output feeds. A Height-only output affects height
sampling, not Base Color; assign that image to `baseColor` to inspect its grayscale pattern on the mesh.

`session.inspect.material3d` reports assignments and resolved channels, including source graph/node/port,
whether the assignment is automatic, its usage and mask, image dimensions and mean values.
The cook prepares packed channels for the active and pinned materials. Extracted
images share the cache budget. If readback fails or a plane exceeds the budget,
`material3d.channels[].error` explains why the preview lacks that channel. The original
output remains available in the 2D view.
Each channel reports the destination `parameter`, whether it is `scalar` and the
`enabledSlots` whose shader and switches allow that input. Slot zero is the default material.
The session’s `effectiveShader` and `material3d.storedOnly` fields identify the default model and settings without a rendering effect.
All material slots share assignments, UV scaling, normal convention, height settings and
mesh diagnostics. Each slot keeps its own shader, channel switches and literal values.
View state files exclude graph assignments, mesh bytes and inspector selections.
`view.3d.loadState` reports a `warnings` array when unavailable resources or out-of-range
settings required adjustments. Assignment commands leave the package and document undo history
unchanged. Document undo restores the associated source references; replacing a package clears them.

## Function graphs

Home offers common choices and opens the full catalog with **Browse all templates**. New offers a card grid and compact list. Filtering out the selected choice disables Create until a visible entry is selected. The size link restores the selected template's aspect. Cancel discards changes to the form. Open packages with identical names remain distinct by document ID.

An `unwiredOutputs` starter declares its interface without an implicit connection. The mesh mask starter supplies grouped controls to wire into a custom effect. Connect outputs before publishing. The measurement starters process supplied maps. The lighting starter produces an exportable floating-point image. The 3D view assigns supported image channels and connected scalar values automatically. Additional surface roles remain available to graph callers and export.

The two scan starters generate eight images of a synthetic surface under directional lights.
Each group of four images estimates the slope along one axis. Use `graph.node.param` to adjust
the capture's `pigment` or `frequency`, or set `contrast` on either combiner independently.
The scanner recovers surface color and a normal map. A separate graph estimates local height
from the normal map. The examples do not calibrate photographs.

In these starters, the third component of `physicalSize` controls relief and surface finish.
At zero depth the surface has shallow relief with roughness 0.25 or glossiness 0.75.
For example, `graph.context {"physicalSize":[1,1,0.8]}` deepens the relief, reducing roughness
or increasing glossiness. The starter functions limit this response to the depth range 0–1.

A built-in starter creates one editable root graph. Reusable helpers are linked through
`sbs://`. Saving a `.mcraft` or `.sbs` keeps those links. When moving a project that
uses local overrides, take the adjacent packages with it. Publishing an `.mcmat` writes
each reachable helper graph once in `source.sbs` and points every instance to its local
definition. The material can then be used without the source projects or library.

`file.new {"kind": "function", "name": "Calculation"}` creates a standalone Function Graph.
Omit `kind`, or use `"material"`, for a Graph. `graph.function.set {"function": {...}}` replaces
the active standalone function through one validated, undoable command.
Both `graph.function.set` and `graph.function.edit` accept an optional `target`: `{"kind":"graph"}`
(the default), `{"kind":"parameter","node":12,"parameter":"function"}`,
`{"kind":"dynamic","node":12,"parameter":"opacity"}`,
`{"kind":"base","node":12,"parameter":"outputsize"}`,
`{"kind":"graphBase","parameter":"randomseed"}`, or
`{"kind":"pattern","owner":12,"node":3,"parameter":"patternrotation"}`.

Use `graph.baseFunction` to attach or remove a driver on a material graph. In Properties,
the function button beside Random seed or Output size starts from the stored value or opens
the existing canvas. The `graphBase` target takes `randomseed` (Integer) or `outputsize`
(Integer2) without a node ID. Both function commands accept `document` and `graph` for the
owner. A replacement or explicit output choice must have the expected type. Incremental
edits can leave the function incomplete. The canvas and `session.inspect` report warnings.

Base function identifiers are `outputsize` (Integer2), `pixelsize` (Float2), and `format`,
`pixelratio`, `tiling`, `randomseed` (Integer). Their inheritance is independent of the driver.
Node edits can name an open `document` and `graph` with an explicit node `id`.
Function evaluation requires an active graph. A background driver can be inspected,
replaced or removed while the stored fallback remains available.

MaterialCraft saves two optional controls in its native project data. On `blend`,
`crop_shape` is text. Empty text or `rectangle` uses the `crop` rectangle, `disabled`
keeps those bounds dormant, and `ellipse` uses the inscribed ellipse. Other shape
names report a cook error. On `gradient_map`, `smoothness` ranges from zero to one
in smooth mode, from a linear ramp to full smoothing with per-segment midpoint bias.
Linear interpolation leaves both the strength and midpoints untouched. These controls
use the MaterialCraft extensions `mccropshape` and `mcsmoothness` in package XML.

`graph.node.base {id, param, inheritance}` changes inheritance while keeping its function;
add `value` to replace the function with a literal. Output size uses log2 dimensions in absolute
mode and log2 offsets in relative modes. Its relative-mode function reads the inherited nominal
`$size` and `$sizelog2`. Instances pass their resolved size to their child graph.
Exposing or binding a parameter creates an editable, typed Get-node function. Literal edits and
reset remove the old driver. Native parameters and instance inputs require their declared output
type; color parameters use Float4 and enum parameters use Integer. Invalid functions remain editable
and cook with a diagnostic. `session.inspect` includes evaluated `base`, `baseValues` and `parameters`
in each node's `cooked` result; `parameters` contains scalar and vector values, while authoring
graphs and curves remain in `params`. `baseValues` is populated for nodes with base functions.

`graph.function.edit` accepts `edit: {action: add|move|connect|value|output, ...}`.
Explicit output selection rejects a type incompatible with the target parameter. Existing
functions with mismatched output types remain editable and report the mismatch in
`graph.functionWarnings`; this includes a Pixel Processor whose color mode has changed.
For example, `{"edit":{"action":"add","operation":"mul","at":[256,0],"snap":true}}`
creates and returns a node ID using the same defaults as library and context-menu insertion.
Adding an operation leaves the function's output unchanged. Use
`{"edit":{"action":"output","id":12}}` to designate its single output node; deleting that
node clears the designation. These edits support undo for every Function target.
Dot nodes cannot be designated as outputs, including through commands.
`session.inspect` reports incomplete functions in `graph.functionWarnings`, with a `target` and
`messages` for each affected function. It warns when no output is defined or no input path from
the output reaches a value source such as a constant or variable input. One such path is enough;
ordinary unused nodes and other unconnected pins do not warn. A constant output needs no input connection.
Samplers in embedded functions also report missing image inputs, even outside the output branch.
Image slots exclude value inputs and the FX-Map background. Standalone functions get their images from the caller.
Warnings do not prevent editing or saving, including inside Pixel Processor and Value Processor nodes.
`graph.function.node.info {id, target?}` returns a `text` field with the node's operation, values,
connections and output designation. The node context menu copies this text to the system clipboard;
the document, undo history and node clipboard remain unchanged.
`graph.wire.swap {function?, pattern?, wires: [{to, toPort}, {to, toPort}]}` exchanges the
sources feeding any two selected links across all graph canvases. For functions, pass a
`FunctionGraphTarget` in `function` and a zero-based input index string in `toPort`. For FX-Map,
pass the owner node ID in `pattern`; `to` is the internal parent and `toPort` its child port
(`output0`, `output1`, or `output` for a Dot). The command preserves other connections, rejects
cycles atomically and supports undo. `graph.wire.delete` uses the same target and wire addresses.
Click a link and Shift-click another, then use **Swap links** or **X**. The menu action appears
only when exactly two links from different output pins are selected, independently of node selection.
Two links from the same output pin are rejected without changing the document or undo history.
Main-graph swaps also apply the normal input type checks to both replacement connections.
Equal values from different output pins remain eligible. `ui.inspect` exposes
embedded selections as `subgraph.selectedWires`.
`graph.pattern.edit` accepts the FX-Map owner `id` and
`edit: {action: add|move|connect|disconnect|root|value, ...}`.
A pattern `add` can connect the new node in the same undo step. Pass
`connect: {direction: "output", node, slot}` to attach it to an existing parent's child slot, or
`connect: {direction: "input", node}` to put the existing child in the new node's first slot.
Use `command.list` for command descriptions and the serialized `FunctionEdit`/`PatternEdit` types
in `crates/engine/src/` for the action fields. Value edits are individual undo steps by default;
`merge: true` groups repeated updates to the same target and value until `edit.finish` or another
edit ends the group. Idle UI frames preserve explicitly requested automation groups.

`ui.menu.invoke` sends selection actions to the focused editor, including embedded Function
windows. `ui.inspect.subgraph.target` identifies that Function target; its canvas rectangles and
ports correspond to the same editor. Raw `command.run` calls retain their explicit command targets.

Delete removes the selected nodes and links together in one undo step in the material, Function and FX-Map editors. For automation, `edit.delete` accepts `ids` and `wires` together. Each wire identifies its destination with `to` and `toPort`. `graph.wire.delete` deletes only the named links.

Selection and clipboard commands (`graph.select`, `edit.selectAll`, `edit.copy`, `edit.cut`,
`edit.paste`, `edit.duplicate`, `edit.delete`, their without-link/relink variants and upstream/downstream
selection) also work without a UI. They infer the active standalone Function Graph. To address an
embedded graph, pass `function: <FunctionGraphTarget>` or `pattern: <owner node id>` and explicit
`ids` for selection-dependent operations. `edit.selectAll` returns those IDs. An optional numeric
`graph` guards against the owning graph no longer being active. `graph.align` accepts the same
Function and FX-Map targets with explicit IDs. Its `grid` mode snaps one or more nodes to
the active grid size in a single undo step, even when snapping during drags is off. With
`stack: true`, an align mode moves the nodes that would overlap once aligned apart, in their order,
by whole grid steps; nodes that do not overlap stay.

`graph.removeUnused` accepts `function` (a FunctionGraphTarget) or `pattern` (the FX-Map owner ID).
With neither, it cleans the active graph. Pass `functions: true` to also clean functions retained
by the material graph. The result counts `nodes` and `functionNodes` removed in one undo step.
A direct target without an output or root returns an error. Recursive cleanup leaves unfinished
functions alone. Duplicate IDs in an embedded graph or a dangling root refuse the edit.

`graph.find` takes `recursive: true` to match a
node by the nodes inside it too. With `fuzzy: true`, it matches names that hold the query's letters in
order or differ by one substitution or adjacent transposition. Use `type: "input"` to match all
material input variants, or pass an exact definition ID such as `input_value`.
It selects and returns the matching IDs in material and standalone
Function graphs. With a `function` or `pattern` target for an embedded graph it returns that editor's
matching IDs and preserves the parent selection. The toolbar fades nonmatching cards while typing.
Ctrl+F focuses its search field. The toolbar's fuzzy finder matches abbreviations within individual
words. Its Variables menu lists built-in names, and typing also finds variables defined in the graph.
In a Function, processor or FX-Map editor, Enter selects and frames
the next match.

Opening a graph from Explorer or with `graph.open` replaces the graph in the active tab.
The breadcrumb highlights the current editor. Selecting an ancestor keeps its descendants on
the path so you can return to them. Each caret lists the subgraphs previously visited from
that segment in this tab. Choosing a sibling changes the displayed branch.

Right-click a breadcrumb or focus it and press Shift+F10. **Open in new tab** opens a second
view at that segment. It starts with the path from the root through the chosen editor.
The original view keeps its breadcrumb history, selection and camera. Both views edit the
same graphs. Docked graph views share the Graph panel’s title row. The selected view has
Pin, Undock, Maximize and Close buttons. Each other view has a Close button. The breadcrumb
and toolbars remain directly below the title row. Pinning a graph view keeps it open as
you open other graphs. Pinning Properties holds its current inspection target. Unpinning
Properties shows the latest selection. The 2D and 3D view pins hold an image port and a
material respectively. Reloading their package releases the image, material and
node or annotation pins. A pinned graph or folder can still follow its saved path.
Views of the reloaded graph clear their local selections and embedded editors.
Switching graph views stops an active graph PNG export and restores the original camera.
The same context menu can show the root graph’s or the child owner’s properties.
**Clear breadcrumb** removes that child and its descendants from this tab’s history.
Clearing the active branch returns to its parent.

In the window, `ui.inspect` and `session.inspect` list the views in `graphTabs`. Each view
has a stable `id`, a root (`rootDocument`, `rootGraph`, `label`), and its current graph
(`document`, `graph`, `name`, `path`). The `active` flag identifies the visible view.
Two views can share a label and root. Use `ui.graph.activateTab {tab}` to select one by ID.
Use `command.run` with `graph.tab.next` or `graph.tab.previous` to cycle through the views,
or `graph.tab.close` to close the current view. To close a particular view, pass its ID in
`params.tab`. Closing a view keeps the package open. The tab command keeps the last
view open. Its title-bar Close button hides the Graph panel, which you can reopen from Windows.
Headless sessions continue to address graph tabs by document and graph.

Results include `ids` and `selected`; copy/cut also return `copied` and a typed `clip` accepted by
paste. In the app, Copy and Cut from a menu, a shortcut or `ui.menu.invoke` also put that `clip` on
the system clipboard, because the desktop sends no Paste event while it is empty; `command.run`
leaves the system clipboard alone. The session retains the most recent embedded clipboard. Cross-target paste keeps internal
links and drops external links. Standalone commands update the session selection; embedded commands
return their selection without changing the parent selection. Invalid operations preserve the
document, clipboard, selection and undo history. Creation and all function/pattern setters share
cycle, capacity, ID and position validation.

In a headless session, `command.run` can run `file.exportPsd` with
`{"path":"layers.psd","layers":[{"node":42,"name":"Base color"}]}`. Use a path relative to the
granted write root. Add `port` to choose a different output, or use a folder entry such as
`{"group":"Maps","layers":[{"node":42}]}`. The command computes the requested nodes at full size
and returns the written path and layer count.

A function has `nodes` and an optional `output` node id. Each node has `id`, native `op`,
`inputs` (source ids or null for unwired ports), optional `value`, `type_code` and `pos`. Function instances use `op: "instance"` and
`instance: {package, graph, inputs, outputs}`; resolved call bodies are runtime-only.
For example, `const_float1` supplies a scalar and `mul` multiplies its `a` and `b` inputs.
The catalog in `crates/nodes/src/function/catalog.rs` defines all native operation and port ids.
Processors and dynamic parameters use the same function representation. Graph validation and
execution use bounded iterative traversal and reject cycles.

`graph.annotation.select {"kind": "frame"|"comment"|"pin", "id": ...}` selects an annotation.
`graph.frame.edit` accepts `title`, `titleVisible`, `description`, `color` and `rect`.
`graph.frame.move {"id": ..., "by": [dx, dy], "snapToGrid": true}` moves enclosed nodes,
comments, nested frames and pins together. `graph.comment.edit` accepts `text`, `at`, `size` and `snapToGrid`.
Frame, comment and pin edit commands can also target a pinned annotation by supplying
`document`, a numeric `graph` and its `canvas` together. Use `{"kind":"graph"}` for the top
level, `{"kind":"function","target":...}` for an embedded function or
`{"kind":"pattern","owner":...}` for a map. IDs are local to that canvas.
`session.inspect` includes annotation selection and the standalone function; `ui.inspect`
includes frame, comment and pin rectangles for synthetic input.

## Portable materials (TextureCraft)

A v3 `.mcmat` publishes one root graph and its dependencies for procedural cooking. Choose **Export material… → MCMAT → Root graph** or give the graph's full SBS path to the CLI.

Publication writes the reachable graphs into `source.sbs` with local references and
stores the required assets under `resources/`. Some older materials have descriptive
metadata URLs that no longer match the packaged resources. On open, MaterialCraft
reports a warning and omits those entries without consulting external files. Missing
resources needed to cook the graph still prevent loading. New publications must
resolve their metadata links too.

The commands below assume `surfaces.sbs` has a connected material graph at `Materials/Oak`, a scalar control named `wear`, a preset named `Worn`, and an image input named `curvature`. Supply a mesh map at `mesh/curvature.exr`.

```sh
materialcraft-cli publish surfaces.sbs Oak.mcmat --graph Materials/Oak
materialcraft-cli info Oak.mcmat
materialcraft-cli cook Oak.mcmat --size 1024 --set wear=0.2
materialcraft-cli export Oak.mcmat build/oak --profile materialx --size 2048 \
  --preset Worn --set wear=0.7 --input curvature=mesh/curvature.exr
```

The ZIP contains a version marker (`material.json` with `{"version":3}`), a DEFLATE-compressed `source.sbs`, and the source assets its graphs reference under `resources/`. The sole graph at the root of the SBS document is the entry. Reachable helper graphs and functions have local paths under `Dependencies/`. Republish v1 and v2 archives from the original authoring project.

`info` reads the entry's path, dimensions, supported resolutions, typed defaults, saved values, presets, image inputs and output usages. A cook starts from the saved values, applies the named preset, then applies each explicit override. `--set` accepts numbers, booleans, JSON vectors, colors and typed values such as `{"t":"float","v":0.7}`. The size is the longer side in pixels. The graph retains its aspect ratio within the supported powers of two from 1 to 8192. Use `--size 1024x512` to choose both sides. An omitted size uses the authored dimensions. An explicit size also sets the final dimensions of outputs fed by fixed-size nodes.

TextureCraft requests `--profile maps` at its texture set's resolution and supplies mesh maps through repeated `--input identifier=path`. Common identifiers include `ambientOcclusion`, `curvature`, `thickness`, `position`, `worldNormal`, `normal`, `height`, `id`, `bentNormal`, `opacity`, `colorMap` and `worldDirection`. An image override uses the published preview binding’s color space when present. Otherwise the input’s declared usage determines the transfer, with the identifier as a fallback for untagged inputs. The JSON report lists each map's identifier, usage, filename, color space and actual dimensions.

The CLI's `--graph-path` selects a literal SBS path, including a numeric name, while `--graph` retains numeric-index shorthand.

To check a single map, look up its output identifier with `materialcraft-cli info Oak.mcmat`. For example, if the identifier is `basecolor`, export its linear values with the longer side set to 512 pixels:

```sh
materialcraft-cli export Oak.mcmat build/check --output-id basecolor --color-space basecolor=linear --size 512
```

Repeat `--output-id` to cook the selected maps and their dependencies. Without it, export includes all connected outputs. Use `--color-space ID=SPACE` once per output to override the encoding without changing the selection. Choose `srgb` to apply the sRGB curve, `linear` for linear color or `raw` for data. Other outputs keep their usage defaults. Named profiles still require linear values for EXR and the MaterialX profile requires linear data for scalar and normal inputs.

Every selected output must be connected and produce an image. Plain export and `--profile maps` also evaluate connected outputs that share a selected filename stem after sanitization. Only outputs that produce an image reserve a filename. The check ignores case and includes the extension, so `maps` can write a PNG and an EXR with the same stem. Only selected files are written.

Use a fresh directory when changing graphs, patterns, inputs, parameters, size or encoding settings. The CLI checks names within the current export and can replace files from earlier runs. For example, changing an input can switch a map from EXR to PNG and overwrite a different map that previously used that PNG name.

For a MaterialX inspection, use `--output-id` with a separate directory. The CLI, `file.export` and workspace exports refuse to replace an existing `material.mtlx` with a selection because the new document would only bind the selected textures. Omit `--output-id` to re-export the complete material.

The CLI checks again after cooking, before publishing any selected textures. If a competing writer wins after that check or the filesystem cannot publish the new document without replacement, the error lists the textures already written. A concurrent export can reference those same files. Check the published document before removing any of them.

The `materialx` profile writes `material.mtlx` with relative texture paths and an OpenPBR surface. Color textures default to sRGB PNG, data textures to linear 16-bit PNG, and out-of-range values to floating-point EXR. Both bake profiles write tangent-space Y+ normals. A directly connected Normal node supplies its evaluated convention, including through routing dots. Other normal sources default to Y+. Use `--normal-format directx` for a Y− source or `--normal-format opengl` for Y+. OpenPBR scalar and normal inputs require linear data. Height becomes signed EXR displacement in scene units using `(height - 0.5) × displacementScale`. The CLI accepts `--displacement-scale`. MaterialX texture filenames include a hash of the output name and bytes. Re-export writes the document last and keeps earlier texture versions, so a failed export leaves the previous material usable. Outputs without an OpenPBR connection are written alongside the document and listed in `unmapped`.

The named profiles choose their own file names and formats. Use `--format` and `--pattern` with plain image export. Omitting `depth` from a plain PNG export writes resolved U8 outputs at 8 bits and higher-precision outputs at 16 bits. An explicit depth applies within the chosen format's limits. `--normal-format` applies to both named profiles, and `--displacement-scale` applies to MaterialX. Profile EXR files are linear. Leave the color space automatic, or choose linear or raw explicitly.

Choose **DDS** under **Format** in Export outputs, pass `--format dds` to the CLI, or send `"format":"dds"` to `file.export` or `outputs_export` to use each output node’s **Export format** and **Mipmaps**. This works for a single graph and for batch exports. Plain export still defaults to PNG. Other file formats and named profiles keep their own encoding.

- **Default** preserves the cooked channel count and precision, including half floats. The shared **Bit depth** setting (`depth`) overrides precision for all selected outputs set to Default. A specific node format selects its own storage, so a single export can mix grayscale, RGBA and block-compressed BC1, BC2 or BC3 textures. BC2 and BC3 also offer premultiplied alpha. Float textures default to linear values.
- **Full chain** generates every level through 1 × 1. **None** writes just the original size. A count from 2 to 15 includes the original level and stops at 1 × 1 if reached sooner. Filtering happens before sRGB encoding.
- **sRGB** applies only when the DDS header can identify the chosen format as sRGB. Grayscale and 16-bit normalized RGBA retain linear samples even when the output requests sRGB.

Use `graph.node.param` to set the zero-based menu indices `export_format` (0–13) and `mipmaps` (0–15). For example, set `export_format` to 9 for BC3 and `mipmaps` to 3 for three levels. Exporting a 1024 × 512 graph then produces a DDS with 1024 × 512, 512 × 256 and 256 × 128 images. The output settings survive saving and reopening `.sbs`, `.mcraft` and published `.mcmat` materials.

| Command | Params |
|---|---|
| `file.exportMaterial` | `{path, graph?}` publishes the chosen source graph by SBS path or index. The default is the open graph. |
| `material.info` | `{graph?}` reads the full material interface. Each parameter, image input and output includes a `visible` flag. Export profile reports recompute these flags for the selected preset and value overrides. |
| `material.cook` | `{graph?, size?, preset?, values?, inputs?}` returns output dimensions and mean values. |
| `file.export` | `{dir, graph?, format?, depth?, pattern?, outputs?, colorSpaces?, profile?, size?, preset?, values?, inputs?, normalFormat?, displacementScale?}` exports images in a selected file format or with a named profile. |
| `file.sendToTextureCraft` | `{graph?}`: export into TextureCraft's library folder (`Documents/TextureCraft/library`), where its shelf lists it |
| `graph.input.bind` / `graph.input.unbind` | `{identifier, resource? \| path?, linear?}` / `{identifier}`: a preview image for an input node (a mesh map exported from TextureCraft), saved in the package |
| `file.open` | `{path}` opens a `.mcraft` project or `.sbs` XML. Also opens a `.mcmat`'s source without a save path. Returns `warnings` for unsupported content, also available in `session.inspect` as `package.warnings` |
| `file.save` / `file.saveAs` / `file.saveCopyAs` | `{path?}` / `{path}` / `{path}` save a `.mcraft` ZIP with `package.sbs` and `resources/` by default. Specify `.sbs` for XML and adjacent `resources/`. Both keep references to other packages. Save without a path keeps the current file and format. Save Copy preserves the active path and modified state. Successful saves return `{path, bytes}` and include `warnings` (strings) when the SBS contains the MaterialCraft-only built-in stroke font |
| `file.saveAll` | Native only. `{}` saves every modified package with a writable local path and returns `{saved, withoutFile, failed, warnings}`. `saved` lists paths, `withoutFile` lists packages that need `file.saveAs`, `failed` lists `{package, error}` entries, and `warnings` lists `{path, message}` entries for successfully saved packages. The original package stays active |
| `file.importBitmap` / `file.importVector` | `{path, name?, folder?}` imports a supported bitmap / SVG into Resources or a subfolder without adding a node. Unsaved imports and their original bytes participate in undo. `session.inspect` reports resource name, folder, file, byte count and missing status |
| `graph.resource.add` | `{resource, document?, at?}` places a resource from the source document on the active material graph. Cross-document drops copy the asset; resource and node creation undo together |
| `package.properties` / `package.attributes` | `{document?}` inspects the selected package. Add `name?`, `description?` or ordered `metadata?: [{type, key, value, package?}]` to edit. Metadata uses the same string and resource URL rows as graph ports. These fields belong to the project, including when it has no graphs |
| `resource.properties` / `resource.attributes` | `{document?, resource}` inspects the named resource, including available image or preview mesh details. Edit the identifier, label, description, author, author URL, tags, category, group and user data with the attributes command. Set `hideInLibrary` to false to include a library package’s bitmap or vector image in scans. Inserting it copies the image into the destination package |
| `resource.replace` | `{document?, resource, sourceResource}` copies a compatible package resource into an existing entry. The native command also accepts a local `path` in place of `sourceResource`. Confined agents import through `bitmap_import` first. Replacement validates before changing bytes and preserves the target name, folder and references |
| `explorer.move` | `{document?, resource, parent}` moves a named resource within its own package and updates local metadata URLs |
| `folder.properties` / `folder.attributes` | `{folder, document?}` reads Identifier/Description; add `identifier?` and/or `description?` to edit. Folder attributes persist as native SBS group identifiers and descriptions. The reserved root Resources identifier cannot change |
| `library.functions` | `{filter?}`: list reusable SBS functions with package URI, full graph path, typed ports and missing status |
| `library.function.add` | `{graph, package? (default: sbs://functions.sbs), function?: FunctionGraphTarget, at?, snapToGrid?}`: insert a reference into the active Function or processor canvas |

## Open-window sessions

While Edit › Preferences › AI Agents › Let AI agents use this window is on ([Setting up an MCP client](#setting-up-an-mcp-client)),
plain `mcp` (without `--headless`) sends tool calls to the open window, whose files are confined
to the agent folders (`Documents/ArtCraft/Agents/MaterialCraft`; the CLI's roots do not change them);
`agent_folders` names them. Only the person changes these settings. With the suite's `AI-MCP` flag
(not on for users) the ArtCraft Launcher's switch decides instead of Let AI agents use this window, and the
page also sets the folders and what happens while MaterialCraft is closed. In the window:

- The path tools (`package_open`, `package_save`, `bitmap_import`, `outputs_export`,
  `material_export`) take forward-slash paths relative to those folders, as without a window.
  `package_save` without a path saves the package's own file only when it is in the save folder.
- The window itself refuses host paths in `command_run` (the same rules as headless), File › Save,
  Save all and Send to TextureCraft through `ui_menu_invoke`, and `ui.set` of `recent`, `export` and
  `exportDraft` (they name files). The clicks and shortcuts an agent's `ui_input` makes are held to
  the same rules through the frame that runs its last event (File › Save by Ctrl+S, Open Recent, the
  Export window's Export). A file dialog an agent's click opens is the person's: what they pick is
  used. Nothing is written in the settings folder, even when a save folder holds it.
- `command_batch` runs its steps one by one in the window, stopping at the first error. `view_render`
  runs without a window; in the window use `view_screenshot` and `ui_screenshot`. Screenshots are downscaled to 2048 px a side, so a reply
  stays within the agent server's 8 MiB.

## MCP tools

`materialcraft-cli mcp` speaks MCP on stdin/stdout (stdout carries only protocol messages):

- **Headless** (`--headless`, [Setting up an MCP client](#setting-up-an-mcp-client)): an in-process session on the atomic
  sample, with files only below the roots (none without them).
- **Open window** (plain `mcp`, [Open-window sessions](#open-window-sessions)): tool calls go to
  the open window while agents may use it, otherwise to a session without a window over the roots;
  `--when-closed launch|headless|error` decides what happens while agents may use MaterialCraft but
  it is closed. A session that went without a window stays so until the MCP client restarts it.
- **Bridge** (deprecated, goes away in the next release; it says so on stderr): `--bridge <port>`
  forwards to a running `materialcraft --control <port>`. It takes neither `--headless` nor
  `--when-closed`.

`session_inspect`, `command_list`, `command_run`, `command_batch`, `library_list`, `graph_new`,
`node_add`, `node_connect`, `node_param`, `package_open`, `package_save`, `bitmap_import`,
`outputs_export`, `material_export`, `view_render` (headless), `agent_folders` and, in the open
window (or bridged to the app), `view_screenshot`, `ui_screenshot`, `ui_inspect` (with `agents`),
`ui_menu_invoke`, `ui_input`.

The `agents` object has `port`, `launchFlags`, `error` (a message or `null`), `mcpFlag`, and
`allowed`. It also has `starting: true` while the connection is starting and omits the field
otherwise.

`agent_folders` answers where the session opens and saves files: `{read_folder, write_folder,
confined}`, each folder a path or `null`. Bridged to the app, `package_save` without a path runs
File > Save through `ui.menu.invoke`, so it returns that call's error when a dialog or prompt
blocks it. `package_open` opens `.mcmat` files
too. `material_export` accepts `{path, graph?}` and publishes below the write root. Use
`outputs_export` to bake variations with `profile`, `size`, `preset`, `values` and `inputs`.
Image paths are relative to the read root and the destination is relative to the write root.
Workspace publication limits both the combined uncompressed assets and the final archive to 256 MiB.

While an FX-Map subgraph is open, `ui.inspect.subgraph` identifies its owner and selection. Canvas
node IDs and ports refer to that embedded graph. `ui.menu.invoke` with `ui.graph.parent` returns
to the parent canvas.

Automation command requests each form a separate undo step. Embedded graph edits may explicitly
pass `merge: true` to continue one gesture; an ordinary request ends that merge. UI slider gestures
still coalesce until release. `material_export` uses the headless write-root capability and does not
expose unrestricted engine file paths.

SBS image inputs store the package resource URL in the input bridge's `bitmapresourcepath`.
Both imported bindings and newly bound images use the resource file's color interpretation by default.
`graph.input.bind` accepts `linear: true` to keep the original levels of normal, height and other
data maps, or `linear: false` for sRGB color. MaterialCraft preserves its explicit preview
interpretations in graph options and reads bindings from older files that use those options.

### Shared graph items and classification metadata

The Library sorts previews by their displayed names. Graph items (Comment, Dot node, Frame and
Pin) are available in material, standalone Function, embedded Function and FX-Map canvases.
Dot node appears only in Graph items. To address an embedded canvas, annotation commands and
`library.add` accept `function: FunctionGraphTarget` or `pattern: owner node id`.
`graph.pin.edit {id, description?, at?, snapToGrid?}` edits a pin's description or position.
Pin and comment creation, placement through `library.add`, and position edits accept
`snapToGrid: true` to align the pin tip or comment origin to the spacing set by `graph.grid.size`.
The desktop defaults to the graph's snap preference. Headless commands default to exact coordinates.
Editing only a description or comment text preserves the position. Selecting a pin
shows its Description field; creating one focuses that field. Delete and undo apply to the
selected pin. `session.inspect` reports `annotationTarget`; `ui.inspect` also reports pin bounds.
Frames, comments and pins are saved in the owning canvas's SBS `GUIObjects` section.

Function-library conversion preserves Category and Tags, including empty values. Recognized
function tags select Library filters before category-path and package-path fallbacks; multiple
recognized tags can place the function in multiple filters. The tag `Easing` maps to the
`Functions/Easings` filter. This does not implement project-configurable Library filters.

## Command line

`materialcraft-cli` follows [RFC-0018](https://github.com/storytold/craft-contrib/blob/main/rfcs/0018-cli-conventions.md)
(command-line conventions); `materialcraft-cli --help` and `<subcommand> --help` are the reference for every flag.
Exit status: 0 success, 1 a command failed, 2 a usage error (an unknown or repeated flag, a bad value, flags that
conflict or that the subcommand doesn't use, all checked before any file is touched), and 128 plus the signal number
when a signal ends the process. Errors are `error: <message>` on stderr. `--version`/`-V` work on every subcommand,
and no arguments print the help on stderr and exit 2. The listings (`info`, `commands`, `nodes`, `cook`, `render`)
print JSON because agents read them; there is no `--json` flag to ask for it.

- **Environment.** Three variables. `MATERIALCRAFT_CONTROL_TOKEN` is the token of `mcp --bridge` when `--token` is
  not given; the flag wins, an empty or blank variable counts as unset, a variable that isn't a valid token is refused
  with exit 2 that names it (never its value), and `--help` never shows its value.
  `MATERIALCRAFT_COMPUTE` picks the cooking device of one command: `cpu` (the default for a single command), `auto`
  or `gpu` (eligible GPU filters). Batches and servers select GPU filters themselves.
  `MATERIALCRAFT_FXMAP_BUDGET` is the FX-Map budget below when `--fx-map-budget` is not given. No variable grants file access
  (roots come from `--read-root`/`--write-root`) or replaces a file. The app's own `MATERIALCRAFT_NO_PREFS` is a
  setting of the engine, not a flag fallback.
- **FX-Map budget.** A CPU cook reports which limit an FX-Map exceeded.
  `--fx-map-budget <N>` on `cook`, `export`, `render`, `run` and `batch` multiplies its limits on visits, repeated
  shapes and drawn pixels by a whole number from 1 (the default) to 256. A larger budget changes no image that already
  cooks, but one image can take minutes and require more memory for stamps and sorting.
  The desktop app, `serve` and `mcp` keep the ordinary limits.
  Prefer `MATERIALCRAFT_COMPUTE=cpu` for these patterns: `auto` can spend minutes on the GPU before it falls back to
  the CPU, and `gpu` never falls back, so the same budget can still fail there.
- **`mcp`.** Plain `mcp` uses the open MaterialCraft window while agents may use it (Edit > Preferences > AI Agents >
  Let AI agents use this window), and its files are the agent folders there. `--headless` is a session without a
  window: it needs both `--automation-read-root` and `--automation-write-root`, and it refuses to start without them
  (plain `mcp` without a window needs them too). `--when-closed launch|headless|error` decides what happens while the
  app is closed; it doesn't combine with `--headless` or `--bridge`. `--bridge <port> [--token <token>]` drives an app
  started with `--control`; it is deprecated and prints a notice on stderr.
- **Replacing files.** `run -o` onto the file it opened needs `--in-place`; `publish` and `render` never replace
  their input. The engine adds `.mcraft` unless the output name already ends in `.mcraft` or
  `.sbs`. For example, `-o package` writes `package.mcraft` and checks that path against the input.
- **Packages.** The Linux packages (deb, rpm, tar.gz) and the FreeBSD package install `materialcraft-cli`'s man pages
  and its bash, zsh and fish completions. The Nightly builds rename the CLI (`materialcraft-nightly-cli`) and ship
  none; macOS and Windows are outside RFC-0018's scope.
- **Views.** `render` is the 3D view unless `--view 2d` is given. `--node` is for the 2D view; the scene, camera,
  `--tiling`, `--hq` and `--displacement` are for the 3D view. A flag used with the other view is refused with exit 2.
- **Cook.** `cook --full` on a material (a `.mcmat` input, or one with `--size`, `--input` or `--preset`) is refused with
  exit 2 before the package is opened: a material cooks at its own size.
- **Paths.** The engine's commands take paths as JSON text, so an input or saved path that isn't valid Unicode is
  refused by name by the commands that open a package or write through the engine (`info`, `publish`, `run`, `batch`,
  `new`, `cook`, `export` and `render`'s input). `render`'s output path and `batch`'s script are used as given. This is
  an unmet rule of RFC-0018: its paths must stay usable through execution, and the JSON protocol can't carry them.
- **Not yet.** The ast-grep scan of RFC-0018 section 3 is not switched on.
