# Gaps

The current root inventory records 494 exact cases out of 546 measured roots. This is limited
to those measurements, not arbitrary settings or complete SBS compatibility. The next release
tracks [remaining root differences](https://github.com/storytold/materialcraft/issues/336),
[older linked dependencies](https://github.com/storytold/materialcraft/issues/337), and
[rendering review cases and migration of older MaterialCraft conventions](https://github.com/storytold/materialcraft/issues/338).
The latter includes possible changes to old warp angles, omitted distance/gradient modes and
pattern image selections. Keep original documents when comparing versions.

The [catalog status](node-catalog-parity.md) records implemented corrections and untested
behavior, including all 954 loaded package function bodies. The
[atomic corrections](atomic-parity-improvements.md) cover filters, channel selection and
empty Text/SVG backgrounds. Sampling, precision, processor and map gaps remain open.

> The assessment below predates the 2026-11-05 primitive rewrite. Its old library counts and
> compatibility claims are historical. See [atomic-workflow.md](atomic-workflow.md) and
> [ROADMAP.md](../ROADMAP.md) for the current scope and remaining validation.

Current integration also provides workspace-scoped `material_export`, real Height displacement
from the assigned material, explicit normal-map convention, and linear bitmap/input previews.
The native SBS and primitive-library limitations in [atomic-workflow.md](atomic-workflow.md) remain.

Reusable SBS functions now appear in the Library for Function and processor canvases. The bundled
library now retains all 171 supplied function bodies, with no empty implementation placeholders.
Full numerical equivalence and importing the converted library in the reference application remain
unverified. Redistribution rights for the retained source bodies are not established.
See [architecture.md](architecture.md) for alias resolution and conversion details.

Explorer now displays native SBS folders, including empty groups and nested resources. Its
package, folder and graph context menus follow the reference layout: creation, import, save,
export material, send to TextureCraft, copy/paste, close, compute outputs, show in folder, open
dependencies, view outputs in 3D view and export outputs. Enter, F2 and Delete act on the Explorer
selection while the pointer is over it. Linking resources, exporting with dependencies and the
dependency manager are listed but disabled until MaterialCraft has them; copy and paste have no
Explorer shortcut yet. The Explorer toolbar has Save, an Export menu, and Republish and Remove unused nodes, which are shown
disabled (MaterialCraft has no published packages to republish and no unused-node cleanup yet); the strip
under the tree has Dependencies and Information, also disabled. A bundled library package shows a lock on its
icon, a bold name (italic too while it has unsaved changes), and its menu greys Save and the Import actions.
Its Link submenu opens to disabled actions with an explanation. The dropdown of Remove unused nodes, the
actions behind the two strip buttons and the information button on package rows wait for the reference's behaviour.

The Library panel is laid out as the reference's. Its search toolbar sits over the entries, beside the category
tree: a grip, the search field, Filter by type (Compositing, Functions and Fx-Map, then MaterialCraft's own
availability filters) and the favourite star (Add to favorites / Remove from favorites) at the start, and the view
menu and Toggle icon label at the end, over the tiles' sunken well; a pane too narrow for that line gives the field a
line of its own and wraps the buttons under it. Large follows the theme's thumbnail size (68 points by default)
and stays larger than Medium (52 points, the default view). Both put names under the pictures. Small and Tiny
put names beside the pictures in columns. List Icons shows Name, Date modified and Url columns, sorted by name.
Reload library moved into the view menu. The tree keeps the reference's width (185 points until dragged), reads its
categories that open in bold and has its own toolbar: Add folder, Add a new filter (under the selected top category or
folder) and Edit item, which opens the editor strip
under both panes. The strip shows the selected row's name and project and, for a filter, one line per rule (kind,
field, comparison, value, remove, add); a filter keeps what passes every rule from the whole library. The row menu has
Add Filter, Edit, Rename and Remove (Del). Folders and filters are kept with the window state. The entries have no
tags, user data, author or dates yet, so rules on those fields compare empty text and Date modified is blank. It shows the
reference category tree (Favorites, Graph items, Atomic nodes, FX-Map
nodes, Function nodes, Texture generators, Filters, Material filters, Mesh-based generators, Spline &
Path tools, MCF functions, Functions, 3D view, PBR materials, Values). It lists what MaterialCraft
has: the atomic nodes, the function operations, the 171 bundled functions (sorted into the Functions
sub-categories) and the FX-Map nodes. The 3D view category lists the four bundled EXR panoramas
under HDRI environments. Texture generators, Filters, Material filters, Mesh-based generators,
Spline & Path tools, MCF functions, PBR materials and Values stay empty until library packages for
them are added to `assets/sbs`.

> **Last reviewed:** 2026-11-02 · **Last updated:** 2026-11-18 · **Change:** procedural MCMAT publishing and baking are available over MCP · **Target:** the professional node-based material workflow

Every known shortfall, most important first. Pick from the top.

| # | Gap | Evidence | Impact | Estimate | Parity doc |
|---:|---|---|---|---:|---|
| 1 | Node library breadth | 227 nodes vs. ~400 in the reference library | Recipes that need scan processing, more grunges, splines or SDF shapes | 30 h | parity (Node library) |
| 2 | GPU 3D view and a path tracer | The CPU renderer has tessellation, lights and shadows, but a large or finely tessellated view takes tens of milliseconds a frame; no ground plane, one material per mesh | Smooth navigation at high resolution, reference-quality renders | 12 h | parity (3D view) |
| 3 | Mesh-based generators and bakers | None | Workflows that start from a mesh | 15 h | parity (Node library) |
| 5 | Function loops and reusable functions | Functions live on one parameter or processor | Iterative effects; sharing logic between nodes | 5 h | parity (Function graphs) |
| 6 | Input visibility conditions | Visibility expressions are not implemented; instance output sizes can use parameter functions | Organizing large graphs' inputs | 4 h | parity (Graph parameters) |
| 7 | `ui.screenshot` times out on this test machine | The window-capture callback never fires here; `view.screenshot` and the offscreen snapshot test work | Agents bridged to the app see views but not the whole window | 1 h | — |
| 8 | Translations and keymap editor | English only, fixed shortcuts | Non-English users; custom shortcuts | 8 h | localization-parity |
| 9 | Minimap | No overview of a big graph | Navigating big graphs | 3 h | parity (Graph editing, UI and UX) |
| 10 | First signed release | Workflows copied, not run | Downloads | 3 h | parity (Platforms) |

## Revision history

| Date | Change | Summary |
|---|---|---|
| 2026-12-13 | minor | Graph tabs closed the multi-graph half of gap 9 |
| 2026-11-02 | minor | Portable `.mcmat` materials for TextureCraft closed gap 4; what's left is an MCP tool |
| 2026-11-02 | major | Closed the function editor, dynamic parameters, FX-Map/Text/SVG, presets and groups, browser file I/O and accessible names; re-ranked |
| 2026-11-02 | major | First list |
