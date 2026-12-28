# Bricks 001 resize performance

The bundled Bricks 001 material has 144 top-level nodes and nine published maps. A Parent Size change runs its nested noise, shadows, occlusion, warp and color operations at their authored resolutions. The editor keeps the previous image visible while its cook worker prepares the replacement. The base-color view and studio scene then consume the accepted results. [Material](../../assets/sbs/materials/pbr/bricks_001.mcraft) · [Editor worker](../../crates/ui-egui/src/cook.rs)

## Measurements

The release CLI ran pinned to eight CPU cores with eight Rayon threads. Automatic routing could use the NVIDIA GeForce RTX 3070 on Vulkan. In the first comparison, each process opened the same original SBS, cooked at 1024², switched to 2048², then repeated at 2048². The CPU comparison disabled device compute on both binaries. Each row is one run per binary. The original executable was saved before the changes.

| Work through the CLI | Frozen original | CPU and cache changes before branch scheduling |
| --- | ---: | ---: |
| First 1024² cook, automatic | 10.74 s | 8.80 s |
| 1024² → 2048², CPU only | 34.28 s | 28.81 s |
| 1024² → 2048², automatic | 33.54 s | 26.28 s |
| Immediately repeat 2048², automatic | 22 ms, 143 cache hits | 3.6 ms, 144 cache hits |
| 1024² → 2048² with a 1024² export between cooks, automatic | 33.44 s | 26.06 s |
| Repeat 2048² after exporting all nine maps | 513 ms, 134 cache hits | 4.5 ms, 144 cache hits |

The 18 PNG16 files were byte-identical, including Base Color, Height, Normal and Ambient Occlusion at both sizes. The export replay's peak resident memory went from 7.26 to 6.43 GiB. At this stage the first uncached resize took 26.28 s. In the consecutive-cook run, eight top-level filters reported GPU execution at 2048². At 1024² the top-level nodes reported CPU or cache. Each unchanged 2048² result was available in the revised cache. [Per-file SHA-256 digests](brick-resize-png16.json)

## What changed

- Grayscale Levels evaluates one channel. For a large normalized plane it builds the curve once per representable input level and uses exact float-bit checks before a table lookup. Intermediate values and signed zeros still take the original curve. [Levels](../../crates/nodes/src/atomic/levels.rs)
- Directional Warp packs a normalized power-of-two grayscale source into 16-bit levels once per operation. Four integer taps then use the same weights, edge rules and rounding as the CPU reference. The general sampler also avoids duplicate grayscale channel calculations. [Warp](../../crates/nodes/src/atomic/directional_warp.rs) · [Sampler and reference comparison](../../crates/nodes/src/texture_sampler.rs)
- A grayscale Switch at either endpoint can forward its selected finite, normalized input. Large analytic FX-Map stamps distribute independent output rows across workers. Overlapping stamps blend in authored order and bitmap samplers maintain their mip state. [Blend](../../crates/nodes/src/atomic/blend.rs) · [FX-Map rasterizer](../../crates/nodes/src/pattern/raster.rs)
- The bounded cache uses full content keys for weak references to images the editor already owns. Two keys with the same low bits can coexist. An export can finish and release its own copy while the displayed image remains reusable. These references keep no pixel buffers alive. [Cache](../../crates/eval/src/cache.rs) · [Collision and ownership regression](../../crates/eval/src/cache.test.rs)
- Library tiles have their own disk cache keyed by asset dependencies, renderer and tile size. A fresh-process replay served the unchanged Bricks 001, Clouds 3 and Blur HQ tiles from disk. Its warm renderer callback fails the test if invoked. The asset-edit replay checks that changed dependencies invalidate the affected tiles. [Restart regression](../../crates/ui-egui/src/preview_disk_cache.test.rs) · [Asset invalidation](lifetime.md)

## Independent branches and editor feedback

Bricks 001 starts with 12 independent nodes and spans 32 dependency levels. The widest level contains 28 nodes. Base Color needs 123 of the 144 nodes. In the serial 2048² export replay, their individual times summed to 23.41 s. Across the entire graph the sum was 26.05 s and the longest dependency chain accounted for 12.50 s. That chain is a scheduling lower bound if each node takes its measured time. Parallel branches share memory bandwidth, the pixel worker pool and the GPU.

