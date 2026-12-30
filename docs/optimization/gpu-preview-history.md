# MaterialCraft GPU preview and cache history

Use this record when changing graph execution, FX-Maps, preview ownership, automation,
device lifetime or material storage. It collects observations from the native GPU work
through 12 December 2026. Preserve the observed failure cases even when the implementation
changes. Append a dated result when a finding changes, with the old and new revisions,
the workload, the evidence and the reason. Keep the original result available.

[Before and after PR 418](gpu-preview-replay.md#before-and-after-pr-418-12-december-2026) · [Replay and measurements](gpu-preview-replay.md) · [Control protocol](../control-protocol.md) ·
[Earlier resize and export reference](brick-resize.md) ·
[Earlier Windows library, export and GPU study](windows.md)

## How we got here

| Stage | Observation and decision | What a later change can break |
| --- | --- | --- |
| Resident filters and 2D handoff, `f7b28531` | Read the base blur plane in place. Pass device images through graph instances and draw resident 2D images on the presentation device. Check actual channel precision before reuse. | A display path can move pixels back to the host for zoom, sampling, screenshots or export. Check each caller. |
| GPU integration, `e3ef4a48`, [PR 418](https://github.com/storytold/materialcraft/pull/418) | Ported the GPU work onto MaterialCraft `66008fcf` with craft-libs `9a911790`. Covered FX-Map traversal and rasterization, image-reading functions, blends, warps and additional filters. | A GPU badge can conceal host work. Record graph calls, GPU operations inside instances, transfer directions and host preparation separately. |
| 4K recovery | A ten-second wait disabled the shared device. Bricks showed wrong colors at 4K, followed by 13 FX-Map errors back at 2K. Bound queued work in batches of roughly 256 MiB and scope waits to submissions. | An expired wait must leave subsequent valid work possible. Preserve real device loss as an error. Re-run a second edit after a failed or cancelled one. |
| Same-size seed change, `6b48f477` | Successful resizing still left a 21.64 s seed change with 30,689 MiB in use across the adapter. The published graph held old full images during the next cook. Release stale device-only intermediates on seed and size changes. | Weak history references alone cannot release a strongly owned plane. Protect selected ports, material sources, output nodes and mixed outputs. |
| Nested graphs, `06c1ef37`, accounting, `8cb7c92c` | Release nested results after their last active reader. Count distinct published planes. Bricks still retained 135 planes and 9.02 GiB at 4K in its main preview. | A graph-local reuse table, progress message or recovery closure can extend a buffer lifetime past its last consumer. |
| Selective retention, `6c952c0a` | Separate card images from full-resolution results. A repeated opacity edit initially reran 100 of 144 nodes because publishing the active document replaced its own dependency entry. Ignoring only an unreferenced self-copy reduced this to 8. | A real linked instance still needs invalidation. Test both a new self-copy and a changed library, plus undo, a replaced wire and a new connection. |
| Budgeted editor, `34de3e00` | Rank optional images by avoided work per byte. Reuse private GPU buffers and upload packed inputs without expanding all samples to floats. | Test both abundant memory and forced eviction. A fast cache hit is useless if it carries stale pixels or displaces required working storage. |
| Node coverage and program reuse, `6816b03d` to `59eb5416` | Moved more normalized blends, blur paths, transforms, Distance, scaled gradients and resource compositing to the device. Shared immutable function code, FX-Map traversal templates and pixel pipelines across cooks. The Bricks 4K Warp median fell from 2,418 to 477 ms. Blend rose from 63 to 76 ms. | [Replay the same edits](gpu-preview-replay.md#node-coverage-and-program-reuse-12-december-2026). Check nested host image work and changed output sets. Keep slower edits and cache misses in the record. |
| Interactive 3D default, `d5df1a42` | New editor views skip mesh displacement unless a saved view requests it. Explicitly enable it to reproduce the earlier measurements. | A saved default must survive reopening. The 4K run without displacement had a zero cache allowance before a slow opacity edit. Measure cache state before blaming the view. |

## Ownership and the last reader

1. Trace the real owner before changing a limit. The `session.resources` history budget
   covers CPU data. History holds weak references to live device results. The editor,
   material preview, outstanding submissions, upload reuse, queues and driver can each
   keep separate allocations alive. A 2048 MiB history limit cannot enforce a VRAM limit.
2. Count active incoming edges after switch pruning. A parallel reader finishes when its
   result is published under the scheduler lock. Starting its job cannot release inputs.
   Keep the outputs requested by a nested caller. Drop both the node result's full plane
   and the local reuse entry when the last eligible consumer finishes.
3. Full material channels, selection and the 2D target take priority. Cards use GPU
   RGBA8 pictures up to 96 × 96. Preserve original size, kind, output port and result key.
   A card may satisfy display reuse only. Reconstruct full pixels from the matching
   immutable document and sampling state. Check revision and cancellation at publication.
4. On an edit, walk backwards from changed or requested results to unchanged full
   ancestors. Reuse untouched cards. Compare authored parameters, bindings, functions,
   seed, size, input images and dependency identity. Moves and labels alone should leave
   the working set intact. Invalidate conservatively for ambiguous graphs or changed context.
5. Check every alias. The viewport can still own an encoder awaiting submission. Only
   recycle private scratch after its last read has been submitted to the same queue.
   The blur and gray filter pool holds at most two buffers matched by exact size within
   16 MiB per device. A published output never enters this pool.

Relevant code lives in [reader accounting](../../crates/eval/src/readers.rs),
[document comparison](../../crates/eval/src/preview_delta.rs),
[card replay](../../crates/eval/src/editor_preview.rs),
[editor publication](../../crates/ui-egui/src/cook.rs) and
[scratch ownership](../../crates/render/src/compute/scratch_planes.rs).

## Sample sweep and resolution changes

The current sweep includes 29 of the 30 bundled PBR materials and all seven
material graphs in `templates.sbs`. One material with an unsupported input is
outside the test set. At 2048 × 2048, the December 12 build based on `accbfdd9`
completed seed 17 for 33 of those 36 materials without a reported host image
operation. Fencing, Fabric 009 and Paper 005 contain singular transforms.
The separate processing templates are outside this count. Check errors and
host operations separately. Neither counter proves equality with the CPU reference.

A targeted retest included the three failing materials in this set and the failing template.
Fencing, Fabric 009 and Paper 005 now complete with 177, 489 and 612 GPU image
operations respectively and no reported host image operations. Each transform
holds one source coordinate constant. The direct output-to-input UV calculation
can sample that row or column without inverting the matrix. Keep rejecting
non-finite inputs, two constant coordinates and nearly dependent nonzero rows.

All 36 selected materials completed across the original run and the retest.
The separate Material Composite Shadows template still lacks the `ShadedBG`
source output. The targeted retest did not repeat the successful cases.

Reproduce the memory failure with Tiles 003 in native automatic mode. Open
the material, set 2048 × 2048 and change the seed through 17, 18, 19 and 17.
Check device health, retained plane bytes and GPU operations at each step. An
earlier run exhausted device memory and continued with 996 host image operations,
excluding input and output bridges. In the follow-up, all four steps reported
1,013 GPU operations, no host images and no node errors. The repeated seed
reproduced the output means. Compare individual channels for precision work.

For Bricks 001, open the graph at seed 17. Compare 1024 × 1024 and 2048 × 2048
before making an edit. All 24 direct external instances changed size and key.
Of 26 instance output images, only one matched the smaller cook bit for bit
after reducing the larger result with the texture library's box filter. This
experiment compares one specific reduction with a procedural recook. It does
not establish interchangeability for other graphs. A mip may replace sampling
work only when the consumer actually requests that sampling operation.

At 2K the unchanged preview reused all 144 top-level results. Editing Levels
138's low output twice required 99 and 15 GPU operations, respectively,
compared with 674 for the first 2K cook. The first edit rebuilt intermediate
inputs that had only retained thumbnails. The next edit recomputed just the six
affected top-level nodes. Restoring the original setting reproduced all nine
output images bit for bit. These are work counts from a native evaluation probe
with selective preview retention, not latency benchmarks or timing assertions.

For future cache work, count a stable input only after checking resolved size,
format, seed, external revisions, graph arguments and upstream keys. A constant
size alone does not make a procedural result invariant. Keep cache storage
bounded even when retaining host mip levels. Include readback and upload
traffic in any comparison. The public [graph parameter documentation](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/substance-graphs/graph-parameters)
describes the inheritance context.

## Precision and compiled functions

Check the same seed in independent CPU and GPU cooks with empty caches.
Compare dimensions, channel kinds, errors and every stored channel bit. Include
intermediate nodes. At 256 × 256 and seed 17 the original Bricks 001 result
differed in 1,489 of 1,376,256 output channel values. Keeping separate rounding
points at the sibling moves and branch offsets of FX-Map traversal reduced this
to 133. The remaining differences came from the Normal filter, including a
nested use in ambient occlusion. Correcting square root and component division
removed the remaining differences on the test adapter. Bricks 005 and Concrete
Pavement also matched at the final outputs despite differences upstream. Check
other materials, resolutions and adapters independently.

A useful isolation test feeds CPU-generated stamp records into the GPU rasterizer.
If that matches, compare the traversal records in order before touching the raster
kernel. Check a short sequence that moves an offset forward and back. Algebraic
cancellation of those moves can change the stored center by one rounding step.

The 36 selected materials reach 1,976 authored dynamic parameter fields, 492 embedded
FX-Map functions, nine Pixel Processor bodies and 23 called function definitions.
These are static counts including inactive branches. Sharing immutable code
must keep per-call bindings, output types, system variables and the exact linked
body separate. In particular, changing a denominator from positive to negative
zero can change a normalized pixel even when numeric equality holds. Test both
reuse and invalidation. An automatic retry after a failed device read must resolve
the same getter name as the compiler, including a leading reference marker.

Nested filters can bind a supported scalar expression directly to a device
settings buffer. Reuse the compiled program and bind the current input values.
Eligible nested properties include Blend opacity, Warp intensity, transform
offsets and Directional Warp angle and intensity. The two directional controls
can be bound independently. Keep the original variable frame available when
a later linked expression assigns a value that an earlier getter reads. A static scan of
the expanded samples found 4,608 paired expressions within non-uniform blur.
A switch probe can already evaluate those properties before the image pass.
Count actual evaluations before assuming that moving the final arithmetic
saves that work. If a device scalar is declined, restore its property and
retry the image filter with the resident inputs.

### Program reuse and its limits

The function compiler shares immutable instructions in a 16 MiB cache. GPU
function lowering keeps 4 MiB of reusable shader source and binding plans.
FX-Map traversal keeps an 8 MiB cache of programs. These limits apply to host
memory. The renderer separately retains pipelines on the current GPU device.
The traversal key includes dimensions, graph values, input slots and linked
bodies. Rebind the seed and sampled images for each cook. Changing dimensions
or a baked graph value can still require another program. Never reuse a
previous run's random stream or draw records as the result for a new seed.

The 2K GPU sweep on `b66d5e49` used 29 PBR materials and seven material
templates. For each, the editor ran a size change followed by seeds 17, 18
and 19. All 108 seed changes completed without reported host image operations.
The median of the 36 per-material median cook times was 701 ms. CPU parameter
evaluation, graph scheduling and draw preparation can still occur.

The slowest two materials, Old Painted Planks (3,911 ms) and Metal 003
(3,885 ms), both call Wood Fibers 2. In an isolated test its FX-Map 7
took 3,501 ms at 1024 × 256 and 2,604 ms at 256 × 64, medians over
seeds 18, 19 and 20. Both sizes read back 89,664,192 bytes per seed.
A complete four-way tree through depth ten needs 1,398,101 visits.
With 8,192 visits per block, traversal reads 171 blocks of 8,193 records
including the header. Each record occupies 64 bytes. Compiling this program
once still leaves all 171 transfers and the host work for draw ordering.
Check visit count and transfer volume alongside the visible node count.

In separate 2K controls, disable only the Wood Fibers 2 instance and run
the same seeds. Restore the instance and repeat. Old Painted Planks took
1,223 ms disabled and 4,000 ms enabled. Metal 003 took 606 ms disabled
and 3,829 ms enabled. Disabling the instance changes the image and downstream
work, including one host filter in each material. The final channel means
after restoring it matched the original sweep at each seed.

### Parallel traversal of regular quadrant trees

For a complete tree of depth 5 through 10, each non-leaf must point all four
slots at the same next node. Shared mutable scopes exclude this path. One
64-lane workgroup evaluates four levels (85 visits) and replays its ancestor
path for seed and position. Only the first descendant writes each ancestor.
Depth-first offsets and pending sibling counts are derived from the base-four
path. GPU scheduling can then vary without changing compositing order.

Compare the parallel records with the serial GPU traversal across block
boundaries. Check routing depth, pending siblings, node identity and every
word of an emitted draw. Exercise random branch offsets and reject a job one
visit short of its budget. Wood Fibers 2 now takes 32 traversal blocks and
reads back 89,485,312 bytes at depth ten. The number of waits falls while
almost all the draw data still crosses the device boundary.

In a separate Wood Fibers 2 replay at 1024 × 512, FX-Map 7 ran at 1024 × 256.
For seeds 18, 19 and 20, median node time fell from 3,459 to 2,746 ms.
The accumulated submit-to-host interval fell from 846 to 78 ms. It includes
synchronization and transfers. No device-only timer was available. Uploads
held at 377,738,928 bytes. The host still processes visits and prepares
ordered stamp and tile lists for the rasterizer. Profile that stage separately
before attributing all remaining time to either processor.

| Full material, 2K | Before this change | Parallel traversal and program sharing |
| --- | ---: | ---: |
| Old Painted Planks | 3,346 ms | 2,972 ms |
| Metal 003 | 3,335 ms | 3,143 ms |
| Bricks 001 | 796 ms | 684 ms |

These are local GPU builds on the same PR branch. Both include the earlier
parameter changes. The metric is median editor cook time for seeds 17, 18
and 19 on RTX 5090, Vulkan, eight Rayon threads, 2,032 MiB host cache,
displacement and tessellation enabled. All instances were active. The size
change and first open are excluded. Channel means and sizes matched for every
seed. A separate pixel comparison is required to establish full image parity.

### Keeping the drawing data on the GPU

The parallel traversal still spent most of its time preparing the next pass.
A diagnostic build timed the 341 host batches in Wood Fibers 2, FX-Map 7
at 1024 × 256. Packing the CPU stamp descriptors took about 1.5 s per cook.
Populating tile lists took about 0.18 s. Checking order took only a few
milliseconds. These timers add overhead. Use the uninstrumented builds below
for the performance comparison.

For eligible regular grayscale trees, keep one traversal block on device.
Project the aligned stamps and their periodic copies there. Assign the
covered 8 × 8 tiles using unordered chains. Each tile workgroup turns the
record IDs into a bit set and visits set bits in ascending depth-first order.
This preserves the order of F32 additions regardless of GPU scheduling.
Accumulate across blocks at full precision and convert once at the end.
The host checks four words for failure, extra copies, sample cost and
completion. Reject an incomplete block or an exhausted pool. The previous
planner remains available when the resident job cannot run.

The current path requires a full unit window, power-of-two dimensions from
64 to 4096, one procedural shape and blend, fixed positive integer stamp
sizes and no rotation or image inputs. The first draw must be at depth
seven or later. Additive trees also require depth ten to rule out special
subtree orders. Keep the general planner for other graphs. Test additions
against the host-planned GPU raster for every pixel, including wrapped copies,
subpixel stamps, maximum blends and final precision conversion.

| Full material, 2K | Parallel traversal | Resident planning | Median upload, MiB | Median readback, MiB |
| --- | ---: | ---: | ---: | ---: |
| Old Painted Planks | 2,972 ms | 985 ms | 545.1 to 184.8 | 131.1 to 45.7 |
| Metal 003 | 3,143 ms | 485 ms | 437.3 to 67.0 | 105.8 to 20.5 |
| Bricks 001 | 684 ms | 727 ms | 89.8 to 89.8 | 25.1 to 25.1 |

Same local GPU setup and seed medians as above. Bricks 001 was a control.
Repeating in new, previous, previous, new order produced medians of 694 ms
for the previous build and 703 ms for the new build over six changes each.
The ranges overlap. Each run retained the same output dimensions and means
and reported no host image operations. Neither statistic proves pixel parity.

Separately, FX-Map 7 at 1024 × 256 took 11.9 ms versus 2,746 ms for the
previous planner. Its median upload fell from 377,738,928 to 3,616 bytes
and its readback from 89,485,312 to 16 bytes. A local replay of this graph
compared all 262,144 pixels per seed on the two GPU paths for seeds 18
and 20 at U16 and seed 19 at F32. All matched bit for bit. Do not extrapolate
this result to CPU parity or to every material.

After adding in-shader budget checks, the final local verification repeated
the same seeds and sizes. The full 2K medians were 962 ms for Old Painted
Planks, 518 ms for Metal 003 and 704 ms for Bricks 001. The isolated FX-Map
median was 10.7 ms. The same three pixel comparisons passed again. Keep the
two series separate to show run-to-run variation.

## How the editor chooses images

The native GPU editor in both automatic and forced mode ranks inputs, bitmaps, graph instances, branches with at
least two distinct consumers and immediate inputs to selected or edited nodes. The
identity of a sample material or node never affects the decision. For Bricks, inspect
Moisture Noise, BnW Spots 2, Warp 4, Fractal Sum Base and Blend 122 as examples.

The initial heuristic estimates reconstruction time using available device timing,
otherwise measured node time or previous scheduling time for a hit. It divides shared
upstream cost among active edges and stops propagating through completed retained
inputs. Higher fan-out increases the weight logarithmically. Immediate inputs to an
edit or selection receive an extra weight for the next slider change. Divide by the
actual device plane bytes. Evict the lowest scores until the optional images fit.
The estimate depends on execution order and timing. It does not measure future edit
probability or guarantee an optimal set. Keep those assumptions visible when tuning.

Inputs one edge before a shared material output can use spare space. Follow
output and reroute aliases to find the producer. Keep this speculative set
separate from edited inputs. A trial that gave both the same weight displaced
useful images at 128 MiB. The revised policy admits a speculative plane only
when it fits, evicts it first and keeps charging its rebuild cost downstream.

In a 2K desktop comparison at seed 17, set Levels 138's low output to 0.13,
then 0.29 and restore it. With 5,907 MiB available to the optional cache,
the first edit used 15 GPU operations versus 21 before. Subsequent edits used
15 on both builds. The cache after the seed used 512 MiB versus 464 MiB.
The next edit to Blend 126 still needed 23 operations on both builds.
The separate 128 MiB probe showed no consistent improvement. The first edit
varied with eviction order. Keep adapter memory readings and the preceding
preview's budget alongside the results.

The [budget](../../crates/eval/src/preview_cache/budget.rs) reserves 768 MiB plus four
full-size RGBA32F working images. Optional graph storage gets at most one third of
remaining free space and one fifth of total memory above 3 GiB. Clamp both at zero.
These values are starting heuristics. Retained uploads and reusable scratch share
a separate allowance of one eighth of the preview budget. Check the effective
upload limit when profiling. Required images, small cards, active work and
allocator reservations have separate lifetimes.

### Missing adapter readings during a 4K edit

A temporarily unavailable VRAM sample can coincide with a large allocator
reservation. The small-adapter fallback can then reach zero. Keep retention
and admission separate. While a reading is missing, only identical, reused
planes may keep their previous charge above the fallback. Fresh pressure,
including a valid zero allowance, still wins. The scratch pool follows the
admission limit. Never let a discarded plane fund a replacement from stale
headroom.

In Bricks 001 at 4096 × 4096, the second Blend 126 edit had previously taken
2,214 ms with 18 hits and 612 GPU operations. In a targeted run with the
retention guard, all 144 retirement checks lacked a fresh reading. The same
edit took 74 ms with 136 hits and 17 operations. These are individual runs.
Use a simulated missing sample and an explicit low-memory reading to test
correctness independently of driver timing.

### Regression checks from the review of #418

- Reduce free memory during a cook. Keep a plane charged until its last optional
  owner releases it. If thumbnail generation fails, skip that plane and continue
  eviction. Report the excess even when the effective budget reaches zero.
- Hold a sampled scalar after dropping the graph. In forced GPU mode the scalar
  must release the sampled texture. A captured CPU retry can keep that entire
  branch alive outside the budget.
- Change an exposed argument or caller image while keeping the document fixed.
  Compare against a fresh cook and replay a thumbnail from the previous revision.
- Display an F16 or F32 FX-Map, sample one pixel and compact the card. RGBA float
  planes use four words per pixel. Reinterpreting them as two packed words
  corrupts colors. Only the requested texel needs to cross to the host.
- Replace several 4K maps together. Drop obsolete map textures before creating
  any replacements. Save during a render and check that export retains the frame
  visible at the click while the editor continues to respond.
- Run a short blur, cancel an in-flight readback and retry on the shared device.
  Submission completion and map callback delivery can occur on different threads.

The [sampler](../../crates/render/src/compute/preview_memory.rs) runs off the UI
thread. It matches NVIDIA PCI device IDs through the system GPU utility on Windows
and Linux, and AMD device IDs through Linux sysfs. For identical adapters use the
lower reading. Missing or expired telemetry at cook start uses a conservative estimate
based on the allocator reservation and caps optional graph images at 128 MiB.
A storage binding limit cannot tell us available memory. Recheck pressure during work
and on existing editor frames. A lower budget can discard optional planes between edits.
This is a best-effort policy. Confirm actual peak residency on a 4 GiB adapter before
claiming support there.

## Paths and evidence worth preserving

- The forced GPU path drops CPU retry closures. Automatic mode preserves recovery
  through shared lazy host results with weak references to device planes. Queue
  cancellation must keep the submission fence until pending work completes. Check an unsupported operation,
  a driver error, cancellation and re-entry. Keep the CPU implementation as the
  independent output reference.
- FX-Map control, image reads and rasterization need separate route checks. Record
  ordering, seed, nested calls, input image identity, overlay order, precision and
  tiling. The host still prepares shaders and work lists. A graph instance reported
  as CPU can contain GPU filters. A dispatch count alone cannot show transfer cost.
- Packed host U8 and U16 inputs to compatible material passes use a quarter and half
  of float channel storage respectively, before word padding. Check gray, color,
  masks, odd widths, actual backing precision, normalized rounding and reuse of older
  float uploads. Blur, warp and atlas inputs can still use floats. Avoid blanket
  conversion of intermediate values to half precision.
- Small edits and seed changes answer different questions. On the earlier Bricks
  run a Warp 4 edit needed 98 evaluations after compaction versus 69 before. Its
  4K cook still fell from 2.00 s to 1.75 s. Measure elapsed time and retained bytes
  alongside hit counts. Track cold, warm and repeated edits separately.
- A low interactive resolution can change sampling, filtering and absolute-size
  subgraphs. Compare against a reference at **each** size. Verify final full-resolution
  export independently. Future tiled baking needs explicit handling of neighborhoods,
  wrap boundaries, displacement, FX-Map stamps and global reductions. No tiled editor
  execution was assumed in these observations.

## FX-Map lessons for a refactor

The [traversal generator](../../crates/nodes/src/pattern/gpu_traversal.rs) derives
stack storage from the graph. The device carries traversal state across dispatches.
Splitting a deep graph into independent roots can change the random stream, the
variables inherited by children and the order in which stamps overlap. Keep routing
visits even when they emit no shape. For streamed accumulation, preserve unsaturated
values across batches until the operation's specified conversion point.

The [device traversal](../../crates/render/src/compute/fx_map_traversal_device.rs)
uses sampled image slots and their actual formats. It still reads blocks of draw
records back to the host. Distinguish those bytes from image downloads. If the
pipeline changes, account for the original source image, function inputs, atlas,
records and raster output independently. A smaller host transfer can coexist with
higher device copy traffic. Count both.

Replay the [device tests](../../crates/render/src/compute/fx_map_device.test.rs)
for a branch reading resident image properties, a loop feeding a later property,
a deep traversal split across dispatches, overlapping branches sharing random draws
and streamed unsaturated accumulation. Include empty and rectangular images. For
shader reuse, vary constants and input identity independently of program structure.
A reusable program cannot authorize reuse of pixels from another graph revision.

## Finding remaining host work in a preview

Inspect `session.inspect` after the editor publishes a cook. Read
`previewWork.hostImageOperations` by definition, including nested graphs. A graph
instance, a disabled node or a connected output can forward a device plane without
dispatching its own shader. Counting every row marked `cpu` in the tree overstates
the cost of these bridges. Cached nodes do no new image work. Look at
`previewWork.gpuOperations`, `dispatches`, `inputUploadBytes` and `readbackBytes`
alongside the host counts. One filter can issue several dispatches.

An empty host image count does not establish zero CPU time or zero transfers.
Host graph scheduling, input decoding, shader setup, some value expressions and
FX-Map draw records still matter. Counted bytes cover the instrumented operations.
Check publication, thumbnails and display transfers separately. Test normalized
inputs and floating-point inputs independently. Keep the CPU reference for
unsupported formats, resource limits and unavailable devices.

For mixed resolutions, determine which sampler the node uses before sharing code.
A decoded linear bitmap or SVG uses continuous weights. A stored bitmap can have
multiple rounded intermediate levels. A Curve or Gradient Map can amplify a one-bit
change in a resized input into a different table tap. Test both a 2 by 2 enlargement
and a 3 to 1 box reduction across adjacent black and white stops. Include aliased
inputs, grayscale against color, transparency with hidden RGB and odd dimensions.
For Distance, compare equal-distance ties and wraparound with the same jump order.

## Parallel FX-Map iterations in Concrete 002

The partial 2K timing sweep on December 12 exposed an outlier in Concrete 002.
Tile Generator 12 places 140 by 120 shapes. Changing its column count from 14 to
140 increased the seed-17 cook by 3.29 seconds. Changing the output from 256 to
2048 pixels per side barely affected the time spent in the generator. This points
to placement count as the main cost. Individual node measurements include waits
for other GPU work and overlap, so adding them double-counts time.

Commit `84d553a5` distributes independent placements within one GPU workgroup.
This applies only to a root iteration with a single repeated leaf, no initial
child and no shared variable scopes. Each lane advances the same random sequence
by index and writes to the original record slot. Ordered compositing, bounded
readbacks and cancellation between blocks remain in place. Other graph shapes
keep the serial GPU traversal. The adapter test
`parallel_iterations_match_serial_draws_across_dispatches` compares the actual
records from both paths across multiple blocks.

[Replay Concrete 002](gpu-preview-replay.md#concrete-002-at-2k).
The final measured seed median was 1,283 ms at `b66d5e49`. A separate edit of
the column count from 70 to 140 took 213 ms after parallelization and 3,802 ms
before it. The generator alone accounted for 101 and 3,695 ms respectively.
The before and after builds also differ in review fixes. Use the complete
graph for performance claims.

## Reusing compiled programs across edits

Keep program storage separate from the preview image budget. The process shares
bounded caches for function instructions (16 MiB), FX-Map traversal templates
(8 MiB), GPU function programs (4 MiB) and pixel shader programs (2 MiB).
These are accounting limits for retained entries. An active cook can hold an
evicted entry until its last use. Device pipelines stay with their device.
Alternating pixel programs can reuse up to 32 compiled pipelines per device.

To test reuse, alternate two graphs and return to the first. Change seed, image
identity and uniform values independently. Confirm that the program is reused
where its structure permits and each execution reads the new bindings. Then
change an embedded literal, resolved call, input format or function body and
check the result against a fresh compilation. Include cache eviction with a live
borrower. Retaining an image or graph through the program cache would defeat
the last-reader release policy.

### Equivalent function graphs

After an exact cache miss, walk eligible pure expressions from their output in
operand order. Assign registers in evaluation order and map them back to the
caller's node IDs for type queries and diagnostics. This allows reordered
nodes, different editor IDs and disconnected nodes to share instructions.
Merge duplicate expressions only when the entire reachable graph uses constants,
getters and simple operations whose rounding is independent of reader counts.
Keep independent random draws, assignments, sampling, calls and control flow
on the exact cache path. Never reorder operands to improve the hit rate.

FX-Map traversal templates address nodes by their one-based storage slots.
Renumbering editor IDs consistently preserves the template. Changing which
child uses a slot must invalidate it because position affects the random seed.

## 12 December 2026 · Keeping FX-Map ordering and filter inputs on the device

The 2K editor replay uses a 256 → 2048 size change followed by seeds 17, 18
and 19, with an independent process for each graph. The three direct comparisons
use the previous Quadrants executable (`a3284bb89180`) and the updated executable
(`d426ff6786e4`). Both are GPU builds. Times are median `cookMs` over the seeds.
Readbacks cover instrumented graph operations. The two executable identifiers are
SHA-256 prefixes.

| Material | Previous (ms) | Updated (ms) | Previous readback (MiB) | Updated readback (MiB) |
| --- | ---: | ---: | ---: | ---: |
| Cardboard 001 | 1,628.5 | 1,130.7 | 57.06 | 41.06 |
| Concrete 002 | 1,130.3 | 858.9 | 56.70 | 51.37 |
| Road | 460.5 | 57.2 | 11.25 | 0.58 |

The channel means agreed on all four steps for these three graphs. The changes
below were measured together, so the timings cannot isolate
one optimization.

- Road uses depth-eight additive quadrant trees. The GPU counts periodic copies,
  computes the physical batch boundaries from the shared submission layouts, and
  orders each tile before adding contributions. Only a completion and budget
  record is read back on the resident path. A single-dispatch tree uses its
  workgroup ID directly. An earlier intermediate build using a shared cursor
  produced invalid visit records when different trees ran on the same device.
  Preserve the sequential multi-shape test and the bitwise host-planned comparison.
- Cardboard 001 and Concrete 002 each dropped from 24 to 12 directional blur
  operations at seed 17. A switch can omit an unselected normalized gray branch
  when the property probe can validate it. Preserve explicitly requested outputs,
  replay keys and the complete route when selection or image properties are uncertain.
- Reuse Levels tables by exact resolved curve parameters, including channel layout
  and signed zeros. Trim them with the device storage budget. Upload counters now
  include previously unreported table uploads. A waiting sibling can resume when
  the device is released, with a timed wait for cancellation.

Across all 36 materials, the median of the per-material 2K seed-change medians
fell from 700.8 ms on the earlier GPU sweep (`b66d5e49`) to 307.2 ms on the
measured build (SHA-256 prefix `d426ff6786e4`). This comparison spans multiple
optimizations. Each material ran once with three seed changes. Background
compilation overlapped some measurements. All 144 steps including resolution
changes reported zero CPU image operations and no node errors. The recorded
channel means matched the earlier sweep, which leaves pixel parity unverified.

Subsequent work on shallow trees, oblique projection and direct bitmap mip inputs
is outside this timing comparison. The resident route still has eligibility and
resource checks. General bitmap stamps can require host planning even when their
input, mip generation and rasterization stay on the GPU. Use transfer counters and
pixel comparisons alongside the CPU image-operation count.

## 13 December 2026 · Repeated stamps and filter parameters

A zero host image-operation count can still hide a draw-record round trip.
For a root Iterate with one repeated grayscale leaf, keep eligible bitmap and
analytic projections, periodic copies, tile lists and compositing on the GPU.
The host reads the iteration count (4 bytes) to schedule bounded blocks and a
final status (16 bytes). Image sampling uses the original plane and a separate
mip chain. Mixed draw ranks, multiple bitmap slots, color and unsupported
geometry can still use the general host planner. Preserve the comparison with
host-planned rasterization across more than one traversal block.

Concrete 002 at 2048 x 2048 used the same Windows Vulkan setup and seeds as the
previous sweep. With repeated bitmap draws, the three cooks took 892, 801 and
768 ms. The median fell from 859 to 801 ms and readback from 51.37 to 44.29 MiB
per cook. All nine output means matched at each step. This sample predates the
extension to repeated analytic shapes. The outer graph instance's backend label
does not identify the execution device of its children.

Uniform, HSL, normal, sharpen, dynamic gradient and grayscale conversion can
consume supported parameter programs directly in device settings. Stateful
programs and controls needed by host scheduling still require separate handling.
A blur may reuse its private upload or unpacked input after the final read.
Never overwrite a published plane. Avoiding one full float plane saves 16 MiB
for 2K grayscale or 64 MiB for 2K RGBA in eligible passes. Peak adapter memory
was not measured in this run.

## 13 December 2026 · Find related FX-Map graphs before specializing

A slow graph instance can include queue waits. Profile the referenced graph
alone at the inherited size, format, seed and exposed values. Check the transfer
counters of its child nodes before choosing a change. Then inspect all bundled
SBS graphs for the same eligibility condition. Group them by traversal shape,
first drawing level, blend and filtering rank, state shared between visits,
and whether a periodic copy can cover a pixel more than once. Keep the
eligibility check independent of graph names and node IDs.

A structural pass over 549 bundled SBS files found 306 pattern graphs. Following
the common quadrant path from each root reached 88 complete trees or leaves,
36 nonuniform branches, 176 iteration nodes and 6 switches. These counts describe
the source graphs. Actual device eligibility depends on the resolved inputs,
runtime values and GPU limits. Repeating a stateful branch in parallel can change
random draws or the value observed by the next iteration.

- Repeated copies of a large draw can overlap. Keep their order inside the draw
  and mark that draw once per tile. The same compositor handles small rotated
  copies and stores a wave's frequency in the space saved by packing its bounds.
- Small irregular quadrant trees can retain a single GPU traversal block when
  their draws share a supported rank. Reject an unfinished block. The root-child
  permutation for complete six-level trees does not apply to irregular branches.
- In sparse depth-eight trees, zero-opacity visits consume no batch capacity.
  Compute the offsets on the device and validate the submission ranges before
  using them. Other additive layouts can require different ordering rules.

At 2048 x 2048 on the same RTX 5090 Vulkan setup, Wood Fibers 1 alone went
from 905.6 to 26.4 ms (median of seeds 17, 18 and 19). Its FX-Map visits
349,525 nodes per seed. The isolated graph's readback fell from 22,370,816
bytes to 16 bytes, and median upload from 110,361,892 to 3,216 bytes.
In Concrete 002 the same instance went from 781 to 30 ms. The full graph
went from 801.4 to 246.1 ms, with 6.26 MiB of readback per seed. All nine
material channel means agreed with the previous build. This is a timing
comparison within the PR. The speedup includes changes to other FX-Maps.
The reference build included repeated bitmap draws. The updated build also
included repeated analytic shapes.

## 13 December 2026 · Coverage beyond the example sweep

A scan of the bundled sources found 40 distinct dynamic filter controls outside
base parameters. Graphs reachable from the 36 examples contained 29. They also
contained 9 of 731 pixel processor bodies and none of the 87 value processor
bodies. These are structural counts. The image counters cannot tell which
branches ran or whether a scalar instruction ran on the host.

- Keep a repeated grayscale leaf behind a switch on the device when the serial
  traversal fits in one block. The root count cannot predict how many visits
  the switch suppresses. Check completion before publishing the image and keep
  writes visible to later iterations.
- Keep the Levels input curve separate from normalized output endpoints when
  those endpoints come from functions. Preserve scalar luminance and apply the
  output range with a fused multiply-add. Blend modes above Divide can use
  opacity outside the slider range. Apply the same hard limits as the host.
- Round magnitude bounds outward for floor and ceiling. When a value program
  still needs host evaluation, count sample instructions per input. Independent
  one-off samples can fetch only their texels. Calls, loops and repeated reads
  of the same plane still need the conservative path.

The 2K comparison uses three seed changes per graph. The standalone Wood Fibers 1
baseline was 4,188.02 ms. The eight slowest remaining material rows were retimed
after the FX-Map changes, before the extensions above. All 24 seed changes
matched the previous sweep's output channel means and reported no host image
operations. The median of the 13 individual speedups was 73.73 times. This
selected set cannot predict the speedup across the full library.

## 13 December 2026 · Keeping value programs on the device

Thirteen of the 87 value processor bodies contained reachable image samples.
The graph in `normal_uncombine` reads two different images. Its linked
helpers, vector division and interpolation explain why testing subtraction
alone cannot establish coverage of the full asset.

- Select the device for graph producers independently of their pixel count.
  Wait for the shared device during contention. Only standalone filters that
  return host images retain a cold startup threshold.
- Bind resident inputs directly and prepare only referenced packed host
  images. Expand bounded, pure calls before computing the program key.
  Recheck divisor bounds when a uniform changes on a cached program.
- Measure transfers before reading the result for comparison. An adapter
  test using two different source images reported zero bytes uploaded and
  zero bytes downloaded by the value program. Its final scalar matched the
  CPU result exactly. The second test exercised sampled arithmetic. Neither
  test establishes end-to-end coverage of the bundled library.
- Remaining limits include mutable calls, loops, integer-valued outputs and
  divisors whose magnitude cannot be established at binding time. Trace
  value and image transfers separately when extending these paths.

## 2K normal-map parity and remaining coverage

Earlier GPU builds differed from the CPU reference at 4,276 of 4,194,304 pixels.
The maximum difference in one RGB channel was 0.00001526. Alpha matched. Commit
`71e5d450` corrected rounding in GPU normal reconstruction, including the square
root and division. On 2026-12-13, the original opt-in test
`worker_publishes_matching_mixed_previews_after_edit_and_undo` passed on the
RTX 5090 with Vulkan and the optimized verify profile. Both 2048 × 2048 output
arrays matched the CPU reference exactly on cold, warm, edit and undo. The test
still compares all stored samples. This result covers the mixed preview graph.

To repeat the check, set `MC_EDITOR_REPLAY_2K=1`, `MATERIALCRAFT_COMPUTE=gpu`
and `WGPU_BACKEND=vulkan`, then run
`cargo test --profile verify -p materialcraft-ui-egui --lib worker_publishes_matching_mixed_previews_after_edit_and_undo -- --ignored --nocapture`.

Track low-memory hardware, simultaneous editor and external GPU workloads, non-NVIDIA
drivers, full exported maps, linked multi-graph projects, and device recovery separately.
The original native UI suite also had six failures reproduced on the dependency-only
baseline `af63c629`. Recheck these when touching the corresponding paths.

- `properties::input::tests::a_tenth_step_shows_one_decimal_in_a_vector_slider`
- `properties::input::tests::exposed_sliders_apply_step_and_allow_values_outside_soft_limits`
- `properties::node::tests::a_parameter_slider_shows_the_decimals_of_its_step`
- `properties::node::tests::instance_properties_show_current_source_values_and_local_overrides`
- `numeric_input::a_negative_decimal_can_be_typed_across_frames`
- `view2d::select_output_switches_between_the_graph_outputs`
