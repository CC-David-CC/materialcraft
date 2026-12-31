# Integration tests and CI

The engine and UI group their ordinary integration tests in one `it` executable
per crate. Each feature keeps its own helpers and tests, and a crate's
dependencies link once for the group.
When adding a file under `tests/it/`, register it with `mod name;` in that
folder's `main.rs` so Cargo runs it.

Run a feature module by passing its name as a test filter.

```sh
cargo test -p materialcraft-engine --test it graph_edit::
```

The `verify` profile runs the workspace tests and doctests with a faster
optimized build.

```sh
cargo test --workspace --profile verify
```

`verify` inherits the release profile's optimization level and runtime checks, but
uses 16 codegen units and `lto = false`. Cargo retains thin LTO within each crate
without repeating cross-crate LTO for every test executable. The existing test
selection and ignore attributes still apply. Keep the target directory between
runs so Cargo can reuse unchanged build artifacts.

Compile the application and test binaries together when the verification also
needs the apps.

```sh
cargo build --workspace --bins --tests --profile verify
cargo test --workspace --profile verify
```

Use `verify` for local verification and `--release` for release validation and
performance measurements.

The native GPU editor replays compare CPU, GPU and automatic routing across
graph sizes and device memory budgets. The reports record the route, hardware,
work counts and output checks. [Optimization results](optimization/README.md) · [GPU editor replay](optimization/gpu-preview-replay.md)

The repository instructions give commands for the engine checks. [AGENTS.md](../AGENTS.md)
Tests in the shared executable can run concurrently across modules. Give each test
its own temporary paths and keep process-wide settings out of that group.

CI uses the shared gate workflow on Linux and Windows. Per platform, a lint
leg (`cargo xtask ci --lint`) runs formatting, layering, Clippy and isolated
per-package WebAssembly checks beside five duration-balanced test shards
(`cargo xtask ci --shard`, map in `xtask/src/shards.rs`) that together run the
full workspace suite including doctests on both platforms; the `gate (<os>)`
checks cover the shards and `ci result` fails unless every lint leg and shard
passed. Main runs save a rolling cache of the compiled workspace crates that
pull requests restore, a nightly schedule builds cold, and Markdown-only pull
requests skip the test shards. A push to `main` runs both platforms. The
shared workflow selects the Windows leg for pull requests that can affect
platform behavior or carry the `full-ci` label. The caller disables optional
tool installation because the gate uses `cargo test`. Locally,
`cargo xtask ci` still runs the whole gate serially.
[CI workflow](../.github/workflows/ci.yml) · [CI command](../xtask/src/main.rs)

## GPU CI plan

Use Mesa Lavapipe with Vulkan on Linux and Microsoft WARP with DX12 and DXC on
Windows for the planned software-adapter gate. Install the Windows SDK shader
tools with `dxcompiler.dll` version 1.8.2502 or later for the architecture of
the test process. With `WGPU_DX12_COMPILER` unset, the window and headless
renderer find this DLL in the developer shell's SDK or under Windows Kits.
The compiler and its companion files can stay in the SDK directory.
An explicit wgpu compiler setting takes precedence. Without a compatible SDK,
wgpu retains its default compiler selection. The ordinary 3D preview uses CPU
rendering on software adapters unless GPU computation is explicitly requested.

Select existing snapshots that pass on the baseline and exercise GPU
presentation and readback. Require each named case to run so a stale filter
fails the job.

## Targeted verification

Trace the changed operation across complete functions, including branches
the diff still relies on. Start with public operations that replace live
state or split work across calls. Check the contract at that boundary and
then trace its callers. A GUI may cancel work that an engine or automation
caller can still deliver. Classify a defect already present on the base
when the proposed feature depends on it.

Before ranking findings, check the cost of hot paths and the lifetime of
resources the changed operation owns, where applicable.
Give priority to writes into the wrong document, loss of a working resource
and overlapping document-sized allocations. For a regression test, run
each distinct input path independently against the old behavior and the
fix. One failing assertion can hide a later case that passes on both.
Check the actual platform and entry point behind each claim. In the PR,
identify the workload, path exercised, observed result and remaining gaps.
Review changed code against the repository's conventions. [Code style](../CODE_STYLE.md)

