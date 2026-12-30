# Library reload, editing, preview scheduling and export

A reload kept the same 869 library entries. Editing one graph in a 16,384-node package added 116 MiB of resident memory over 80 changes, down from 2,663 MiB. Sixteen 2048² bitmap exports had identical filenames and bytes. [Reproducible CLI replay](workflow_replay.py) · [Recorded measurements](workflow-results.json)

## Library and document history

| Linux release workflow | Before this pass | After |
| --- | ---: | ---: |
| Fresh headless process ready for its first MCP call | 652 ms | 142 ms |
| `library.reload`, unchanged inputs | 682 ms | 34 ms |
| One parameter change, median | 36.9 ms | 3.6 ms |
| One parameter change, p95 | 43.8 ms | 4.1 ms |
| Undo one gesture, median | 21.6 ms | 2.4 ms |
| Additional process RSS from opening the package through the last edit | 2,663 MiB | 116 MiB |

Each executable started three fresh processes with a warm OS file cache on the same eight physical cores. Concurrent workspace tests ran on separate cores. The table gives medians across the runs or, for reload, across all nine calls. Each process opened the same generated package with eight graphs of 2,048 nodes, changed one parameter 80 times in ten gestures, and undid all ten. These timings include the MCP round trip. They measure document changes independently of rendering. The original executable and its initial CPU measurements were captured before changing shared code. Times vary with other work on the host. [Replay and fixture generator](workflow_replay.py)

Native startup parses independent library files concurrently and collects them in catalog order. Reload checks the contents of each SBS and of every sidecar the parser tried to read. The same bytes keep the parsed package, including its diagnostics. Changing a file while preserving its size, removing a sidecar, restoring one or reauthoring its graph all exercise invalidation. Unchanged asset previews keep their revisions. The native preview cache also survives process restarts. [Library loader](../../crates/engine/src/node_library/library_source.rs) · [Source and sidecar regressions](../../crates/engine/tests/it/linked_resources.rs) · [Preview reuse tests](../../crates/ui-egui/src/preview_disk_cache.test.rs)

