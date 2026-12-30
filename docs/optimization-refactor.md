# MaterialCraft optimization refactor plan

Use the [project-wide optimization playbook](optimization-playbook/README.md) to plan the pass.

## Scope and contracts

Review the whole workspace for wasted work, excess resource lifetimes, duplicate code and gaps
in behavioral coverage. Preserve the native egui/eframe and browser builds, crate layering, and
the engine command contracts shared by the app, CLI and MCP. Preserve SBS project semantics,
linked resources, undo and redo, graph output precision and color conventions, and the contents
of exported images and portable materials. Keep automation file access within its configured
roots. [Architecture](architecture.md) · [Control protocol](control-protocol.md) · [Code style](../CODE_STYLE.md)

The CPU cook engine is the output oracle. Record the actual 3D renderer for each run.
The native GPU work adds [preview and cache history](optimization/gpu-preview-history.md)
and [edit and pressure workloads](optimization/gpu-preview-replay.md).
The [first pass](optimization/README.md) and [follow-up audit](optimization/audit.md) cover the output cache, CPU evaluator,
native Vulkan Blur and Directional Blur, and automatic selection. Offscreen presentation tests
exercise wgpu drawing. Measure preparation, transfers and completed output along with
device execution.
[GPU CI plan](testing-ci.md#gpu-ci-plan) · [GPU measurement guide](optimization-playbook/gpu-and-accelerators.md)

The [session and export audit](optimization/lifetime.md) follows the editor through 48 edits,
undo, redo, the last package closing, and reopening. It also covers concurrent bitmap decoding,
graph changes, delivered PNG precision and the native Export window.

The [graph structure audit](optimization/graph-structure.md) covers package and embedded-graph counts,
wide interfaces, nested evaluation, publication, and preservation of connections on save.

The Bricks 001 replay follows a 1024² to 2048² edit through parallel branch scheduling, grayscale
Directional Warp on native Vulkan, the fitted 2D preview and the completed 3D material. It compares
all nine exported maps at both sizes to their original CPU results. [Resize measurements](optimization/brick-resize.md)

## First measurements

Pin the comparison revision on `main` when implementation starts. Use isolated checkouts and app
state, release builds, the same inputs and hardware, and matched cache conditions. Establish
baseline outputs and record per-run samples before selecting changes.

| Workload | Measure and verify |
| --- | --- |
| Cold cook and edit at 1K and 2K | Full cook and edit-to-updated-preview time, cache hits, recooked nodes, and identical output from a fresh cook. Start with the existing atomic sample benchmarks. |
| Large or linked graph preview | Open a representative SBS package, edit a node or exposed input, switch graphs or packages during a cook, then undo. Time the first useful frame and the finished preview. Count stale jobs, image uploads and retained bytes, and check that the correct package receives the result. |
| Full-size export and project round trip | Cook representative color, scalar and normal outputs, export images and a portable material, then reopen the saved project in a fresh session. Measure completion, peak memory and bytes moved. Check dimensions, precision, metadata, resource references and decoded pixels. |

Replay the engine cook baselines with the [existing integration benchmarks](../crates/engine/tests/it/perf.rs)
and use the [optimization benchmarks](../crates/engine/tests/it/optimization_perf.rs) for graph
scaling, pattern construction and Pixel Processor cost.

```sh
cargo test --locked -p materialcraft-engine --release --test it perf:: -- --ignored --nocapture --test-threads=1
```

## Work order

1. Inventory the crates, applications, format and automation entry points, caches and workers.
   Profile typical workflows, large inputs, and replacement and cancellation paths before ranking work.
2. Address confirmed redundant work and overlapping lifetimes at their owners. Trace cache keys,
   invalidation, job publication and retries through the app and headless paths.
3. Optimize measured CPU, memory and I/O costs. Compare single-worker and parallel execution
   where applicable. Route shared-library findings to craft-libs with a representative workload.
4. Investigate the remaining GPU presentation costs. Evaluate additional acceleration against
   its measured end-to-end benefit and CPU reference before changing default routing.
5. Record a disposition for every area, keep behavior changes and code moves independently
   reviewable, and rerun affected workloads and checks on the integrated revision.

Finish with the reviewed area inventory, reproducible workloads, before-and-after data, output
checks and outstanding platform coverage. [Evidence requirements](optimization-playbook/evidence-package.md)
