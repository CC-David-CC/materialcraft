"""Small fixtures for benchmark receipts; never launch a release binary."""

import io
import json
from contextlib import contextmanager, redirect_stdout
from pathlib import Path
import struct
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import MagicMock, patch
from zipfile import ZipFile
import zlib

import audit_replay
import brick_resize
import graph_structure
import replay
import workflow_replay
import windows_cancel
import windows_save


class ReplayToolsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name)

    def test_reference_rows_accept_shell_encodings_and_keep_record_order(self):
        baseline = [{"stage": "cold", "value": "före"}, {"stage": "undo", "value": "efter"}]
        text = "\n\n".join(json.dumps(row, ensure_ascii=False) for row in baseline)
        for encoding in ("utf-8", "utf-8-sig", "utf-16"):
            with self.subTest(encoding=encoding):
                reference = self.directory / "reference.jsonl"
                reference.write_bytes(text.encode(encoding))
                self.assertEqual(list(replay.reference_rows(reference)), baseline)

    def test_topology_ignores_uid_rewrites_but_detects_a_changed_output_slot(self):
        def topology(source, target, outlets, chosen, port):
            a, b = outlets
            path = self.directory / "package.sbs"
            path.write_text(
                f'<package><graph><compNode><uid v="{source}"/><compOutputs>'
                f'<compOutput><uid v="{a}"/></compOutput><compOutput><uid v="{b}"/></compOutput>'
                f'</compOutputs></compNode><compNode><uid v="{target}"/><connections>'
                f'<connection><identifier v="{port}"/><connRef v="{source}"/>'
                f'<connRefOutput v="{chosen}"/></connection></connections></compNode></graph></package>',
                encoding="utf-8",
            )
            return graph_structure.inspect_xml(path)

        initial = topology(52, 61, (115, 116), 115, "input:0")
        remapped = topology(8, 7, (6, 5), 6, "input")
        rewired = topology(8, 7, (6, 5), 5, "input")
        self.assertEqual(initial, remapped)
        self.assertEqual(remapped["connection"], rewired["connection"])
        self.assertNotEqual(remapped["wire_sha256"], rewired["wire_sha256"])

    def test_mcp_ignores_notifications_and_keeps_failures_out_of_receipts(self):
        class Server:
            pid = 42

            def __init__(self, result):
                self.stdin = io.StringIO()
                self.stdout = iter([
                    '{"id":1,"result":{}}',
                    '{"method":"notifications/progress"}',
                    json.dumps({"id": 2, "result": result}),
                ])

            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

        root, dest = self.directory / "read", self.directory / "write"
        valid = {"content": [{"text": '{"entries":3}'}]}
        for result, good in [(valid, True), ({"isError": True, **valid}, False)]:
            with self.subTest(good=good):
                server = Server(result)
                with patch.object(replay.subprocess, "Popen", return_value=server) as start:
                    with replay.mcp_tools("cli", root, dest, with_pid=True) as (tool, pid):
                        self.assertEqual(pid, server.pid)
                        if good:
                            self.assertEqual(tool("command_run", replay.command("library.reload")), {"entries": 3})
                        else:
                            with self.assertRaises(AssertionError):
                                tool("command_run", replay.command("library.reload"))
                    self.assertTrue(server.stdin.closed)
                    self.assertEqual(start.call_args.args[0][-4:], ["--read-root", root, "--write-root", dest])

    def test_map_export_refuses_product_loss_even_when_cli_reports_success(self):
        output = self.directory / "maps"
        output.mkdir()
        process = MagicMock()
        process.__enter__.return_value = process
        process.returncode = 0

        def fake_start(argv, *, stdout):
            recipe = json.loads(Path(argv[-1]).read_text())
            additions = [step for step in recipe["steps"] if step["id"] == "graph.node.add"]
            for step in additions[:-1]:
                name = step["params"]["params"]["identifier"]
                (output / f"{name}.bmp").write_bytes(name.encode())
            stdout.write(b'{"failed":null}')
            return process

        with patch.object(workflow_replay.subprocess, "Popen", side_effect=fake_start):
            with patch.object(workflow_replay, "wait_peak_kib", return_value=1234):
                with self.assertRaisesRegex(ValueError, "found 15"):
                    workflow_replay.map_export("cli", self.directory)

    def test_edit_history_balances_finished_gestures_with_undos(self):
        commands = []

        @contextmanager
        def fake_mcp(*args, **kwargs):
            def call(name, arguments):
                if name == "package_open":
                    self.assertTrue((self.directory / arguments["path"]).is_file())
                    return {}
                commands.append(arguments["id"])
                return {"entries": 4} if arguments["id"] == "library.reload" else {}
            yield call, 42

        with patch.object(workflow_replay, "uniform_graph", return_value="<graph/>"):
            with patch.object(workflow_replay, "mcp_tools", fake_mcp):
                with patch.object(workflow_replay, "process_kib", return_value={"workingSet": 2048}):
                    receipt = workflow_replay.edit_history("cli", self.directory)
        finishes = [index for index, command in enumerate(commands) if command == "edit.finish"]
        self.assertEqual(receipt["entries"], 4)
        self.assertTrue(finishes)
        self.assertEqual(commands[finishes[-1] + 1 :], ["edit.undo"] * len(finishes))



    def test_preview_rejects_pixel_drift_after_undo(self):
        case = self.directory / "64"
        case.mkdir()

        def simulate(argv, *, drift):
            if argv[1] == "commands":
                return b'[{"id":"view.previewSize"}]'
            program = json.loads(Path(argv[-1]).read_text())
            identifiers = [step["id"] for step in program["steps"]]
            self.assertIn("edit.undo", identifiers)
            self.assertEqual(identifiers.count("graph.cook"), 4)
            results = []
            for index, step in enumerate(identifiers):
                if step == "graph.cook":
                    results.append({"nodes": [{"error": None, "id": 7, "backend": "cpu"}]})
                if step == "session.inspect":
                    stage_index = identifiers[:index].count("session.inspect")
                    changed = stage_index == 2 or (drift and stage_index == 3)
                    results.append({"cookMs": 1, "graph": {"nodes": [
                        {"id": 7, "cooked": {"mean": 0.6 if changed else 0.2}},
                        {"id": 12, "cooked": {"mean": 0.4}},
                    ]}})
            return json.dumps({"failed": None, "results": results}).encode()

        with redirect_stdout(io.StringIO()):
            with patch.object(replay.subprocess, "check_output", side_effect=lambda argv: simulate(argv, drift=False)):
                means = replay.active_preview("fixture-only", case)
            self.assertNotEqual(means["cold"][7], means["edit"][7])
            self.assertEqual(means["cold"], means["undo"])
            with patch.object(replay.subprocess, "check_output", side_effect=lambda argv: simulate(argv, drift=True)):
                with self.assertRaises(AssertionError):
                    replay.active_preview("fixture-only", case)

    def test_archive_receipt_distinguishes_contents_not_member_order(self):
        from zipfile import ZipFile

        def write_archive(name, members):
            archive = self.directory / name
            with ZipFile(archive, "w") as file:
                for member, value in members:
                    file.writestr(member, value)
            return replay.archive_members(archive)

        original = write_archive("a.zip", [("manifest", "paint"), ("asset", "red")])
        reordered = write_archive("b.zip", [("asset", "red"), ("manifest", "paint")])
        changed = write_archive("c.zip", [("asset", "blue"), ("manifest", "paint")])
        self.assertEqual(original, reordered)
        self.assertEqual(original["manifest"], changed["manifest"])
        self.assertNotEqual(original["asset"], changed["asset"])

    def test_cancel_receipts_require_every_checkpoint_in_order_on_expected_backend(self):
        checkpoints = ("before-open", "warm", "submitted", "drained-one", "drained-eight", "recovered", "closed")

        def run_with(stages, reported_backend):
            child = MagicMock()
            child.__enter__.return_value = child
            child.stdout = iter([f"gpu-cancel-adapter {reported_backend} / fixture\n",
                                 *(f"gpu-checkpoint {stage}\n" for stage in stages)])
            child.wait.return_value = 0
            child.stdin = io.StringIO()
            with patch.object(windows_cancel.subprocess, "Popen", return_value=child):
                with patch.object(windows_cancel, "process_kib", return_value={"peakWorkingSet": 42}):
                    with patch.object(windows_cancel, "windows_gpu_kib", return_value=None):
                        receipt = windows_cancel.measure("fixture-only", "vulkan")
            self.assertEqual(child.stdin.getvalue().count("\n"), len(stages))
            return receipt

        receipt = run_with(checkpoints, "Vulkan")
        self.assertEqual(tuple(receipt["stages"]), checkpoints)
        with self.assertRaisesRegex(RuntimeError, "requested backend"):
            run_with(checkpoints, "Dx12")
        with self.assertRaisesRegex(RuntimeError, "requested backend"):
            run_with(checkpoints[:-2] + ("closed", "recovered"), "Vulkan")

    def test_editor_save_receipt_checks_original_bytes_and_reopens_changed_package(self):
        path = self.directory / "material.mcraft"

        @contextmanager
        def fixture_reader(*args):
            def call(name, arguments):
                if name == "package_open":
                    self.assertEqual(arguments["path"], path.name)
                    self.assertEqual(path.read_bytes(), b"edited")
                if arguments.get("id") == "session.inspect":
                    return {"graph": {"nodes": [{"def": "uniform"}, {"def": "blur"}]}}
            yield call

        def run_fixture(corrupt):
            path.write_bytes(b"original")
            attempts = iter([False, True])

            def fake_batch(argv, **kwargs):
                recipe = json.loads(Path(argv[-1]).read_text())
                self.assertEqual(recipe["steps"][-1]["id"], "file.save")
                if next(attempts):
                    path.write_bytes(b"edited")
                    failed = None
                else:
                    if corrupt:
                        path.write_bytes(b"overwritten while held")
                    failed = {"id": "file.save", "error": "sharing violation (os error 32)"}
                return SimpleNamespace(stdout=json.dumps({"failed": failed}).encode())

            with patch.object(windows_save.subprocess, "run", side_effect=fake_batch):
                with patch.object(windows_save, "mcp_tools", fixture_reader):
                    return windows_save.editor_save("fixture-only", path)

        self.assertEqual(run_fixture(False), 32)
        with self.assertRaisesRegex(RuntimeError, "did not preserve"):
            run_fixture(True)

    def test_brick_replay_records_every_cook_and_validates_exported_map_identity(self):
        def chunk(tag, payload):
            return (struct.pack(">I", len(payload)) + tag + payload
                    + struct.pack(">I", zlib.crc32(tag + payload)))

        def png(size, value, depth=16):
            header = struct.pack(">IIBBBBB", size, size, depth, 0, 0, 0, 0)
            row = b"\0" + (struct.pack(">H", value) if depth == 16 else bytes([value])) * size
            return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
                    + chunk(b"IDAT", zlib.compress(row * size)) + chunk(b"IEND", b""))

        original = self.directory / "original"

        def run(name, *, maps_only=False, reference=None, defect=None):
            process = MagicMock()
            process.__enter__.return_value = process
            process.returncode = 3 if defect in ("empty-process", "failed-process") else 0

            def start(argv, *, stdout):
                self.assertEqual(argv[:2], ["fixture-only", "batch"])
                recipe = json.loads(Path(argv[-1]).read_text())
                self.assertTrue(recipe["open"].endswith("bricks_001.mcraft"))
                steps = recipe["steps"]
                identifiers = [step["id"] for step in steps]
                expected = ["graph.size", "edit.finish"]
                if not maps_only:
                    expected.append("graph.cook")
                expected.append("file.export")
                self.assertEqual(identifiers, ["view.previewSize"] + expected * 2
                                 + ([] if maps_only else ["graph.cook"]))
                results = []
                cook_number = 0
                for step in steps:
                    if step["id"] == "file.export":
                        self.assertEqual(step["params"]["depth"], 16)
                        out = Path(step["params"]["dir"])
                        size = int(out.name)
                        count = 8 if defect == "missing" and size == 2 else 9
                        for i in range(count):
                            value = i + int(defect == "different" and size == 2 and i == 0)
                            depth = 8 if defect == "depth" and size == 2 and i == 0 else 16
                            (out / f"map{i}.png").write_bytes(png(size, value, depth))
                    if step["id"] == "graph.cook":
                        cook_number += 1
                        results.append({"nodes": [{"error": "fixture cook" if defect == "node" and cook_number == 1 else None,
                                                   "cached": cook_number == 3, "backend": "gpu"}],
                                        "ms": float(cook_number), "gpuOperations": cook_number, "gpuDispatches": 2 * cook_number})
                    else:
                        results.append({"completed": step["id"]})
                if defect != "empty-process":
                    stdout.write(json.dumps({"failed": "fixture step" if defect == "step" else None,
                                             "results": results}).encode())
                return process

            output = io.StringIO()
            with patch.object(brick_resize, "has_editing_limit", return_value=True), \
                 patch.object(brick_resize, "wait_peak_kib", return_value=256), \
                 patch.object(brick_resize.subprocess, "Popen", side_effect=start), redirect_stdout(output):
                brick_resize.replay("fixture-only", self.directory / name, True, reference, (2, 3), maps_only)
            return output.getvalue()

        self.assertNotIn("GPU dispatches", run("original", maps_only=True))
        receipt = run("repeat", reference=original)
        self.assertEqual(receipt.splitlines()[1:], [
            f"{label}: {index}.0 ms, {int(index == 3)}/1 cached, 1 top-level GPU nodes, "
            f"completed GPU operations including instances: {index}, {2 * index} GPU dispatches"
            for index, label in enumerate(("2", "3", "3 repeat"), start=1)
        ])
        self.assertEqual(len(json.loads((original / "hashes.json").read_text())), 18)
        for defect, error in [("different", "2/map0.png"), ("depth", "16-bit PNG"),
                              ("missing", "nine material outputs"), ("node", "fixture cook"),
                              ("step", "fixture step")]:
            with self.subTest(defect=defect), self.assertRaisesRegex(ValueError, error):
                run(defect, reference=original, defect=defect)
        for defect in ("empty-process", "failed-process"):
            with self.subTest(defect=defect), self.assertRaises(subprocess.CalledProcessError):
                run(defect, defect=defect)

    def test_bitmap_audit_requires_both_archives_to_embed_the_original_and_reopen_without_it(self):
        def exercise(defect=None):
            case = Path(tempfile.mkdtemp(dir=self.directory))
            readers = []

            def write_package(path, bitmap):
                with ZipFile(path, "w") as archive:
                    archive.writestr("preview.json", "{}")
                    if bitmap is not None:
                        archive.writestr("resources/source.png", bitmap)

            def read_package(path):
                with ZipFile(path) as archive:
                    return archive.read("resources/source.png")

            def fake_cli(argv):
                self.assertEqual(argv[0], "fixture-only")
                if argv[1] == "publish":
                    project, portable = map(Path, argv[2:4])
                    self.assertEqual(project, case / "bound.mcraft")
                    write_package(portable, None if defect == "missing-material-resource" else (case / "a.png").read_bytes())
                    return b"{}"
                self.assertEqual(argv[1], "batch")
                recipe = json.loads(Path(argv[2]).read_text())
                source = Path(recipe["open"])
                if recipe["save"]:
                    self.assertEqual(source.name, "mixed.mcraft")
                    write_package(Path(recipe["save"]), None if defect == "missing-project-resource" else (case / "a.png").read_bytes())
                else:
                    last = recipe["steps"][-1]["params"]
                    stage = Path(last["dir"]).name
                    fresh = stage.endswith("_reader")
                    if fresh:
                        self.assertFalse((case / "a.png").exists())
                        self.assertFalse((case / "b.png").exists())
                        readers.append(source.suffix)
                    # Simulate two exports whose identities depend on the embedded or edited bytes.
                    original = ((case / "a.original") if fresh else (case / "a.png")).read_bytes()
                    try:
                        value = read_package(source)
                    except KeyError:
                        value = original  # An apparent CLI success still must fail the archive audit.
                    for step in recipe["steps"]:
                        params = step["params"]
                        match step["id"]:
                            case "graph.input.bind":
                                value = Path(params["path"]).read_bytes()
                            case "edit.undo":
                                value = original if defect != "undo-drift" else b"wrong"
                            case "file.export":
                                folder = Path(params["dir"])
                                folder.mkdir()
                                self.assertEqual(params["depth"], 16)
                                for output in params["outputs"]:
                                    (folder / f"{output}.png").write_bytes(output.encode() + value)
                return b'{"failed":null,"results":[]}'

            receipt = io.StringIO()
            with patch.object(audit_replay.subprocess, "check_output", side_effect=fake_cli), redirect_stdout(receipt):
                images, members = audit_replay.bitmap_replay("fixture-only", case)
            self.assertEqual(readers, [".mcraft", ".mcmat"])
            self.assertEqual(images["cold"], images["material_reader"])
            self.assertNotEqual(images["cold"], images["edit"])
            self.assertEqual(set(members), {"bound.mcraft", "bound.mcmat"})
            self.assertEqual(json.loads(receipt.getvalue())["work"], "embedded-bitmap")

        exercise()
        for defect in ("missing-project-resource", "missing-material-resource", "undo-drift"):
            with self.subTest(defect=defect), self.assertRaises(AssertionError):
                exercise(defect)

    def test_inspection_audit_distinguishes_edit_from_move_and_undo(self):
        def exercise(defect=None):
            calls = []
            stage = -1
            reads = 0

            @contextmanager
            def tools(*args):
                self.assertEqual(args, ("fixture-only", self.directory, self.directory))

                def call(name, payload):
                    nonlocal stage, reads
                    if name == "session_inspect":
                        reads += 1
                        pair = 0.75 if stage == 3 or (defect == "undo" and stage == 4) else 0.25
                        if defect == "unstable" and stage == 0 and reads == 2:
                            pair = 0.5
                        nodes = [{"id": n, "cooked": {"mean": pair if n in (7, 9) else 0.4}}
                                 for n in range(1, 13)]
                        return {"graph": {"size": [2048, 2048], "nodes": nodes}}
                    if name == "package_open":
                        self.assertEqual(payload, {"path": "mixed.mcraft"})
                        calls.append((name, payload["path"]))
                        return {}
                    self.assertEqual(name, "command_run")
                    calls.append((payload["id"], payload["params"]))
                    if payload["id"] == "graph.cook":
                        stage += 1
                        return {"ms": 1, "nodes": [{"id": n, "error": None, "cached": stage != 0}
                                                   for n in range(1, 13)]}
                    return {}

                yield call

            receipt = io.StringIO()
            with patch.object(audit_replay, "has_editing_limit", return_value=True), \
                 patch.object(audit_replay, "mcp_tools", tools), redirect_stdout(receipt):
                means = audit_replay.inspect_replay("fixture-only", self.directory)
            self.assertEqual(calls[:3], [("view.previewSize", {"size": 64}),
                                         ("package_open", "mixed.mcraft"),
                                         ("view.previewSize", {"size": 2048})])
            self.assertEqual(calls[3:], [
                ("graph.select", {"ids": [9]}), ("graph.cook", {}), ("graph.cook", {}),
                ("graph.node.move", {"ids": [9], "by": [20, 40]}), ("graph.cook", {}),
                ("graph.node.param", {"id": 9, "param": "intensity", "value": 5.375}), ("graph.cook", {}),
                ("edit.undo", {}), ("graph.cook", {}),
            ])
            self.assertEqual(reads, 25)
            self.assertEqual(means["cold"], means["moved"])
            self.assertNotEqual(means["cold"][7], means["edited"][7])
            rows = list(map(json.loads, receipt.getvalue().splitlines()))
            self.assertEqual([row["stage"] for row in rows], ["cold", "repeat", "moved", "edited", "undo"])
            self.assertEqual(rows[0]["cached"], [])
            self.assertEqual(len(rows[1]["cached"]), 12)

        exercise()
        for defect in ("undo", "unstable"):
            with self.subTest(defect=defect), self.assertRaises(AssertionError):
                exercise(defect)

    def test_history_pressure_receipts_reject_a_cache_that_fails_to_trim(self):
        from xml.etree import ElementTree as ET

        def exercise(trimmed_bytes):
            def fake_batch(argv):
                self.assertEqual(argv[:2], ["fixture-only", "batch"])
                recipe = json.loads(Path(argv[-1]).read_text())
                Path(recipe["save"]).write_text(
                    '<root><compNodes><compNode><uid v="1"/><compOutputs><compOutput>'
                    '<uid v="2"/></compOutput></compOutputs><constantValueFloat4 v="0 0 0 1"/>'
                    '</compNode></compNodes></root>', encoding="utf-8")
                return b'{"failed":null}'

            @contextmanager
            def tools(_cli, root, _dest):
                ids = []

                def call(name, args):
                    if name == "package_open":
                        ids.extend(int(uid.get("v")) for uid in ET.parse(root / args["path"]).findall(".//compNode/uid"))
                        self.assertEqual(len(set(ids)), len(ids))
                        return {}
                    if args["id"] == "graph.cook":
                        return {"ms": 3, "nodes": [{"id": n, "cached": True, "error": None} for n in ids]}
                    self.assertEqual(args["id"], "session.resources")
                    if args["params"]:
                        self.assertEqual(args["params"], {"cacheMib": 1})
                        return {"entries": 1024, "retainedBytes": trimmed_bytes}
                    return {"entries": len(ids), "retainedBytes": 1024 * len(ids)}

                yield call

            receipt = io.StringIO()
            with patch.object(audit_replay.subprocess, "run") as new, \
                 patch.object(audit_replay.subprocess, "check_output", side_effect=fake_batch), \
                 patch.object(audit_replay, "mcp_tools", tools), redirect_stdout(receipt):
                audit_replay.pressure_replay("fixture-only", self.directory)
            self.assertTrue(new.call_args.kwargs["check"])
            return list(map(json.loads, receipt.getvalue().splitlines()))

        rows = exercise(1 << 20)
        self.assertEqual([(row["count"], row["trial"]) for row in rows],
                         [(count, trial) for count in (4096, 8192) for trial in (1, 2, 3)])
        self.assertTrue(all(row["after"] == 1024 for row in rows))
        with self.assertRaises(AssertionError):
            exercise(2 << 20)


if __name__ == "__main__":
    unittest.main()