The native evaluator counts each node's outstanding input connections. Completing a node releases its direct consumers, and any newly ready join can start immediately while unrelated branches continue. The editor prioritizes ancestors of the displayed output. Within each priority group, the longest remaining chain runs first, using the previous cook's node timings when available. Each branch shares the same in-flight cache key reservations. The editor publishes completed visible node pictures and the selected full-resolution 2D output during the cook. It publishes the coherent material for 3D when its maps are complete. [Branch scheduler and convergence tests](../../crates/eval/src/branch_schedule.rs) · [Content reuse](../../crates/eval/src/cook_reuse.rs) · [Editor publication](../../crates/ui-egui/src/cook.rs)

The following runs used one executable on the same eight pinned cores. Each changed the parent from 1024² to 2048² and repeated the cook. All 144 nodes hit cache on every repeat. Peak resident memory covers the process through that repeat.

| Concurrent graph nodes allowed | First 2048² cook | Peak resident memory | 2048² nodes dispatched on GPU |
| ---: | ---: | ---: | ---: |
| 1 | 25.62 s | 4.98 GiB | 8 |
| 2 | 19.36 s | 5.30 GiB | 8 |
| 3 | 19.05 s | 5.33 GiB | 8 |
| 4 | 20.67 s | 7.06 GiB | 8 |
| 8 | 17.99 s | 7.53 GiB | 6 |

The automatic scheduler estimates useful concurrency from total work divided by the longest input chain, then budgets simultaneous large images and leaves CPU capacity for parallel pixel kernels. On this material, eight branches gained about one second over three at a cost of 2.20 GiB. A busy GPU can decline a simultaneous dispatch and the requesting branch continues on CPU. Set `MATERIALCRAFT_BRANCH_WORKERS` to a positive integer to reproduce a width in the table. Browser evaluation remains single-threaded.

## What appeared in the editor

A release-mode native editor replay changed Parent Size with the Base Color output selected, fit enabled, node pictures visible and the studio open. It stepped the editor worker, drew egui frames, read the accessibility tree and waited for a replacement studio render. Times start at the size command. The serial comparison includes the earlier CPU and cache improvements. [Recorded editor events and CLI results](brick-resize-results.json)

| Delivery point after 1024² → 2048² | Before parallel branches | With parallel branches and a fitted draft |
| --- | ---: | ---: |
| Progress reports the new parent and completed nodes | — | 0.10 s |
| First fitted 2D image recomputed for the new parent | — | 2.65 s |
| Exact 2048² Base Color in the 2D view | 30.25 s | 18.74 s |
| All root results accepted | 30.15 s | 19.62 s |
| New 3D material rendered | 30.43 s | 19.89 s |

In that replay the first fitted image was 128² and labelled “Preview for 2048 × 2048”. It evaluated the selected branch with the new authored parent. The completed editor cook reported 138 Directional Warps, six Blurs and seven Directional Blurs on the GPU. Its longest observed frame was 478 ms during the resize. [Fitted preview](../../crates/ui-egui/src/screen_preview.rs) · [Editor publication](../../crates/ui-egui/src/cook.rs) · [Dragging](graph-interaction.md)

### Showing a resize on the first frame

The next 2D frame after a Parent Size change contains a nearest-neighbor resize of the previous Base Color image. With the default zoom lock, a 1024² → 2048² change doubles the visible brick dimensions, including when the starting image was fitted. The same point in the material stays at the center. Turning the zoom lock off keeps the entire image framed in Fit. The size line shows the new pixel dimensions followed by “Rendering · resized from 1024 × 1024”. The exact image replaces the preview at the same zoom. [Display selection](../../crates/ui-egui/src/view2d/shown.rs) · [2D camera and raster](../../crates/ui-egui/src/view2d/viewport.rs)

The editor keeps the last rendered RGBA source and a single resized buffer while rendering. Successive frames reuse the resized pixels and texture. A second size change goes back to the original pixels, avoiding cumulative loss of detail. The window screenshot and pixel sampler use the temporary image's dimensions. Changing channels refreshes its source. An absolute port keeps its dimensions, including when another port on the same graph instance scales. A port with a size expression can use a fitted draft to resolve its extent. Copy and Save wait for the exact frame. [Resize](../../crates/ui-egui/src/view2d/display.rs) · [Worker](../../crates/ui-egui/src/cook.rs) · [First-frame and clipboard regression](../../crates/ui-egui/tests/it/view2d.rs)

