# Session lifetime and desktop export

Closing the last project left the entire configured 128 MiB cook history alive. On the RTX 3070 the empty MCP process also retained a 773 MiB device allocation. The earlier workloads ended after cooking or exporting, before the final project closed. This replay follows the same process through close and reopen. It also checks concurrent reads of embedded bitmaps, a graph change while a preview is pending, and the files delivered by the desktop Export window. [Raw measurements](lifetime-samples.jsonl) · [Previous audit](audit.md)

## Closing and reopening a project

For the recorded measurements, the confined MCP process closed its startup sample, opened the 12-node mixed project, exported its two 2048² channels, and made 48 distinct edits to Directional Blur at a 512² preview size. It undid every edit, redid every edit, closed the last package and reopened the original file. The current replay disables the historical preview limit and cooks those edits at the authored 2048² size. Compare memory measurements only at matching edit resolutions. The historical CPU build predates the budget control. The two refactored builds used the same 128 MiB setting. The replay compares every exported PNG with the original CPU reference. [Replay and assertions](session_lifetime.py)

| Settled resource | Previous build, before close | Previous build, empty workspace | Revised build, before close | Revised build, empty workspace | Revised build, reopened and exported |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cook history, CPU | 128 MiB | 128 MiB | 128 MiB | 0 | 128 MiB |
| Cook history, automatic | 128 MiB | 128 MiB | 128 MiB | 0 | 128 MiB |
| Process GPU memory, automatic | 773 MiB | 773 MiB | 773 MiB | 0 | 517 MiB |

The driver supplied memory for the MCP process at settled checkpoints. Other desktop processes were excluded. The cache went from four retained entries to zero. The package reopened with the 128 MiB preference and GPU filters still enabled. The height image changed after the edits and returned byte for byte after undo and reopening. The normal image stayed identical throughout. [Samples and file hashes](lifetime-samples.jsonl)

Across three fresh processes per build and route, the cache and GPU allocations repeated exactly at close. Median RSS after close on CPU fell from 531 to 410 MiB. Under automatic routing it fell from 747 to 486 MiB. Peak RSS through reopening varied across runs. The automatic ranges were 1,003–1,087 MiB previously and 1,046–1,091 MiB on the revised build. The CPU ranges also overlapped. The measurements establish the release at close. Allocator retention, open documents, codecs and driver buffers all contribute to RSS. Peak device allocation during dispatch remains unmeasured. [Per-checkpoint RSS and high-water marks](lifetime-samples.jsonl)

Closing the last document retires the old history before handing the next workspace an empty cache. An outstanding cook or export keeps its submitted inputs and executor until it finishes. It cannot refill the retired cache. GPU setup remains lazy for the next project. Other open documents continue to share the active workspace history. [Resource ownership and regression](../../crates/engine/src/cook_resources.rs)

## Concurrent bitmaps and graph switches

- **Duplicate decoding.** Eight simultaneous requests for the same embedded 16-bit PNG used multiple pixel allocations on both the original CPU build and the previously audited branch. Preview and export workers now share one allocation per live content and color-space pair. Different keys can decode independently. A failed read can be tried again. [Concurrent worker regression](../../crates/engine/src/session.test.rs) · [Decoder](../../crates/engine/src/decoded_images.rs)
- **Removed bitmaps.** A worker could finish after a resource was retired and put its pixels back in the shared cache. The live session now decides which resources can be retained. An old preview or export can finish against its captured bytes and release the resulting pixels. The tests cover removal before a worker reads, removal during decoding, and a pending export. [Retirement tests](../../crates/engine/src/decoded_images.rs) · [Export snapshot](../../crates/engine/src/session.rs)
- **Stale pixels after switching graphs.** The original and previous builds returned the old graph's pixels in the 2D view when both graphs reused the same node ID. The corrected editor uses the selected graph's published result, including one ready from a 3D assignment. If it has no result, the 2D view and inspection wait for the new graph's cook. The regression also checks that a red material remains red when a blue graph opens in the editor. [Graph-switch regression](../../crates/engine/tests/it/material_preview.rs)