Undo, autosave and queued work now share unchanged graphs. Editing a graph copies that graph for the writer. The editor keeps per-edit rollback and groups a gesture into one undo step. An isolated desktop autosave restored all nine graphs and 16,396 nodes after a real slider edit. The saved intensity was 56.3 and the original was 3.125. Serialization still writes a full recovery file on the background worker. Rust integrations that constructed `Graph` with a struct literal now use `Graph::new` and assign its fields. Saved packages retain their existing format. The history measurements above apply to multi-graph documents, and a large single edited graph still incurs its own copy. [Graph storage](https://github.com/storytold/craft-libs/blob/main/crates/material-document/src/graph.rs) · [Autosave submission](../../crates/ui-egui/src/autosave.rs) · [Recovery writer and readback tests](../../crates/ui-egui/src/autosave_versions.rs)

## Foreground work and idle time

The desktop cook worker now wakes the editor for new results. It coalesces progress notifications and wakes immediately on completion or on a fitted preview. An edit, document switch, suspension or cancellation invalidates pending thumbnail deliveries. The 3D panel continues to use accepted material maps. [Desktop delivery](../../crates/ui-egui/src/cook.rs) · [Cancellation regressions](../../crates/ui-egui/src/cook_cancellation.test.rs)

With the graph, thumbnails and studio open on Linux, an XTest replay selected Directional Blur and sent 12 pointer moves to its Intensity slider. Across two matched pairs the graph card became accessible in 1.81–2.24 s before and 1.63–1.87 s after. The first accessibility-tree reading without the cook status after release changed from 1.42 s to 0.34 s in one pair and from 0.83 s to 1.14 s in the other. This includes polling and reading the tree. Background work continued after that reading. Every run reached zero measured CPU use for three consecutive one-second windows. A separate 2048² replay checked the final value and every selected output pixel against a fresh full cook after 12 edits. [Recorded runs](workflow-results.json)

In the browser, the editor can return control between nodes and inside nested graph instances. An 8 ms target leaves room in a 60 Hz frame for input and drawing. A single kernel can exceed that target. The shipping browser replay created a material, saved and reopened it, exported its height PNG and opened a 1024² mixed graph. Both downloads matched the originals byte for byte. Frame timings below include import, UI work and software WebGL2 presentation. [Cooperative evaluator](../../crates/eval/src/graph_calls.rs) · [Nested output and cancellation regression](../../crates/eval/src/tests.rs)

| Nine-second browser recording | Before, two runs | After, two runs |
| --- | ---: | ---: |
| Longest gap between animation callbacks | 1,533–1,700 ms | 767–783 ms |
| Gaps longer than 100 ms | 6–8 | 8–10 |
| Animation callbacks received | 395–397 | 367–368 |

The longest interruption roughly halved in each pair. The revised build also had more shorter stalls and delivered fewer callbacks in both recordings. Startup ranged from 3.30 to 7.11 s before and 3.44 to 3.88 s after. These short software-rendered runs support a responsiveness improvement for the worst pause and leave hardware-browser frame rate open. [Browser measurements](workflow-results.json)

## Export memory and output

Native CLI and scoped MCP exports stage each completed map in its destination directory. Publication begins after all maps encode successfully and commits each file individually, with the MaterialX document last. A later encoding or staging error cleans up temporary files and preserves previous maps. The browser keeps a single plain image in its original format and appends multiple outputs to a ZIP as they finish. The final download and each individual codec buffer still occupy memory. [Native export](../../crates/engine/src/file_cmds.rs) · [Scoped writes](../../crates/automation/src/workspace.rs) · [Browser download](../../crates/ui-egui/src/web_files.rs)

The export stress case connected sixteen output names to one 2048² image so encoding and file lifetime dominate. With CPU routing, process peak RSS fell from 544 MiB to 347 MiB. All 268,437,408 bytes matched. Peak RSS includes the process, allocator, library and cooker. The difference measures the complete workflow. [Replay](workflow_replay.py)

The Bricks 001 run cooks and exports nine 16-bit PNGs at both 1024² and 2048² through the normal CLI. Comparing SHA-256 for all 18 files checks output against the frozen CPU oracle. In an intermediate build, staging files alone raised the observed whole-process peak from 8.73 to 10.91 GiB. A separate scoped MCP trace found that a full-resolution bake could recompute graph instances immediately after the preview had cooked them. A bake now starts with fresh texture sampling state and can reuse instances whose acquisition state matches. An edited procedural stamp can acquire different mip levels in the editor. A regression exercises that case against a fresh full bake. [Bake options](../../crates/engine/src/material_options.rs) · [Sampling regressions](../../crates/engine/src/session.test.rs) · [Bricks replay](brick_resize.py)

| Bricks 001 through scoped MCP, automatic compute | Before | After |
| --- | ---: | ---: |
| Export all nine maps immediately after the 1024² cook | 6.01 s | 0.64 s |
| Export all nine maps immediately after the 2048² cook | 18.34 s | 1.67 s |
| Process peak over open, both cooks, both exports and the repeat | 11.49 GiB | 8.45 GiB |
| Top-level cache hits on the final repeat | 144 / 144 | 144 / 144 |

The final 2048² MCP export held peak RSS at the preceding cook’s high-water mark. The recorded replay repeated this at 1.25 s and verified all 18 files again. The preceding cold resize itself took 16.49 s and 21.88 s in this pair. Its duration is sensitive to CPU load and concurrent branch routing. Two CLI batch comparisons took 43.17–71.51 s before and 32.84–35.80 s after, from process launch through output hashing. Peak RSS was 8.04–8.73 GiB before and 4.76–6.22 GiB after. The batch opens the document without MCP’s immediate inspection cook, so its process peak has a different starting point. Both callers matched the same 18 original PNGs. [Stage replay](workflow_replay.py) · [CPU reference hashes](brick-resize-png16.json)

## Reproduction

Use frozen before and after release executables on the same machine. The Python replay uses temporary directories. The edit and Bricks cases read `/proc`, and the bitmap case uses Linux peak RSS reporting. Both synthetic XML workloads were generated for this review. Bricks and the mixed graph use the project's own material and atomic sample. UI timings were obtained on Linux using Xvfb, AT-SPI, software Vulkan for the native window and Brave with software WebGL2 for the browser. Headless Bricks automatic compute used the local Vulkan GPU. [Backend inventory and original CPU measurements](README.md) · [Bricks fixture](../../assets/sbs/materials/pbr/bricks_001.mcraft)

```sh
export RAYON_NUM_THREADS=8 MATERIALCRAFT_NO_PREFS=1
MATERIALCRAFT_COMPUTE=cpu taskset -c 0-7 python docs/optimization/workflow_replay.py candidate edits
MATERIALCRAFT_COMPUTE=cpu taskset -c 0-7 python docs/optimization/workflow_replay.py candidate export
taskset -c 8-15 python docs/optimization/workflow_replay.py candidate bricks
taskset -c 8-15 python docs/optimization/brick_resize.py candidate "$new_directory" --reference "$cpu_reference"
```

Dedicated 2048² editor replays exercised CPU and GPU routing through edit and undo. Both selected output planes matched the CPU oracle. A separate relaunch rendered three library previews in one process and served them from disk in the next. The export tests cover an encoding collision and a late scoped write failure, with the original map preserved and the retry succeeding. [Editor routing replay](../../crates/ui-egui/src/cook.test.rs) · [Library relaunch](../../crates/ui-egui/src/preview_disk_cache.test.rs) · [Export collisions](../../crates/engine/tests/it/export_names.rs) · [Scoped retry](../../crates/automation/src/workspace.rs)

The complete `cargo test --release --locked --workspace` run passed, including the engine’s `panic_hunt`. The test build used release optimization with LTO disabled and 16 codegen units. The timed executables used the shipping release profile. Workspace Clippy with warnings denied, formatting, the architecture-layer check, the Wasm crate checks and the Trunk release build also passed. [Verification record](workflow-results.json)

## Upstream handoff

- In **craft-image-codecs**, add a writer-based encode path alongside the byte-vector API. Use the existing ZIP entry writer or a staged file as the sink. Compare codec peak memory for a single large PNG and an EXR, preserve metadata and decoded samples, and exercise a writer that fails partway. The measured 16-map result establishes the application-side baseline. [Encoding boundary](../../crates/engine/src/material_bake.rs)
- **craft-atomic** could expose a staged handle with explicit publish, replace and create-new modes, and cleanup on drop. MaterialCraft needs to defer publication until a series of maps has encoded, including the MaterialX document that references them. A capability-based destination should keep every operation relative to its granted directory. [Staged files](../../crates/formats/src/file.rs) · [Scoped export staging](../../crates/automation/src/workspace.rs)
- If another app needs parsed-package caching, **craft-sbs** could expose the file lookups made during parsing, including failed lookups. Consumers can decide when to recheck them and how much data to retain. MaterialCraft currently records these requests around the resource reader. [Source validation](../../crates/engine/src/node_library/library_source.rs)
- For **shared texture and rendering code**, profile individual browser kernels on hardware WebGL or WebGPU before defining a shared way to yield within a filter. The node-level replay covers the space between kernels. Row or tile checkpoints in the longest measured kernel would address a different source of input latency. [Browser scheduling](../../crates/eval/src/graph_execution.rs) · [Earlier GPU measurements](brick-resize.md)