Five release measurements on one pinned core took 1.5–4.1 ms to produce the temporary 2048² RGBA buffer from 1024², and 0.13–0.83 ms for 2048² → 512². The 2048² buffer uses 16 MiB. A 1024² → 8192² resize used 256 MiB and took 49–52 ms. These measurements cover allocation and sampling. Drawing the rest of the editor and uploading the texture add to first-frame latency.

Two pairs of full-editor replays exercised the default zoom lock from Fit and used the same Bricks output and eight pinned cores. The new frame times include egui drawing and tessellation. Before this change, increasing the size first produced a 128² draft after a separate cook. Decreasing the size waited for the exact image. All nine displayed maps matched the original at 1024², 2048² and 512² on both routes. [Measured events](brick-resize-results.json)

| Route and size change | First resized picture before | First resized frame after | Exact Base Color after |
| --- | ---: | ---: | ---: |
| Automatic, 1024² → 2048² | 2.25–2.33 s | 67–80 ms | 13.25–14.72 s |
| Automatic, 2048² → 512² | 3.55–3.56 s | 51–54 ms | 3.42–4.74 s |
| CPU, 1024² → 2048² | 2.02–2.76 s | 97–104 ms | 23.43–24.21 s |
| CPU, 2048² → 512² | 3.75–3.80 s | 61–62 ms | 4.27–4.79 s |

The original full CPU results appeared after 17.75–18.96 s at 2048² and 3.75–3.80 s at 512² in these runs. The first-frame change improves feedback. The full CPU cook in this comparison took longer.

The final full-resolution display upload also avoids averaging a one-pixel footprint and skips background compositing for opaque texels. In six release reads of a 2048² opaque RGBA image on one pinned core, median CPU preparation fell from 37.0 to 17.3 ms with a clear backdrop and from 50.0 to 19.1 ms over black. These timings cover the raster source read for the upload. [Raster source and alpha handling](../../crates/ui-egui/src/view2d/image_source.rs)

### From four source pixels to 4096²

The original Bricks editor replay spent 575 ms producing and drawing a 4096² enlargement of the four pixels. That was the only detail available until the exact Base Color appeared at 74.53 s. The completed graph reported a separate error in the Clouds 2 instance. Its fixed raster sampling allowance could run out on a valid 4096² pattern. The allowance now scales with image area above the 2048² reference workload. Streamed stamp groups share the same allowance and repeat checks. [Raster accounting](../../crates/nodes/src/pattern/raster.rs)

The editor can now draw a small texture's integer enlargement directly on the GPU while its screenshot and pixel sampler use the requested grid. When the selected output has too little detail for the viewport, the active cook evaluates that branch at screen size before it starts the exact graph. This also applies at manual zoom. Cancelling the cook cancels the draft. A cached image already detailed enough for the view continues to serve the resize on its own. [Draft selection](../../crates/ui-egui/src/screen_preview.rs) · [Viewport](../../crates/ui-egui/src/view2d/viewport.rs)

Sampling the editor's first draw twice, 60 and 160 ms into the frame, found it waiting on the graph worker pool inside a node thumbnail resize. The size command and worker setup together had taken 8 ms. The 96² node faces now call the shared bilinear sampler directly for non-integral reductions and enlargements. Integral reductions keep their area average. The regression compares grayscale, color and alpha against the original resizer. [Node thumbnails and pixel comparison](../../crates/ui-egui/src/thumbs.rs)

A release editor replay started with a completed 2 × 2 Base Color and the default zoom lock. Times are elapsed from the Parent Size command on the eight-core test configuration. These timings predate sequential draft evaluation and synchronous GPU setup. At the time of this measurement the draft ran on two additional CPU threads.

| What the 2D view showed | Original editor | Updated editor, quiet run |
| --- | ---: | ---: |
| Four source pixels enlarged to the 4096² grid | 575 ms | 58 ms |
| First new material detail | 74.53 s | 4.00 s (256² draft) |
| Exact 4096² Base Color | 74.53 s | 65.65 s |
| Whole graph complete | Clouds 2 error | 74.82 s, all 144 nodes |

