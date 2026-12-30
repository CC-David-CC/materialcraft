# Replaying GPU editor changes

Pair this procedure with the [decision history](gpu-preview-history.md). Use one
revision per build and keep the original binary until output verification finishes.
The [control protocol](../control-protocol.md) describes the native connection and
the meaning of each command. A headless cook and an interactive preview have different
owners, readbacks and completion boundaries.

## Baselines and setup

The December 2026 measurements used a Windows desktop with an RTX 5090. The comparison
for the budget work starts at `6c952c0a`, which already releases non-strategic images.
The later native editor uses the same bundled assets. Build both revisions with
`cargo build --locked --profile verify -p materialcraft`. The measurements used the
optimized verification profile, incremental compilation and rust-lld on Windows.
Repeat with release packaging before making release claims. Record compiler, driver,
device, backend, worker count, power state, other GPU users and any build activity.
Run one material at a time after the builds finish.

1. Launch a fresh native process with isolated preferences (`MATERIALCRAFT_NO_PREFS=1`),
   `MATERIALCRAFT_COMPUTE=gpu`, a private control connection and the same SBS root.
   Leave the worker count and backend at their normal defaults for this matrix.
   Record the actual route. Separately test automatic routing and the CPU oracle.
2. Wait for the window and control server, then open the sample through `file.open`.
   Earlier isolated Windows starts with a material on the command line occasionally
   failed at surface configuration. Track launch problems separately from cook times.
3. Set `session.resources` with `cacheMib` of 2032 for the host history. Reset through
   `graph.size` to 256 × 256, wait for idle, then change to the target square size
   using `width` and `height`. Some fixed-size work can remain cached. This is the
   first target-size cook of the sequence, separate from opening the file.
4. Verify the node definition and that no function or binding overrides opacity.
   Send three separate `graph.node.param` commands with the listed node ID, parameter
   `opacity`, and values 0.45, 0.70 and 0.55, in that order. Wait after each change.
   Check that at least one final output actually changed. Re-identify the equivalent
   node if the sample changes and record the asset revision.
5. Repeat each size with the dynamic allowance and a second time with
   `MATERIALCRAFT_GPU_CACHE_MIB=192`. Use zero for the Bricks 2K pressure control.
   Unset the variable for the unrestricted run. A low cap exercises eviction while
   keeping the same device. Real low-memory testing also needs a smaller adapter and
   competing workloads. Record both normal and shared-memory residency when available.

| Bundled file under `assets/sbs/materials/pbr/` | Nodes | Blend ID | Sizes |
| --- | ---: | ---: | --- |
| `classic_brown_concrete.mcraft` | 41 | 4 | 1024², 2048² |
| `bricks_001.mcraft` | 144 | 126 | 1024², 2048² |
| `concrete_005.mcraft` | 194 | 153 | 1024², 2048² |

Example payload for `command.run` on Bricks

```json
{"id":"graph.node.param","params":{"id":126,"param":"opacity","value":0.45}}
```

## Boundaries and acceptance

- Time from command submission to the first of three consecutive idle `ui.inspect`
  polls about 50 ms apart. Require no cooking, no cook progress and no busy 3D renderer.
  Record visible frame latency independently if available. A poll can miss a short event.
- Only then call `session.inspect`. Save `cookMs`, graph and channel errors, sizes,
  means, backend counts and `previewDeviceImages`. Measure inspection separately.
  Exact means can reconstruct dropped images and cause readback. Repeat without
  inspection between edits when measuring uninterrupted dragging or viewport response.
- Normalize JSON object keys and live node IDs to the same type. Compare the union
  of IDs, reject missing results and null means, and confirm the same changed output
  set. An early harness compared string and integer IDs and falsely counted 288
  differences for a 144-node graph.
- Require optional bytes at or below the reported allowance, with zero optional
  planes at zero budget. Track the distinct published total separately. Measure
  process dedicated memory and whole-adapter use with a time series including
  idle and peak. Sampling can miss transient peaks. Report unavailable counters.
- Compare complete exported pixel arrays and channel metadata to the CPU reference
  for precision-sensitive changes. Means and matching screenshot regions are useful
  smoke checks. They cannot establish full-image equality. Capture the accessibility
  tree together with each UI screenshot.