### Optimization targets

A project-wide refactor starts with a retrospective audit of the existing
workspace, including crates, apps, shaders, public commands, portability
paths, tests and build tooling outside the current diff. Record what was
investigated and give each subsystem a disposition. Use the portable playbook
for the pass and the MaterialCraft baseline workloads for concrete replays.
Use the optimization reports as the model for the outputs. Include a coverage
inventory, a review guide, replay instructions and raw results or a recipe
to reproduce them, paired measurements and output checks, and verification by
revision and environment. Identify earlier-revision results, checks that
did not exercise the expected path, and hardware that remains unmeasured.
Give the calculation for headline results so a reviewer can reproduce them
from the per-run observations, including which runs formed each pair.
[Project-wide playbook](optimization-playbook/README.md) · [Evidence expectations](optimization-playbook/evidence-package.md#deliverables) · [MaterialCraft baseline workloads](optimization-refactor.md#first-measurements) · [Optimization reports](optimization/README.md)

| Target | Evidence to collect where the path applies |
| --- | --- |
| CPU, algorithms and scaling | Profile engine operations in release. Count work for the same edit as unrelated graphs, nodes or connections grow. Compare small and large cook or graph editing workloads. [CPU and GPU checks](#cpu-and-gpu-performance) |
| GPU and execution routing | Compare CPU, GPU and hybrid paths through completed output, including preparation, compilation, uploads, synchronization and readback. Confirm the active backend and fallback. [Routing measurements](optimization/README.md#which-operations-execute-where) |
| Caching and incremental work | Record cold, warm, partially warm, invalidated, pressured and restarted states where supported. Verify actual reuse, output parity, fallbacks, and live and retained bytes. [Cache checks](#cache-effectiveness-and-startup) |
| Deep memory and ownership | Measure allocations, peak live and process memory, device allocations where available, and the post-drain floor. Exercise large open, resize, replacement, retry and cleanup. [Memory checks](#memory-optimization-and-leak-detection) |
| I/O, formats and data movement | Time open, import, save and export through a usable or committed result. Count bytes read or written and verify reopened metadata and payloads. [I/O checks](#io-and-interactive-completion) |
| Shared dependencies | Use local profiles and inspection to identify worthwhile craft-libs or other upstream recommendations. [Shared dependency boundaries](#shared-dependency-boundaries) |
| Responsiveness and concurrency | Measure input-to-visible, worst stalls and full completion during browser opening, edits and competing background work. Verify ordering, progress and recovery. [Completion checks](#io-and-interactive-completion) |
| Startup, build and distribution | Time launch and first real use separately, with cold and restored caches where supported. For web or package changes record relevant release size and startup on affected backends. For tooling work compare clean, incremental and test builds. [Web packaging](../packaging/web/README.md) |

Use workload-specific budgets. The GPU editor replay varies the memory
allowance to measure eviction and recovery. The web packager defaults to a
24 MiB limit per packaged Wasm file. Report the workload, backend and
measurement boundary for each target. [GPU budget replay](optimization/gpu-preview-replay.md#budget-measurements-12-december-2026) · [Web size gate](../packaging/web/package.sh)

### CPU and GPU performance

For a hot-path change, compare base and branch in `--release` on the same
workload and hardware. Match the cache state (cold or warm) and confirm
the outputs agree. Alternate runs and report sample counts and spread.
Measure crossover points under workloads and residency states the caller
can identify before choosing a route. Replay a sequence near a crossover
and include the transfers incurred if the route switches between updates.

When adding a GPU operation during a refactor, capture the original CPU
output first. Compare the refactored CPU route with that baseline, measure
CPU and verified GPU execution on the same candidate, then replay normal
routing through the affected caller. [Combined GPU and refactor checks](optimization-playbook/gpu-and-accelerators.md#attribute-the-combined-result)

When a feature would force an accelerated operation back to the CPU, or
profiling shows a CPU bottleneck with work that can run in parallel,
prototype a GPU path. Compare the full operation with the CPU path,
including uploads, dispatch, synchronization and readback. Keep the GPU
path when it reduces end-to-end time on representative inputs and matches
the CPU reference. Exercise the CPU fallback with acceleration unavailable.

For CPU work, use a profile or stage timings to find the expensive step.
Keep the thread count fixed when comparing parallel workloads. For work
repeated on each update, trace what happens when distinct inputs resolve to
the same work. Count costly calls and copies. The engine optimization
benchmark reports median times for pattern construction, Pixel Processor
evaluation and warm cooks across several graph sizes. [Engine benchmark](../crates/engine/tests/it/optimization_perf.rs)

```sh
cargo test --locked -p materialcraft-engine --release --test it -- --ignored --exact optimization_perf::optimization_baseline --nocapture
```

For a graph preview change, trace the cook through GPU eligibility, CPU
fallback and delivery to the 2D view or 3D viewport. Use `session.inspect`
to confirm the route and transfer counts, and compare decoded output with
the CPU reference. Measure inspection separately because exact means can
trigger readback. [GPU replay acceptance checks](optimization/gpu-preview-replay.md#boundaries-and-acceptance) · [Automation commands](control-protocol.md)

Select an offscreen case that checks the affected presentation or readback.
For a GPU speed claim, measure on physical hardware and record the adapter
and backend.

For graph rendering, record relevant work such as visible cards, shapes or
uploads where those counts are available. The graph widget benchmark prints
frame costs and work counts as the graph grows.

```sh
cargo test --locked -p materialcraft-ui-egui --release --test it -- --ignored --exact graph_performance::shared_graph_scaling --nocapture
```

The headless replays cover cooking and exporting through the CLI and MCP.
Check that the device path ran and that the exported output matches the
CPU reference. [Headless replay](optimization/README.md#replay)

### Cache effectiveness and startup

During discovery, inventory reuse in the engine, previews, renderer and
headless or browser paths. Distinguish the cook and resource caches from
persistent Library previews. Check repeated work through a public entry
point. For a node output or Library thumbnail, replay the first request,
a warm request, an unrelated edit and a relevant mutation. Revisit the
output after eviction when a budget applies. Compare the visible and saved
output to fresh computation, including precision-sensitive operations,
undo or redo, and transitions to a replacement document. Record the actual
hits, recooked nodes or pipeline creations, uploads and retained bytes.
[Cache playbook](optimization-playbook/caching.md) · [Library preview investigation](optimization/lifetime.md#library-previews)

Match readiness for a warm comparison and measure the cost of warming
separately. Replay the first edit while preparation is still in progress.
For a cache hit, check that the caller also avoids redundant uploads,
readback or repeated filter work. Trace all affected pipeline creation
sites, including those called before the viewport is usable and by Library
previews, cooking or headless rendering. Recheck any new factories on the
integrated revision for coverage and intended bypasses.

If the affected backend persists compiled shaders, compare separate processes
with an isolated empty cache and with a compatible snapshot from a completed
run. Hold the driver cache state fixed and show that the measured process
accepted and reused the snapshot. Record any rejected snapshot or fallback,
the adapter, driver and backend, and the pipeline preparation time separately
from first useful output. Cover unsupported persistence where it affects the
route or claim. For the persistent Library cache, use the relaunch probe to
verify that a second process serves previews from disk. [Library cache replay](optimization/lifetime.md#reproduction)

### I/O and interactive completion

Use the same inputs, storage and cache conditions to compare open, import,
save or export paths. Isolate outputs per trial. Time a native save through
its promised write and replacement, then validate the result in a fresh
session. Compare parsed metadata, resource references and decoded payloads
for SBS and `.mcraft`. Record peak memory and bytes read or written alongside
latency. [Project file behavior](architecture.md#files) · [Project I/O workloads](optimization-refactor.md#first-measurements)

For Windows SMB coverage, run the Windows save replay on a disposable writable
share. Use fresh output directories and compare the UNC path with its mapped
drive letter. The replay checks that a failed replacement preserves the old
SBS or `.mcraft` and that retry and reopen succeed. Run the sidecar case if the
SBS carries external resources. [Windows save replay](optimization/windows.md#reproduction-in-powershell)

During a large open, resize or filter change, replay the same input with
background work idle and busy. Record the longest stall and the time to
first visible feedback. For browser changes, check that rebuilding yields
across frames on the target backend. Verify the expected resolution after a
graph size edit. If saving while a cook is pending, time the save separately
and verify the reopened graph contains the edit. On web, exercise the actual
download and reopen flow, including the SBS transport ZIP when it carries
resources. Count thumbnail requests when the Library item is hidden. Exercise
a command that needs the data while it is hidden, then show the item and
check the result. [Browser replay](optimization/audit.md#editor-and-browser-replay) · [Resize replay](optimization/brick-resize.md)

### Shared dependency boundaries

Use evidence from representative open, import, save and export replays to
spot opportunities in pinned craft-libs codecs, archives, or mesh and scene
readers. Include other shared libraries when the project audit points to
them. Check for an existing bounded reader, row decoder or streaming writer
that may already address the cost. Summarize each upstream recommendation
with the dependency, affected workload, available evidence, anticipated
benefit and any relevant format, error or resource constraints. Mark
unmeasured opportunities as hypotheses.
[Upstream recommendations](optimization-playbook/dependencies-and-upstream.md) · [MaterialCraft upstream candidates](optimization/README.md#upstream-recommendations)

### Memory optimization and leak detection

When a change allocates on a hot path, handles large buffers or changes
resource ownership, compare the same workload on base and branch. Measure
peak live memory during the operation and what stays live after cleanup.
For repeated work, count allocations per update. Check the ordinary success
path even for a small edit inside a larger operation. Follow each large
intermediate to its last use and check whether it can be released before
the next stage allocates. Verify that the optimized path produces the same
result.

To check for leaks, repeat the operation and its cleanup. Use a weak
reference, drop probe or live allocation counter to verify that resources
are released when their owner is done with them. For GPU resources, wait
for submitted work to finish before checking device allocations.

For each changed path that installs, caches or replaces a result, check
the boundaries it crosses.

- **Fallible replacement.** Start with a working resource. Find a normal
  input that the replacement must reject, such as an unsupported size or
  option. Submit it, then use the previous resource again through its
  caller. Check its contents, bindings and ability to keep working.
  Trace each early return against the first mutation of live state. This
  check also applies when the requested change is a performance improvement.
- **Cache identity.** Show what keeps the key unique until eviction. Drop
  the last external owner and look up distinguishable replacement data with
  the same visible identity. An address, slot or local ID can be reused.
  Exercise the cache lookup itself so another invalidation cannot mask a
  false hit. When live clients share a cache, interleave work from a second
  client while the first still needs its entry. Check that advancing or
  releasing one leaves the other's result intact. A reference-lifetime
  probe can demonstrate the risk when reuse is nondeterministic.
- **Work completed later.** Start work through its public producer and keep
  its result. First edit the same owner and deliver the result. Then repeat
  with a fresh owner using the same local key, and deliver the old result
  through the public consumer. Give the owners distinguishable data and
  inspect both outcomes, including any retry. A revision tells whether one
  owner changed. Identify what proves it is still the owner that started
  the work.
- **Peak during replacement or retry.** At the call that builds the next
  result, account for every large input, discarded output and cache from
  the first attempt. Follow their actual release points. In Rust, the
  returned expression runs before still-owned arguments and locals drop.
  Exercise a stale result and observe live allocations or use a drop probe
  at the next build.

The session lifetime replay checks what remains after undo, redo and closing
the last project, then reopens the original and compares the exported images.
It records the live cook cache and process memory separately. Allocators can
retain pages after buffers are freed. [Session lifetime replay](optimization/lifetime.md#reproduction)

### User data and state transitions

Give a rejected operation an observable side effect. Check that a valid
control produces it and that the rejected call leaves the original document
or file intact.

For state kept by a view, trace cleanup through model changes made while the
view is absent. Hold an uncommitted edit, remove its target through another
entry point, restore it through history, then show the view and perform the
next action. Observe the restored value and undo history. Repeat across
document replacement when identifiers are local to a document.

For saved data, reopen distinctive content in a fresh session. Where GUI and
automation promise the same result, compare their observable outputs.
The [CLI integration tests](../apps/materialcraft-cli/tests/published.rs),
[engine session tests](../crates/engine/tests/session.rs),
[package resource tests](../crates/engine/tests/package_resources.rs) and
[UI integration tests](../crates/ui-egui/tests/it) exercise the normal entry
points.