## Library previews

The native Library had separate causes for unnecessary work in RAM and on disk. Its texture revision followed the session's catalog generation, which also advanced when another project opened. Its PNG key covered whole source packages, including sibling graphs, unrelated bitmap payloads and node positions. The texture revision now belongs to the installed library asset. On a library reload the app compares the inputs for previously requested tiles. Ordinary frames can reuse the stored revision without walking pixels or graphs. [Library source](../../crates/ui-egui/src/thumbs.rs) · [Fingerprint and revisions](../../crates/engine/src/preview_fingerprint.rs)

The disk probe uses three generated tiles in one package. One reads a bitmap, one calls that first graph and one reads an independent bitmap. The table counts actual renderer calls. At each step the test compares each delivered image with the previous one, including both users of the shared bitmap. All resources in this fixture are generated by the test. [Three-asset replay](../../crates/ui-egui/src/preview_disk_cache.test.rs)

| Action | Tiles with new pixels | Previous renderer calls | Revised renderer calls |
| --- | ---: | ---: | ---: |
| First cold request | 3 | 3 | 3 |
| Recreate the same library and request all three | 0 | 0 | 0 |
| Move nodes on their canvases | 0 | 3 | 0 |
| Replace the shared bitmap with different pixels | 2 | 3 | 2 |
| Replace the independent bitmap | 1 | 3 | 1 |

With disk persistence off, repeated requests while Blur HQ was pending, a project switch, and an unchanged `library.reload` produced **one render request**. The previous build issued three and returned a loading state after both the switch and reload. The revised store returned its ready texture for both actions. The restart probe also opens Blur HQ, Clouds 3 and Bricks 001 in two separate processes and fails if the warm process invokes their renderer. [In-memory and relaunch probes](../../crates/ui-egui/src/preview_disk_cache.test.rs)

Native library tiles and the studio spheres on Home and New Graph share a bounded PNG cache. The key combines the source content, output size and renderer revision. Rebuilding the app reuses unchanged previews. Bump the renderer revision when a global change to cooking or display would leave stale pixels. A cleared, evicted or corrupt entry requires a fresh render. Graphs with dynamic resource selection or incomplete inputs use the wider package key to guard against stale pixels. Two processes starting with the same cold disk cache can each begin rendering before either has written the PNG. The browser keeps native-node pictures in memory and currently leaves graph-asset tiles blank. [Disk cache and limits](../../crates/ui-egui/src/preview_disk_cache.rs) · [Browser thumbnail source](../../crates/ui-egui/src/thumbs.rs)

## Image export

Plain PNG export used the enclosing graph format when the output node inherited precision from an input. On both older builds a U16 output in a U8 graph lost precision, and a U8 output in a U16 graph produced a 16-bit PNG. The revised encoder uses each cooked output's resolved format. Both corrected files have the expected PNG header and match an explicit matching-depth export byte for byte. An explicit override still wins. The fixture uses generated channel values between 8-bit levels. [Encoder regression](../../crates/engine/tests/it/export_names.rs)

The native **From Graph** and **Batch** actions now capture the submitted document and run image exports on the existing publication worker. The editor reports file delivery or a failure, including the number of files from earlier completed graphs in a failed batch. Closing a document can proceed while its submitted export finishes. Closing the application waits for that export and then applies the unsaved-document checks. A failed export keeps the window open to show the error. The CLI and MCP still finish the command before reporting the files. [Export worker and completion](../../crates/ui-egui/src/export/mod.rs) · [Window regressions and timing probe](../../crates/ui-egui/src/export/export_tests.rs)

Across three fresh processes per build, median time to return control to the editor after submitting the 2K two-map export fell from 568.455 ms to 0.113 ms. Median time to both PNGs was 568.455 ms before and 553.772 ms after. All six deliveries matched the original CPU reference. The cache and worker changes passed 1,770 release workspace tests, with 58 explicitly ignored probes. [Individual timings and checks](lifetime-samples.jsonl)