A second replay during CPU validation showed the enlarged frame at 62 ms, the draft at 4.12 s, exact Base Color at 77.52 s and the full graph at 87.63 s. All nine displayed map hashes matched. Keeping other CPU workloads quiet mattered much more for the full render than for first feedback. [Run data](brick-resize-results.json)

During that cook, the status bar first showed the selection awaiting its result and then counted GPU work as filters finished. Its final count was 158 GPU operations across the graph, including 139 directional warps, ten directional blurs and nine blurs. The Base Color output passed its input through on the CPU. The earlier version could display the selected node's previous route while a new cook was in progress. A separate native window replay followed 1024² → 2² → 4096² through the Parent Size widget and captured the four-pixel enlargement followed by the 256² draft in the same viewport. The accessibility tree exposed both displayed states.

In the original CLI cook, the RTX 3070 finished 157 filter operations. They uploaded 18.18 GiB and recorded zero reused input bytes. An individual 4096² grayscale input already exceeded the former 32 MiB warp-pair retention budget. Keeping the last pair of eligible inputs reduced uploads to 2.93 GiB and reused 15.25 GiB in a replay with the same node results and the same Clouds 2 error. The readback was 9.50 GiB in both runs. [Device reuse](../../crates/render/src/compute/blur_device.rs) · [Graph and node reporting](../../crates/ui-egui/src/toolbar.rs)

With the Clouds 2 fix included, the CLI completed the full 4096² graph in 91.20 s on the CPU and 78.87 s with automatic routing. Both routes exported nine byte-identical 4096² 16-bit PNGs. A repeat after export hit all 144 top-level nodes and took 3.90 ms on CPU and 4.23 ms on automatic. The automatic route still read back 9.56 GiB. This run predates the resident filter groups measured below. [Run details and export hashes](brick-resize-results.json)

### Where the memory goes at 2048²

Two native Linux window replays opened Bricks 001 at 1024², changed Parent Size to 2048² through the widget and waited for the graph and viewport to settle. Linux provided the process resident set and NVIDIA provided the dedicated memory for that process. Three readings taken over ten seconds agreed at each size in each run. The ranges cover the builds before and after the thumbnail sampling fix on a private X server with automatic routing and an RTX 3070.

| Parent Size | Settled process RAM | Process peak RAM | Dedicated GPU memory at rest | Last graph cook |
| --- | ---: | ---: | ---: | ---: |
| 1024² | 2.11–2.17 GiB | 2.11–2.17 GiB | 214 MiB | 6.63–7.92 s |
| 2048² | 6.56–6.72 GiB | 7.53–7.75 GiB | 413 MiB | 16.69–17.22 s |

The updated editor draw replay showed the resized image at 74 ms, exact Base Color at 14.53 s and all 144 nodes at 15.28 s. It completed 153 GPU filters and read back 2.35 GiB across them. A graph that resizes responsively can still spend several seconds calculating its exact pixels. [Backend inventory](README.md) · [Editor replay data](brick-resize-results.json)

Counting each shared allocation just once, the 2048² root graph kept 135 distinct host images totalling 3.04 GiB. The nine published outputs accounted for 336 MiB of those images. The cache figure in the status bar covered 208 MiB of history in the window replay. Active graph results have their own owners. A 2048² grayscale plane currently occupies 16 MiB as floats, even with an authored depth of eight bits. Eight-bit storage for that plane would use 4 MiB. [Active results](../../crates/eval/src/node_result.rs) · [History cache ownership](../../crates/eval/src/cache.rs) · [Measurements](brick-resize-results.json)

In a separate CPU-oracle replay, every sample of all 135 buffers survived an encode to its 8- or 16-bit unsigned level and a decode to float with identical bits. Those specific buffers would occupy 1.13 GiB in packed form, a potential saving of 1.91 GiB at 2048². This measures the pixel payload. The implementation still stores floats, and a packed path would also need to measure conversion costs at CPU consumers. MaterialCraft already returns only the output ports of nested graph instances to their callers. [Precision handling](../../crates/nodes/src/output_precision.rs) · [Graph instance outputs](../../crates/eval/src/graph_instance.rs)

