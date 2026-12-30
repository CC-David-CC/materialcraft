"""Measure catalog reload, edit history and multi-map export through the release CLI."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

from replay import BUILD_NAMES, has_editing_limit, release_cli, command, mcp_tools
from process_memory import process_kib, wait_peak_kib


def uniform_graph(name, count):
    nodes = "".join(
        f'<compNode><uid v="{index}"/><compOutputs><compOutput><uid v="{index + 20000}"/>'
        '</compOutput></compOutputs><compImplementation><compFilter><filter v="uniform"/>'
        '</compFilter></compImplementation></compNode>'
        for index in range(1, count + 1)
    )
    return f'<graph><identifier v="{name}"/><compNodes>{nodes}</compNodes></graph>'


def write_package(path, graphs):
    path.write_text("<package><content>" + "".join(graphs) + "</content></package>")


def elapsed_ms(start):
    return round((time.perf_counter() - start) * 1000, 3)


def resident_mib(pid):
    value = process_kib(pid)["workingSet"]
    return value / 1024 if value is not None else None


def file_digests(directory, paths):
    hashes = {}
    for path in sorted(paths):
        with path.open("rb") as stream:
            hashes[path.relative_to(directory).as_posix()] = hashlib.file_digest(stream, "sha256").hexdigest()
    return hashes


def edit_history(cli, directory):
    source = directory / "edits.sbs"
    write_package(source, (uniform_graph(f"Graph{index}", 2048) for index in range(8)))
    start = time.perf_counter()
    with mcp_tools(cli, directory, directory, with_pid=True) as (call, pid):
        result = {"readyMs": elapsed_ms(start), "reloadMs": []}

        def run(name, **params):
            return call("command_run", command(name, **params))

        for _ in range(3):
            start = time.perf_counter()
            catalog = run("library.reload")
            result["reloadMs"].append(elapsed_ms(start))
        result["entries"] = catalog["entries"]
        call("package_open", {"path": source.name})
        result["openMiB"] = resident_mib(pid)

        edits = []
        for gesture in range(10):
            for step in range(8):
                start = time.perf_counter()
                run("graph.node.param", id=1, param="color", value=[(gesture * 8 + step + 1) / 100, 0, 0, 1])
                edits.append(elapsed_ms(start))
            run("edit.finish")
        result["editsMiB"] = resident_mib(pid)
        undos = []
        for _ in range(10):
            start = time.perf_counter()
            run("edit.undo")
            undos.append(elapsed_ms(start))
        result.update(editMedianMs=statistics.median(edits), editP95Ms=sorted(edits)[75],
                      undoMedianMs=statistics.median(undos))
        return result


def map_export(cli, directory):
    source = directory / "maps.sbs"
    write_package(source, [uniform_graph("Maps", 1)])
    steps = [command("graph.size", width=2048)]
    for index in range(16):
        steps.append(command("graph.node.add", **{"def": "output"}, connectFrom={"node": 1},
                             params={"identifier": f"plane{index}"}))
    outputs = directory / "maps"
    steps.append(command("file.export", dir=str(outputs), format="bmp", depth=8))
    recipe = directory / "export.json"
    recipe.write_text(json.dumps({"open": str(source), "steps": steps}))

    with tempfile.TemporaryFile() as reply, subprocess.Popen([cli, "batch", recipe], stdout=reply) as process:
        peak = wait_peak_kib(process)
        reply.seek(0)
        result = json.load(reply)
        if process.returncode or result.get("failed"):
            raise RuntimeError(result.get("failed"))
    files = sorted(outputs.glob("*.bmp"))
    if len(files) != 16:
        raise ValueError(f"Expected 16 exported maps, found {len(files)}")
    return {"peakKiB": peak, "bytes": sum(path.stat().st_size for path in files), "sha256": file_digests(outputs, files)}


def bricks_export(cli, directory):
    library_root = Path(__file__).resolve().parents[2] / "assets/sbs"
    stages = []
    with mcp_tools(cli, library_root, directory, with_pid=True) as (call, pid):
        def record(name, start):
            elapsed = elapsed_ms(start)
            usage = process_kib(pid)
            stages.append({"stage": name, "ms": elapsed, "peakKiB": usage["peakWorkingSet"],
                           "residentKiB": usage["workingSet"]})

        if has_editing_limit(cli):
            call("command_run", command("view.previewSize", size=0))
        start = time.perf_counter()
        call("package_open", {"path": "materials/pbr/bricks_001.mcraft"})
        record("open", start)
        for size in [1024, 2048]:
            start = time.perf_counter()
            call("command_run", command("graph.size", width=size))
            call("command_run", command("edit.finish"))
            cook = call("command_run", command("graph.cook"))
            record(f"cook{size}", start)
            errors = [node["error"] for node in cook["nodes"] if node["error"]]
            if errors:
                raise ValueError(errors)
            start = time.perf_counter()
            call("outputs_export", {"dir": str(size), "format": "png", "depth": 16})
            record(f"export{size}", start)
        start = time.perf_counter()
        cook = call("command_run", command("graph.cook"))
        record("repeat", start)
        stages[-1]["cacheHits"] = sum(node["cached"] for node in cook["nodes"])
    hashes = file_digests(directory, directory.glob("*/*.png"))
    reference = Path(__file__).with_name("windows-bricks-png16.json" if os.name == "nt" else "brick-resize-png16.json")
    expected = {key: digest for key, digest in json.loads(reference.read_bytes()).items() if key.startswith(("1024/", "2048/"))}
    if len(expected) != 18 or hashes != expected:
        raise ValueError("Bricks output differs from the frozen CPU reference")
    return {"stages": stages, "filesVerified": len(hashes)}


def precision_export(cli, directory):
    """Export two different 2K maps through the disk command in a fresh process for each pixel format."""
    source = directory / "channels.sbs"
    write_package(source, [uniform_graph("Channels", 2)])
    result = {}
    for extension, depth in [("png", 16), ("hdr", 32), ("exr", 32)]:
        destination = directory / extension
        with mcp_tools(cli, directory, directory, with_pid=True) as (call, pid):
            def run(name, **params):
                return call("command_run", command(name, **params))

            if has_editing_limit(cli):
                run("view.previewSize", size=0)
            call("package_open", {"path": source.name})
            run("graph.size", width=2048)
            run("graph.node.param", id=1, param="color_mode", value=True)
            run("graph.node.param", id=1, param="color", value=[0.18, 0.5, 0.875, 0.625])
            run("graph.node.param", id=2, param="color_mode", value=False)
            run("graph.node.param", id=2, param="color", value=[0.375] * 4)
            for node, name in [(1, "paint"), (2, "data")]:
                run("graph.node.add", **{"def": "output"}, connectFrom={"node": node}, params={"identifier": name})
            run("edit.finish")
            run("graph.cook")
            before = process_kib(pid)
            start = time.perf_counter()
            call("outputs_export", {"dir": extension, "format": extension, "depth": depth, "colorSpaces": {"paint": "srgb", "data": "linear"}})
            elapsed = elapsed_ms(start)
            after = process_kib(pid)
            files = sorted(destination.glob(f"*.{extension}"))
            if len(files) != 2:
                raise ValueError(f"Expected two {extension} maps, found {len(files)}")
            result[extension] = {"exportMs": elapsed, "before": before, "after": after, "sha256": file_digests(destination, files)}
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", choices=BUILD_NAMES)
    cases = {"edits": edit_history, "export": map_export, "bricks": bricks_export, "precision-export": precision_export}
    parser.add_argument("case", choices=cases)
    args = parser.parse_args()
    cli = release_cli(original=args.build == "original", candidate=args.build == "candidate")
    with tempfile.TemporaryDirectory() as temporary:
        print(json.dumps(cases[args.case](cli, Path(temporary)), indent=2))