On the 2K graph, both Blur and axial Directional Blur dispatched on the RTX 3070 through the shipping CLI and confined MCP server. A repeated preview hit the cache for both filters. Editing the directional intensity dispatched that filter alone. An unavailable Vulkan driver sent both filters to the CPU. All staged exports matched the frozen CPU executable, including the fallback run. [Recorded routes and image hashes](lifetime-samples.jsonl)

## Reproduction

The original CPU executable comes from `66d9cd293a48d1f2e02976df55de6033f8507298`. The previous and revised builds use working-tree snapshots on branch HEAD `378b874922af3c0d2f8038315024fad0d6f22bb4`. The sample file identifies all three CLI binaries and the generated project by SHA-256. The desktop timing probe runs the same two-output export in fresh processes on both builds. Its timers start at the **From Graph** handler, after opening the project, and end at handler return and completed file delivery. [Build and workload identities](lifetime-samples.jsonl)

Build the original and revised CLIs in separate target directories and generate the mixed project with the first-pass replay. The variables below use that guide's directory names. Each run needs a fresh output directory. On the measured Linux host the replays used an eight-core affinity and eight Rayon workers. The optional NVIDIA flag reads the tested process's driver allocation and, with `--expect-release`, verifies allocation, release and recreation. [Build and fixture commands](README.md#replay)

```sh
export RAYON_NUM_THREADS=8 MATERIALCRAFT_NO_PREFS=1
mixed="$work/base/2048/mixed.mcraft"
MATERIALCRAFT_COMPUTE=cpu python3 docs/optimization/session_lifetime.py original "$mixed" "$work/original-session" > "$work/session-reference.json"
MATERIALCRAFT_COMPUTE=cpu python3 docs/optimization/session_lifetime.py candidate "$mixed" "$work/cpu-session" --expect-release --reference-stdin < "$work/session-reference.json"
env -u MATERIALCRAFT_COMPUTE python3 docs/optimization/session_lifetime.py candidate "$mixed" "$work/auto-session" --expect-release --nvidia-memory --reference-stdin < "$work/session-reference.json"
MC_EXPORT_REPLAY_PROJECT="$(realpath "$mixed")" cargo test --locked --release -p materialcraft-ui-egui --lib measure_export_window_submission_and_file_delivery -- --ignored --nocapture --test-threads=1
cargo test --locked --release -p materialcraft-ui-egui --lib library_ -- --nocapture --test-threads=1
cargo test --locked --release -p materialcraft-ui-egui --lib real_library_previews_survive_relaunch -- --ignored --nocapture --test-threads=1
```

## Upstream handoff

- **craft-image-codecs and craft-texture.** A shared decoded-image cache could coalesce concurrent reads by immutable content and color space, preserve retry after failure, and discard a late result when its owner retires the resource. Exercise preview and export concurrently with the same embedded asset. Keep the application's retention budget with the session. [Ownership regression](../../crates/engine/src/session.test.rs)
- **craft-gpu-device and craft-gpu-wgpu.** Include close, drain and reopen in shared-device benchmarks. Record the process allocation before closing the final owner and again after reopening it. The Linux replay supplies the 773 MiB example and checks that both exports still match. Repeat on Metal and DX12 to establish their allocation lifetimes. [Driver measurements](lifetime-samples.jsonl)
- **craft-image-codecs and craft-zip.** The desktop worker removes encoding from the UI thread. It still builds full-size planes and encoded output buffers. Compare a bounded writer with the current API using peak RSS, time to file delivery, exact output and recovery from a later write failure. [Earlier codec measurements](audit.md#upstream-handoff-and-remaining-coverage)
- **craft-ui thumbnail consumers.** Keep the existing keyed job queue and texture cache. Supply a revision derived from the asset inputs and test its lifetime through document switches, reloads and pending requests. A catalog or document counter can invalidate every visible tile when no picture changed. [Library regression](../../crates/ui-egui/src/preview_disk_cache.test.rs)