Adobe documents a GPU graph engine with grayscale and RGBA evaluation at 8 and 16 bits, and says a parent-resolution change recomputes the graph and its thumbnails. Its preferences describe separate GPU and system image caches and releasing the internal images of a graph instance once its outputs are computed. Those details help explain how working-set size and processing time can differ across applications. Timing an individual resize also depends on the graph, its cache state and which output finishes first. [Adobe's performance guidelines](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/best-practices/performance-optimization-guidelines) · [Adobe's cache documentation](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/workspace/preferences/preferences-window)

## Directional Warp on the GPU

The serial CPU and cache changes reduced the 2048² Shadows graph from 10.64 s to 8.00 s in the export replay. Sampled stacks showed repeated Blend, Directional Warp and normalized texture filtering. The nested non-uniform blur graph has two groups of nine directional warps. Each group reads the same source image and intensity map at different offsets. This made Directional Warp the next device operation after Blur and axial Directional Blur. [Shadow graph](../../assets/sbs/shadows.mcraft) · [Non-uniform blur](../../assets/sbs/non_uniform_blur.mcraft)

The native editor, CLI and MCP share the filter executor. Its warp shader applies the displacement at every destination texel, addresses four input taps with independent tiling on each axis, then rounds the sample and stores the authored channel precision. The CPU computes the node parameters and releases graph dependencies. A busy device, floating-point source, color source or unsupported layout uses the CPU sampler. The shader's eligible U8 and U16 results carry the same host pixels and sampler flag as a CPU result. [Node and fallback](../../crates/nodes/src/atomic/directional_warp.rs) · [Warp shader](../../crates/render/src/compute/warp.wgsl)

The last device output and the last distinct pair of warp inputs can supply a subsequent filter. The pair holds weak references to the immutable host buffers. Each eligible input is at most 64 MiB, so the pair can cover two 4096² grayscale planes in 128 MiB. In these individual-filter measurements every result was read back for host consumers. Closing the last document or disabling device filters retires the session's executor. `graph.cook` reports completed operations and transfer bytes across nested graphs, and each top-level device node also reports its own adapter and timings. [Device ownership](../../crates/render/src/compute/blur_device.rs) · [Transfer diagnostics](../control-protocol.md#key-commands)

Two fresh processes per route replayed the resize with the final release executable on the same eight pinned cores. A separate process performed the export case. The initial CPU measurement was 34.28 s, and a rerun with its frozen executable took 36.22 s. Library loading, device contention and memory bandwidth vary between processes.

| Final release route | First 1024² | First 2048² after resizing | Repeat 2048² | Process peak RSS |
| --- | ---: | ---: | ---: | ---: |
| CPU only | 7.03–7.06 s | 23.40–23.84 s | 5.6–6.3 ms | 5.38–5.92 GiB |
| Automatic, RTX 3070 | 6.08–6.79 s | 17.66–18.48 s | 5.4–5.8 ms | 5.36–6.26 GiB |
| Automatic, export all maps after each resize | 7.32 s | 19.43 s | 4.6 ms after export | 7.85 GiB |

Both consecutive automatic replays ran the initial 1024² graph on CPU. At 2048² both dispatched 139 Directional Warps, eight Blurs and five or six Directional Blurs across the root and its instances. On the first run, 728 MiB of inputs crossed to the device, 3.81 GiB of input reads reused resident buffers and 2.35 GiB of output crossed back. Every unchanged repeat had 144 top-level cache hits and zero GPU operations. The export comparison passed for all 18 files. Its peak RSS increased by 0.59 GiB over the frozen export process. [Per-file hashes](brick-resize-png16.json) · [Run data](brick-resize-results.json)

On a standalone 2048² warp in a confined MCP session, the device pass itself took 0.14 ms. The two inputs were 32 MiB together and the output was 16 MiB. In a graph with only one eligible filter, six CPU evaluations took 52.8–63.2 ms each. With automatic routing, the first five measured warps ran on CPU while repeated demand opened the device. The first GPU warp took 64.3 ms including pipeline preparation and transfers. The following GPU warp took 40.9 ms. Its complete graph took 107.7 ms, compared with 119.9–143.9 ms across the CPU runs. All three routes, including a process with no Vulkan driver, produced the same 16-bit height PNG. A separate cold batch recorded 505 ms to open Vulkan. This measurement predates synchronous device startup. Automatic selection still handles the first isolated warp on CPU. The next eligible request opens Vulkan on the calling cook thread and includes that time in its setup counter. A repeat of the six-uncached-cook replay after that change recorded 171.8 ms of setup on the first measured GPU warp and zero on the next five. With Vulkan unavailable, all six ran on CPU. Both runs produced the frozen height PNG. [Device selection](../../crates/render/src/compute/filter_device_state.rs) · [Stored-channel and fallback checks](../../crates/render/src/compute/tests.rs)

