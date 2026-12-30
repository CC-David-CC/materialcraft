"""Replay the bundled Bricks 001 parent-size change through the shipping CLI."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import tempfile

from process_memory import wait_peak_kib
from replay import BUILD_NAMES, has_editing_limit, release_cli


def replay(cli, directory, export, reference, sizes=(1024, 2048), maps_only=False):
    directory.mkdir(parents=True, exist_ok=False)
    graph = Path(__file__).resolve().parents[2] / "assets/sbs/materials/pbr/bricks_001.mcraft"
    # The original editor capped interactive cooks at 512 unless explicitly disabled.
    steps = [{"id": "view.previewSize", "params": {"size": 0}}] if has_editing_limit(cli) else []
    cooks = []
    for size in sizes:
        steps.extend([{"id": "graph.size", "params": {"width": size}}, {"id": "edit.finish"}])
        if not maps_only:
            cooks.append((str(size), len(steps)))
            steps.append({"id": "graph.cook"})
        maps = directory / str(size)
        if export and not maps.exists():
            maps.mkdir()
            steps.append({"id": "file.export", "params": {"dir": str(maps), "format": "png", "depth": 16}})
    if not maps_only:
        cooks.append((f"{sizes[-1]} repeat", len(steps)))
        steps.append({"id": "graph.cook"})
    recipe = directory / "resize.json"
    recipe.write_text(json.dumps({"open": str(graph), "steps": steps}, indent=2))
    with tempfile.TemporaryFile() as output, subprocess.Popen([cli, "batch", recipe], stdout=output) as process:
        peak = wait_peak_kib(process)
        output.seek(0)
        raw = output.read()
    (directory / "results.json").write_bytes(raw)
    if process.returncode and not raw:
        raise subprocess.CalledProcessError(process.returncode, process.args)
    reply = json.loads(raw)
    if reply["failed"] is not None:
        raise ValueError(reply["failed"])
    if process.returncode:
        raise subprocess.CalledProcessError(process.returncode, process.args)
    print(f"Process peak working set (KiB): {peak}")
    for label, index in cooks:
        cook = reply["results"][index]
        nodes = cook["nodes"]
        errors = [node["error"] for node in nodes if node["error"]]
        if errors:
            raise ValueError(errors)
        print(f"{label}: {cook['ms']:.1f} ms, {sum(n['cached'] for n in nodes)}/{len(nodes)} cached", end="")
        if all("backend" in n for n in nodes):
            print(f", {sum(n['backend'] == 'gpu' for n in nodes)} top-level GPU nodes", end="")
        if "gpuOperations" in cook:
            print(f", completed GPU operations including instances: {cook['gpuOperations']}", end="")
        if "gpuDispatches" in cook:
            print(f", {cook['gpuDispatches']} GPU dispatches", end="")
        print()
    if export:
        hashes = {}
        for path in sorted(directory.glob('*/*.png')):
            data = path.read_bytes()
            size = int(path.parent.name)
            if data[:8] != b"\x89PNG\r\n\x1a\n" or data[12:16] != b"IHDR" or struct.unpack(">IIB", data[16:25]) != (size, size, 16):
                raise ValueError(f"Expected a {size} by {size} 16-bit PNG at {path.name}")
            hashes[path.relative_to(directory).as_posix()] = hashlib.sha256(data).hexdigest()
        for size in sizes:
            if sum(key.startswith(f"{size}/") for key in hashes) != 9:
                raise ValueError(f"Expected nine material outputs at {size}")
        (directory / "hashes.json").write_text(json.dumps(hashes, indent=2))
        if reference:
            expected = json.loads((reference / "hashes.json").read_bytes())
            different = sorted(key for key in expected.keys() | hashes.keys() if expected.get(key) != hashes.get(key))
            if different:
                raise ValueError(f"The exported material maps differ from the reference: {', '.join(different)}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", choices=BUILD_NAMES)
    parser.add_argument("new_directory", type=Path)
    parser.add_argument("--sizes", nargs=2, type=int, default=(1024, 2048), metavar=("FROM", "TO"), help="square parent sizes in pixels")
    parser.add_argument("--export", action="store_true", help="export the nine 16-bit PNGs after each first cook")
    parser.add_argument("--maps-only", action="store_true", help="export the CPU reference without retaining an additional editor cook")
    parser.add_argument("--reference", type=Path, help="compare the exported maps to an earlier replay of the same sizes")
    args = parser.parse_args()
    cli = release_cli(original=args.build == "original", candidate=args.build == "candidate")
    replay(cli, args.new_directory.resolve(), args.export or args.maps_only or args.reference is not None,
           args.reference, args.sizes, args.maps_only)