- Preserve individual samples and outliers. Compare matched repetitions with warm-up,
  alternate baseline and candidate order and control competing loads before attributing
  a performance change. Timing observations below are descriptive, never test thresholds.

## Additional regression sequences

| Case | Replay | What to verify |
| --- | --- | --- |
| Early edit and wiring | Bricks, Warp 4 intensity 0.065. Create an HSL node downstream of 93, route it to 99, undo, remove and insert a routing dot. | Unrelated branches stay reusable. Undo restores the previous output. A routing dot preserves pixels. |
| Card recovery | Show 126, 3, 126 and 99 in the 2D view. Test a nonzero port on an instance. | The selected output becomes full resolution. Re-requesting a previously compacted image returns the correct source and port. |
| Resize and seed | Bricks 2K, then 4K. At 4K change seed 0, 18, 19, 20, 18, then return to 2K. | Verify each change, channel presence, color and subsequent edits. Track old and new graph overlap and pressure between consecutive changes. |
| Lifetime | Cancel during submission, edit again, replace the document, then open a linked graph with an updated dependency. | No stale completion can replace a newer result. Real library edits invalidate dependent branches. |
| Viewport cost | Repeat the same seeds with displacement on and off, then with the canvas empty and populated. | Split cook, camera-only, preview drawing and library work. Moving nodes offscreen leaves their graph dependencies intact. |

Run the relevant normal tests and the device-only cases with a real adapter. The
following commands target the verification profile used in this record.

```sh
cargo test --locked --profile verify -p materialcraft-nodes -p materialcraft-eval -p materialcraft-engine -p materialcraft-render
cargo test --locked --profile verify -p materialcraft-render --lib -- --ignored --test-threads=1
cargo test --locked --profile verify -p materialcraft-ui-egui --lib -- thumb cook:: view2d::device_display
```