## How much work the 2K shadow actually needs

Two fresh release sessions on the eight pinned cores timed every completed GPU filter during a 1024² → 2048² resize. The full headless preview cook took 13.41 and 13.75 s. The RTX 3070 completed 152 and 150 filters, respectively. GPU timestamps summed to 0.19 and 0.26 s inside their compute passes. The same filter calls occupied 1.74 and 2.09 s on their calling threads, including setup and transfers. Graph branches overlap, so subtracting these totals from elapsed time cannot give a CPU-only time. Shadows alone took 6.27 and 6.39 s. [GPU timestamps](../../crates/render/src/compute/warp_device.rs) · [Recorded runs](brick-resize-results.json)

Bricks 001 sets Shadows to four samples. Its grayscale blur uses four directions per sample. The authored graph supports up to sixteen samples and nine directions, and selects the requested result through a sequence of Blend nodes. In the baseline, the evaluator walked every connected input before Blend resolved which image supplied the pixels. [Material](../../assets/sbs/materials/pbr/bricks_001.mcraft) · [Blur graph](../../assets/sbs/non_uniform_blur.mcraft) · [Dependency traversal](https://github.com/storytold/craft-libs/blob/main/crates/material-document/src/graph_index.rs) · [Blend selection](../../crates/nodes/src/atomic/blend.rs)

A diagnostic copied the blur dependency in memory for the Shadows instance. At each tested selector, both image inputs were connected to the source already chosen by the authored parameter. The selector and all downstream filters still used the normal engine. Each fresh process cooked 1024² and then 2048². Times below measure from the start of the second cook until all nine maps were available, before hashing their pixels.

| Automatic routing at 2048² | Full cook | Shadows instance | GPU directional warps across the graph | GPU readback across the graph |
| --- | ---: | ---: | ---: | ---: |
| Normal graph, two runs | 13.74–14.13 s | 6.16–6.76 s | 139 | 2,396–2,412 MiB |
| Select the four sample stages early, one run | 10.89 s | 3.04 s | 36 | 734 MiB |
| Select both the four sample stages and four directions early, two runs | 10.50–10.62 s | 1.66–1.80 s | 17 | 430–446 MiB |

With GPU compute disabled, the same change cut the full 2048² cook from 18.35 to 11.78 s and Shadows from 9.80 to 2.42 s, one run per case. All seven automatic and CPU runs matched the normal graph on dimensions, channel counts and SHA-256 of every float sample in all nine published maps at both sizes. [Result hashes and per-run timings](brick-resize-results.json)

This was a fixed-parameter experiment on Bricks 001. The production planner below uses the current parameters and carries the drawing properties of an unused input through the switch. Clouds 2 took 3.69–3.79 s and Ambient Occlusion took 2.85–3.25 s in the unmodified device-timestamp runs. These are the next branches to profile as the shadow work shrinks. [Prepared graph](../../crates/eval/src/prepared_graph.rs) · [Blur quality settings](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/substance-graphs/nodes-reference-for-substance-graphs/node-library/filters/blurs/non-uniform-blur)

## Early selection and resident filters

The ordinary evaluator now resolves the current quality settings before requesting full-size pixels in supported image-only graphs. It uses the same scalar evaluator with one-texel scratch images, the authored dimensions, caller bindings and seed. The scratch cook has a private cache. At an unmasked normalized grayscale Switch endpoint, the planner keeps the inactive input's size, precision and drawing properties while scheduling just the selected image. A separate requested output or thumbnail still schedules its own dependencies. Masked, floating-point and unsupported cases use the ordinary image path. [Planner](../../crates/eval/src/switch_plan.rs) · [Requested outputs and inherited properties](../../crates/eval/src/tests/switch.rs)

In a single-output instance, compatible grayscale directional warps and Switch blends now run in one Vulkan submission. Each pass writes its authored precision. Finishing the deeper input chain first lets each blend consume its directional sample as it is produced. The executor reuses working planes after their final reader and reads back the group's output once. The group cache key includes the ordered operands, resolved operations, source keys and dimensions. A device that declines the group leaves the evaluator free to execute the ordinary nodes. [Group selection and scheduling](../../crates/eval/src/gray_filter_graph.rs) · [Submission and buffer reuse](../../crates/render/src/compute/warp_device.rs)

The unmodified Bricks 001 asset ran in fresh release sessions on eight pinned cores. Each process cooked 1024² before switching to 2048². The reference recorded all nine CPU output dimensions, channel counts and SHA-256 digests over their float samples before any shared-code changes. The planner-only build measured early selection with the original individual GPU filters.

| 1024² → 2048² | Before | Early selection only | Early selection and resident filters |
| --- | ---: | ---: | ---: |
| Full cook, CPU only | 18.11 s | 11.62 s | 12.73 s |
| Full cook, automatic RTX 3070 | 14.28 s | 10.13 s | 10.55–10.59 s |
| Shadows, automatic | 6.81 s | 1.52 s | 0.99–1.02 s |
| GPU directional warps across the graph | 139 | 16 | 16–17 |
| GPU Switch blends across the graph | 0 | 0 | 16 |
| Bytes read back across the graph | 2,396 MiB | 446 MiB | 239 MiB |

Early selection accounted for the whole-graph improvement. The planner-only build had the shortest full cook in this sample. Keeping the warp and Blend results on-device further reduced Shadows time and readback. CPU, automatic and missing-Vulkan runs matched all nine original float maps at both sizes. With Vulkan unavailable, the automatic 2048² cook took 12.65 s and reported zero GPU operations. [Timings and CPU reference hashes](brick-resize-results.json)

The headless editor replay drove the Parent Size command and normal draw loop with node thumbnails enabled and Base Color selected. The first frame scales the previous image. Exact Base Color is the first frame displaying the finished selected output. The graph can continue computing its other outputs after that frame.

| Editor measurement | 1024² → 2048² before | 1024² → 2048² after | 2² → 4096² before | 2² → 4096² after |
| --- | ---: | ---: | ---: | ---: |
| First resized frame | 66 ms | 63 ms | 58 ms | 51 ms |
| Exact Base Color visible | 13.29 s | 8.85 s | 65.65 s | 47.65 s |
| Full graph accepted | 14.08 s | 10.20 s | 74.82 s | 56.39 s |

Starting from four pixels, a 256² draft showed newly generated brick detail at 3.24 s, previously 4.00 s. The final editor process peaked at 5.68 GiB of system RAM in the 2K replay and 15.22 GiB in the 4K replay. The 4K process held 13.30 GiB half a second after graph acceptance. Each replay included thumbnail updates. [Editor timings and process memory](brick-resize-results.json)

At 4K, evaluating all four warps before the first blend needed five 64 MiB working planes. Consuming each warp at its blend reduced that to three planes and fit the existing 256 MiB GPU scratch budget. With the first ordering, the 4K CLI cook took 66.89 s, ran the blends on CPU and read back 1,980 MiB. The final CLI took 58.34 s, dispatched 16 GPU blends and read back 1,212 MiB. The earlier baseline took 78.87 s and read back 9,788 MiB. All nine PNG16 exports at each of 1024², 2048² and 4096² matched the preserved CPU files byte for byte. Repeating either the 2K or 4K cook after export took 3.7 ms, with 144 cache hits and zero GPU operations. [Working-plane and export measurements](brick-resize-results.json)

The three-second target for exact 2K Base Color remains open. The final 2K CLI profile put Clouds 2 at 3.24 s, Ambient Occlusion at 3.18 s and Fractal Sum Base at 2.76 s. At 4K those nodes took 9.56 s, 5.83 s and 5.80 s respectively. These node times overlap across branches. [Per-node measurements](brick-resize-results.json)

A separate 128 × 64 replay used two generated grayscale planes with the bundled non-uniform blur. Five combinations of sample and direction counts, from one of each through sixteen samples and nine directions, produced five distinct images. Both the planner's CPU route and forced Vulkan matched ordinary CPU traversal at every float sample. Returning to four samples and four directions served the previous result from cache with zero GPU operations. The device regression also exercises fan-out, two storage depths and cancellation on physical NVIDIA and software Vulkan. [Device regression](../../crates/render/src/compute/tests.rs) · [Quality sweep and measurements](brick-resize-results.json)

## Verification and scope review

The full release workspace suite, affected-crate Clippy checks, layer check and WebAssembly checks passed. The device tests ran on the RTX 3070 and software Vulkan. The release browser opened, saved, reopened and exported through WebGL2. Its decoded 256² PNG16 pixels matched the native reference.

The parallel editor cook now collects the focused node's ancestors once for ready-queue ranking. The serial evaluator orders its own traversal. [Serial ordering](../../crates/eval/src/graph_execution.rs) · [Ready-queue ranking](../../crates/eval/src/branch_schedule.rs)

## Upstream recommendations

- Give the shared canvas a cached display-resize operation keyed by source revision, target pixel dimensions and sampling filter. MaterialCraft can already draw integer enlargements from the compact source and match screenshots and pixel picking to the target grid. Generalizing the shared operation would extend that saving to fractional resizing and custom backgrounds. The integration test exercises a square resize from Fit and successive rectangular resizes before the cook completes. [2D viewport](../../crates/ui-egui/src/view2d/viewport.rs) · [Rendering regression](../../crates/ui-egui/tests/it/view2d.rs)
- Give the shared GPU layer a bounded cache of immutable input buffers keyed by backing identity and device generation. Exercise two-input fan-out, shared masks, close/reopen, cancellation and device loss. Track uploaded, reused and read-back bytes on the same graph. MaterialCraft currently manages the input pair locally. [Warp submission](../../crates/render/src/compute/warp_device.rs)
- Give the shared texture type compact storage for quantized grayscale and color planes. Keep float precision for HDR and unquantized operations. Measure the editor's settled resident set, device memory, first exact selected output and CPU/GPU export agreement together. The active graph already shares identical allocations between output ports. [Host image inventory](brick-resize-results.json)
- Let a caller request a serial or buffered row from the shared resampler, preserving its bilinear and area filters. A 96² thumbnail requested during the first frame of a resize should be able to finish while the full-resolution graph occupies the parallel pool. [First-frame sampling](../../crates/ui-egui/src/thumbs.rs)
- Expose the normalized grayscale sampler and precision fixtures in the shared texture library, including signed coordinates, half-texel ties, independent tiling and weighted Switch blends. For a shared filter scheduler, include a four-direction accumulation test that measures peak live planes while preserving operand order. Also test fan-out, last-reader buffer reuse, cancellation and recovery on the next submission. [CPU sampler](../../crates/nodes/src/texture_sampler.rs) · [Working-plane regression](../../crates/eval/src/gray_filter_graph.rs) · [Device regressions](../../crates/render/src/compute/tests.rs)
- In the shared graph widget, retain drag ownership as cards move, index wire endpoints by node, and reuse curve geometry for drawing and hit tests. The editor drag replay and upstream source locations are in the interaction handoff. [Graph interaction handoff](graph-interaction.md#upstream-handoff)

## Replaying the comparison

Use fresh output directories and a preserved original CLI. The export run writes a per-file digest manifest and verifies all nine maps at both sizes.

```sh
python3 docs/optimization/brick_resize.py original /tmp/bricks-original --export
python3 docs/optimization/brick_resize.py release /tmp/bricks-current --reference /tmp/bricks-original
```

Omit the export option to time consecutive editor-sized cooks. Set `MATERIALCRAFT_COMPUTE=cpu` for CPU-only evaluation. [Replay](brick_resize.py)

Pass `--sizes 2 4096` to run the small-source 4K case. The script reports node errors even when the CLI batch completes and checks all nine PNG16 maps at each requested size when exports are enabled.

The warp replay builds a separate two-input graph, runs repeated uncached MCP cooks and checks the exported height PNG against its frozen CPU digest. Automatic routing can finish early requests on the CPU while a device opens. [MCP replay](warp_replay.py)

```sh
python3 docs/optimization/warp_replay.py release /tmp/warp-native --expect gpu
MATERIALCRAFT_COMPUTE=cpu python3 docs/optimization/warp_replay.py release /tmp/warp-cpu --expect cpu
VK_DRIVER_FILES=/nonexistent/vulkan.json python3 docs/optimization/warp_replay.py release /tmp/warp-no-device --expect cpu
```