For the [known normal-map comparison](gpu-preview-history.md#open-regressions-and-coverage),
set `MATERIALCRAFT_COMPUTE=gpu` and `MC_EDITOR_REPLAY_2K=1` and run the UI library
test with `-- --ignored worker_publishes_matching_mixed_previews_after_edit_and_undo`.
Its failure can print full image arrays. Keep those out of source control.

## Concrete 002 at 2K

Use the same native editor setup as the Bricks seed test. Open
`assets/sbs/materials/pbr/concrete_002.mcraft` after startup, enable displacement
and tessellation, use eight Rayon workers and a 2032 MiB host history, and
switch from 256 to 2048 pixels per side. Set seeds 17, 18 and 19 in order.
Wait for idle and inspect after each change. Each row gives the three raw
`cookMs` readings and their median in milliseconds. Opening the file, the
size change and inspection are excluded.

| Windows, RTX 5090, Vulkan, verify | Seed 17 | Seed 18 | Seed 19 | Median |
| --- | ---: | ---: | ---: | ---: |
| Before this PR, `af63c629` | 15,432.295 | 15,591.131 | 15,354.152 | 15,432.295 |
| Local sweep build on `accbfdd9`, serial traversal | 5,992.202 | 5,899.076 | 6,017.217 | 5,992.202 |
| Reviewed changes and parallel iterations, `b66d5e49` | 1,283.448 | 1,265.386 | 1,488.864 | 1,283.448 |

The middle build includes local changes and cannot be reproduced by checking
out `accbfdd9` alone. The final median is 12.02 times faster than the original
baseline and 4.67 times faster than the local sweep build. The final build
reported no host image operations or node errors. The same seven of nine
outputs changed on each seed. All nine output means agreed across the two
development builds. This summary does not establish pixel equality.

For a separate placement test, start at seed 17 and set `Nb_X` on node 12
to 14, 70 and 140. Leave `Nb_Y` at 120. After each edit set seed 18 and
then seed 17. Check the original output after restoring 140 columns.
The original timing comparison stopped at 18 complete pairs before the
parallel change. Six older runs contained graph errors. Keep those out of
speedup aggregates and keep this targeted rerun separate from that sweep.
The [GPU-only follow-up](gpu-preview-history.md#program-reuse-and-its-limits)
uses one PR build across 36 materials. It cannot establish a speedup relative
to the base revision.

## Before and after PR 418, 12 December 2026

The dependency-only baseline `af63c629` is #400 with the same craft-libs pin
as the GPU changes. Compare the original readings from that build with the
latest measured engine, `59eb5416`. The later editor default in `d5df1a42`
changes how a new view starts. Explicitly enable displacement on both sides
to match this sequence. The 2K updated run is the same one used in the
within-PR comparison below. No 4K run of the dependency-only baseline was
available for this table.

| Bricks 001 · 144 nodes | 1K before → updated (ms) | Speedup | 2K before → updated (ms) | Speedup |
| --- | ---: | ---: | ---: | ---: |
| Change seed | 3,765 → **679** | 5.54× | 10,945 → **686** | 15.95× |
| Warp #4 intensity | 1,177 → **185** | 6.37× | 4,886 → **207** | **23.62×** |
| Blend #126 opacity | 193 → **43** | 4.52× | 791 → **51** | 15.57× |

The [paired Bricks samples](bricks-418.jsonl) include the
initial size cook and the nine edits at each resolution. Each row pairs the
original and updated readings for the same command. Only the three edits of
each type contribute to its median. Speedups use unrounded medians. Reproduce
these with the sequence below, using 1024² or 2048². The same output IDs
changed at every step. The largest absolute difference across the six material
channel means was 0.000000418 or less. This is a summary check. The exact
normal-map comparison remains open.

The earlier `34de3e00` run measured a 25.5× improvement for Blend at 2K.
Keep that number tied to that revision. The best current ratio is 23.62× for
Warp. The archived and updated samples were recorded in separate sessions,
so small timing differences deserve a paired rerun before drawing conclusions.

## Node coverage and program reuse, 12 December 2026

Compare the earlier PR revision `6816b03d` with `59eb5416`. Both build on the
same dependency pin. This comparison measures all changes between the two
revisions together. A program cache hit alone cannot explain the difference.

Use the Windows setup above with Vulkan, an RTX 5090 (driver 617.14), the
optimized `verify` profile, eight Rayon workers and a dynamic GPU budget.
Run one fresh process per material and size. For these pairs explicitly set
`view.3d` with `{"displacement":true}` and keep tessellation active. The new
editor default is off. Check the effective setting through `session.inspect`.
Start at 256² and switch to the target size. Set the graph seed to 17, 18 and
19, then edit Blend opacity as above. On Bricks, follow with Warp #4 intensity
0.065, 0.12 and 0.085. Keep the sequence intact. Inspect after each completed
cook. The first target-size cook and inspection are excluded from the medians.

Each cell reports the median of three `cookMs` readings, rounded to milliseconds.
Ratios use the unrounded medians. Startup, UI latency and full exports are outside
this measurement. The [78 recorded samples](gpu-preview-418.jsonl)
include the first target-size cook, edits, published memory, cache hits and
output checks. The same three source files are identified under Input fingerprints.

| Material | Resolution | Edit | Previous (ms) | Updated (ms) | Change |
| --- | ---: | --- | ---: | ---: | ---: |
| Bricks 001 | 2K | Seed | 1,177 | **686** | 1.72× faster |
| Bricks 001 | 2K | Warp #4 | 673 | **207** | 3.25× faster |
| Bricks 001 | 2K | Blend #126 | 41 | 51 | 10 ms slower |
| Bricks 001 | 4K | Seed | 4,603 | **2,218** | 2.08× faster |
| Bricks 001 | 4K | Warp #4 | 2,418 | **477** | 5.07× faster |
| Bricks 001 | 4K | Blend #126 | 63 | 76 | 13 ms slower |
| Classic Brown Concrete | 2K | Seed | 1,793 | **573** | 3.13× faster |
| Classic Brown Concrete | 2K | Blend #4 | 49 | 48 | 1 ms faster |
| Concrete 005 | 2K | Seed | 2,716 | **1,494** | 1.82× faster |
| Concrete 005 | 2K | Blend #153 | 312 | **110** | 2.83× faster |

Across the 34 matched steps the node means, material channel means and sets of
changed outputs agreed. No node failed. All 44 updated samples including the extra run reported
an empty `hostImageOperations` map. Bricks at 4K with seed 18 still recorded
1,304 compute dispatches and 27,230,272 readback bytes. A clean host-image
count can coexist with draw-record transfers and CPU preparation.

The sample digest is SHA-256 over the UTF-8 JSON pair of node means keyed by
node ID and material means keyed by channel, with sorted keys and compact
separators. A matching digest covers these summaries only. Keep the exact
pixel comparisons and the outstanding normal-map failure separate.

### Displacement and memory at 4K

Repeat the Bricks sequence on `59eb5416` with `{"displacement":false}`.
The seed median was 2,300 ms, Warp 355 ms and Blend 243 ms. The Blend samples
were 243, 2,108 and 133 ms. The first edit published a zero optional cache
allowance. The second reused 18 nodes, compared with 136 in the corresponding
displaced run. The third again reused 136. A zero allowance also appeared
on two seed edits with displacement enabled. Investigate driver reading age,
available memory and cache state together before attributing a timing change
to the viewport. The runs do not isolate the cost of mesh subdivision.

NVML sampled total adapter memory at roughly 50 ms intervals. Below are the
initial reading and highest sampled value during target-size and edit cooks.
The adapter is shared. These numbers include other applications, omit inspection
between edits and can miss brief peaks.

| Revision | Displacement | Initial GiB | Highest sampled GiB |
| --- | --- | ---: | ---: |
| `6816b03d` | On | 9.56 | 17.70 |
| `59eb5416` | On | 9.58 | 17.44 |
| `59eb5416` | Off | 9.59 | 17.83 |

## Earlier measurements and what they changed

These rows come from different stages of the work. Compare each pair within its
own run. The whole-adapter readings include other applications.

| Native Bricks workload | Before | After | Evidence and limits |
| --- | ---: | ---: | --- |
| 2K GPU filter migration, median cook | 3.85 s | 1.19 s | Seeds 17, 18 and 19, eight Rayon threads, displacement active. Median to first new frame fell from 4.57 to 1.95 s. |
| 2K separate seed-20 cook, uploads and readbacks | 1078 / 1107 MiB | 329 / 511 MiB | GPU copies also fell from 296 to 17 MiB. All 35 FX-Map operations used the GPU. A follow-up cook with no dispatches still read back 208 MiB for nine outputs. |
| 2K new seeds, 256 versus 2048 MiB host history | 1.46 s | 1.44 s | Median visible time. Repeated seeds took 1.42 versus 1.09 s in a small sample. Raising history alone provided little benefit for new seeds. |
| 2K displacement on versus off | 1.22 s | 1.26 s | Median cook. Time to image fell from 1.92 to 1.61 s. Camera-only rendering fell from 13.7 to 2.1 ms. Emptying the canvas showed no corresponding edit win. |
| 4K seed 0 to 18, before and after stale plane release | 18.10 s | 4.82 s | Single cooks. Adapter peaks 30,691 and 22,979 MiB. The latter run overlapped engine tests. |
| 4K published graph after selective caching | 9.02 GiB | 2.63 GiB | 94 of 144 nodes retained only cards. The edit sequence including inspections peaked at 18.97 versus 9.14 GiB of sampled dedicated process memory. |
| 4K second Blend 126 edit | 104 ms | 79 ms | Cook time. Command to idle 443 versus 342 ms. Separate inspection cost 766 ms after the change. |
| Four 4K seed edits after selective caching | 4.78–5.06 s | 3.29–3.61 s | Time to idle. Highest sampled dedicated process memory during seed changes fell from 12.97 to 7.14 GiB. Final 4K and 2K means and two viewport regions matched. |

## Budget measurements, 12 December 2026

The [individual samples](gpu-cache-samples.jsonl) cover the target
size change and three opacity changes per process. Each line contains a SHA-256
digest of the map from string node IDs to mean arrays, serialized as compact JSON
with keys sorted lexicographically. The files came from the bundled materials above.
The earlier control is `6c952c0a`. The updated editor is `34de3e00`. The native
test build's executable SHA-256 was
`46936a354f7c138c8e75cabc616a5ac0312b0411e1a8c6257319d54131a013e0`.

Each cell shows **previous / dynamic / 192 MiB**. The first target-size cook is a
single observation. The edit columns are medians over the three edits. Published
MiB counts distinct device images after the last edit, including cards and required
outputs. Values come from the same material and resolution in each comparison.

| Material | Size | First cook ms | Edit cook ms | Edit to idle ms | Published MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| Classic Brown Concrete | 1024² | 341.7 / 350.1 / 371.7 | 44.8 / 45.0 / 50.2 | 220.9 / 234.3 / 228.5 | 95.4 / 95.4 / 95.4 |
| Classic Brown Concrete | 2048² | 1463.0 / 1295.4 / 1336.8 | 50.8 / 44.9 / 48.0 | 290.2 / 277.5 / 223.1 | 380.4 / 380.4 / 332.4 |
| Bricks 001 | 1024² | 1205.2 / 753.0 / 810.5 | 43.4 / 42.1 / 44.4 | 267.8 / 257.3 / 294.0 | 183.2 / 183.2 / 183.2 |
| Bricks 001 | 2048² | 825.1 / 851.5 / 763.8 | 45.6 / 47.7 / 53.4 | 281.0 / 281.7 / 277.3 | 723.2 / 723.2 / 371.0 |
| Concrete 005 | 1024² | 1131.1 / 1135.3 / 1186.4 | 151.2 / 150.5 / 144.8 | 802.8 / 749.9 / 702.5 | 246.4 / 246.4 / 234.5 |
| Concrete 005 | 2048² | 2365.5 / 2547.5 / 2574.3 | 220.9 / 238.5 / 301.5 | 858.9 / 842.5 / 913.8 | 973.9 / 973.9 / 353.3 |

Both candidate runs matched all 3,032 reference node means and changed outputs
per matrix. Bricks 2K at zero optional storage had 212.6 MiB of published images,
a median edit cook of 703.5 ms and 890.3 ms to idle. All 576 additional means
matched. All measured cases completed without node errors.

At 192 MiB, Bricks 2K retained 13 optional planes after the third edit, compared
with 34 under the dynamic allowance. The first constrained edit cost 91.2 ms.
The next two took 49.7 and 53.4 ms as inputs to the current edit became available.
Concrete 005 at 2K saved more memory but paid a higher reconstruction cost.
The unrestricted run retained as much published image data as the prior build.
An abundant-memory run alone would have missed the pressure behavior.

These single-process sequences do not establish a general speedup. Some first
target-size cooks ran slower at 1K than 2K on the earlier build. Startup, driver
warm-up, background load and sampling cadence can dominate. A 192 MiB cap does
not simulate a physical 4 GiB device's bandwidth, driver or total working set.

### Verification on the budget revision

The verification run passed 1,061 ordinary tests across Nodes, Eval, Engine and
Render, 33 explicit GPU tests and 46 targeted UI tests. Formatting, Clippy, layering
and WebAssembly checks passed. The full UI suite was outside this run. The separate
2K GPU normal-map comparison still failed. The two emitted pixel arrays each matched
their corresponding hash from the earlier GPU builds. See the [failure record](gpu-preview-history.md#open-regressions-and-coverage).

With zero optional storage, selecting 126, 3, 126 and 99 recovered each full image.
The 2D view of 126 matched the earlier selective build on both visits in the sampled
538 × 268 region at (786, 609) of a 1600 × 960 window. The optional plane count and
bytes stayed at zero. This check covers the displayed region only.

### Input fingerprints

- `classic_brown_concrete.sbs` SHA-256 `c8d9481b7a3ce14760389ebd69bc1d549af11464e90192cb5c21425706c5072b`
- `bricks_001.sbs` SHA-256 `15c126763ced49d3e71fe357e0d5c4b7c15baa8302e6645d9e4c2e43a4dd639d`
- `concrete_005.sbs` SHA-256 `78710df639c28ca7444c5b57e17bf3bc3e8241564a74aa367766af6c941c4fe8`
