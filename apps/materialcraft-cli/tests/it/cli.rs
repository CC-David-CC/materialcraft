//! RFC-0018 rule 2.7: help, versions, usage errors with exit 2 on stderr, and nothing written
//! before the arguments are checked.

use std::ffi::OsString;

use crate::{argv, invoke, package, workdir};

const SUBCOMMANDS: [&str; 12] = ["info", "publish", "commands", "nodes", "run", "batch", "new", "cook", "export", "render", "mcp", "serve"];

/// The shortest valid command line of each subcommand.
fn minimal(sub: &str) -> Vec<&str> {
    match sub {
        "info" => vec!["info", "sample"],
        "publish" => vec!["publish", "sample", "o.mcmat", "--graph", "0"],
        "run" => vec!["run", "sample", "graph.cook"],
        "batch" => vec!["batch", "s.json"],
        "new" => vec!["new", "pbr", "o.sbs"],
        "cook" => vec!["cook", "sample"],
        "export" => vec!["export", "sample", "dir"],
        "render" => vec!["render", "sample", "o.png"],
        other => vec![other],
    }
}

fn usage_error(args: &[&str]) -> String {
    let got = invoke(args.iter().copied());
    assert_eq!(got.code, 2, "{args:?}: {}", got.err);
    assert_eq!(got.out, "", "{args:?} wrote to stdout");
    assert!(got.err.starts_with("error: "), "{args:?}: {}", got.err);
    got.err
}

#[test]
fn help_and_the_version_go_to_stdout_with_exit_0() {
    for args in [&["--help"][..], &["-h"], &["help"], &["--version"], &["-V"]] {
        let got = invoke(args.iter().copied());
        assert_eq!((got.code, got.err.as_str()), (0, ""), "{args:?}");
        assert!(got.out.contains("materialcraft-cli"), "{args:?}: {}", got.out);
    }
    let help = invoke(["--help"]).out;

    assert!(help.contains("Exit status:") && help.contains("128 + the signal number"), "{help}");

    let export = invoke(["export", "--help"]).out;
    assert!(export.contains("--output-id") && export.contains("--color-space") && export.contains("authored dimensions"), "{export}");

    for sub in SUBCOMMANDS {
        for flag in ["--help", "-h"] {
            let got = invoke([sub, flag]);
            assert_eq!((got.code, got.err.as_str()), (0, ""), "{sub} {flag}");
            assert!(got.out.contains(&format!("Usage: materialcraft-cli {sub}")), "{sub}: {}", got.out);
        }
        assert_eq!(invoke(["help", sub]).out, invoke([sub, "--help"]).out, "{sub}");
    }
}

#[test]
fn every_subcommand_takes_the_version_and_there_is_no_version_subcommand() {
    let top = invoke(["--version"]).out;
    let want = top.strip_prefix("materialcraft-cli ").unwrap().trim_end().to_string();
    assert!(want.starts_with(materialcraft_engine::VERSION), "{want}");
    for sub in SUBCOMMANDS {
        for flag in ["--version", "-V"] {
            let got = invoke([sub, flag]);
            assert_eq!((got.code, got.out.as_str(), got.err.as_str()), (0, format!("materialcraft-cli-{sub} {want}\n").as_str(), ""), "{sub} {flag}");
        }
    }
    usage_error(&["version"]);
}

#[test]
fn no_arguments_is_a_usage_error_that_prints_the_help_on_stderr() {
    let got = invoke(Vec::<OsString>::new());
    assert_eq!((got.code, got.out.as_str()), (2, ""));
    assert!(got.err.contains("Usage: materialcraft-cli <COMMAND>"), "{}", got.err);
}

#[test]
fn an_unknown_flag_or_subcommand_is_refused_by_every_subcommand() {
    for sub in SUBCOMMANDS {
        let mut args = minimal(sub);
        args.push("--fromat");
        let message = usage_error(&args);
        assert!(message.contains("--fromat"), "{sub}: {message}");
    }
    usage_error(&["rendre"]);
    usage_error(&["--fromat"]);
}

#[test]
fn a_flag_given_twice_is_refused_unless_it_is_repeatable() {
    usage_error(&["new", "pbr", "o.sbs", "--size", "8", "--size", "9"]);
    usage_error(&["render", "sample", "o.png", "--hq", "--hq"]);
    usage_error(&["mcp", "--read-root", "a", "--automation-read-root", "b"]);

    // Repeated `--set` and `--input` flags reach graph validation
    let got = invoke(["cook", "sample", "--set", "a=1", "--set", "b=2"]);
    assert_eq!(got.code, 1, "{}", got.err);
    assert!(got.err.starts_with("error: --set a: "), "{}", got.err);
}

#[test]
fn bad_values_conflicts_and_missing_arguments_are_refused_before_any_file_is_written() {
    let dir = workdir("refused");
    let out = dir.join("never");
    let o = out.to_str().unwrap();
    for (args, expect) in [
        (vec!["new", "pbr", o, "--size", "0"], "--size"),
        (vec!["new", "pbr", o, "--size", "big"], "--size"),
        (vec!["export", "sample", o, "--depth", "12"], "8, 16 or 32"),
        (vec!["export", "sample", o, "--format", "gif"], "--format"),
        (vec!["export", "sample", o, "--output-id", ""], "--output-id"),
        (vec!["export", "sample", o, "--color-space", "=linear"], "--color-space"),
        (vec!["export", "sample", o, "--color-space", "basecolor=cmyk"], "--color-space"),
        (vec!["export", "sample", o, "--color-space", "a=linear", "--color-space", "a=raw"], "more than once"),
        (vec!["export", "sample", o, "--output-id", "a", "--color-space", "b=raw"], "not selected"),
        (vec!["export", "sample", o, "--profile", "everything"], "--profile"),
        (vec!["export", "sample", o, "--size", "0x5"], "pixels or WIDTHxHEIGHT"),
        (vec!["export", "sample", o, "--normal-format", "opengl"], "--profile"),
        (vec!["export", "sample", o, "--profile", "maps", "--format", "png"], "cannot be used with"),
        (vec!["export", "sample", o, "--profile", "materialx", "--displacement-scale", "NaN"], "displacement-scale"),
        (vec!["export", "sample", o, "--displacement-scale", "2"], "--profile"),
        (vec!["export", "sample", o, "--profile", "materialx", "--displacement-scale=1e100"], "displacement-scale"),
        (vec!["export", "sample", o, "--profile", "materialx", "--displacement-scale=-1"], "displacement-scale"),
        (vec!["export", "sample", o, "--out", o], "cannot be used with"),
        (vec!["export", "sample"], "required"),
        (vec!["export", "sample", o, "--graph", "1", "--graph-path", "1"], "cannot be used with"),
        (vec!["cook", "sample", "--set", "novalue"], "<identifier>=<value>"),
        (vec!["cook", "sample", "--set", "=3"], "<identifier>=<value>"),
        (vec!["cook", "sample", "--input", "x"], "<identifier>=<value>"),
        (vec!["publish", "sample", o], "required"),
        (vec!["render", "sample", o, "--size", "10"], "<W>x<H>"),
        (vec!["render", "sample", o, "--view", "4d"], "--view"),
        (vec!["render", "sample", o, "--scene", "nope"], "is not a scene"),
        (vec!["render", "sample", o, "--yaw", "NaN"], "--yaw"),
        (vec!["render", "sample", o, "--node", "999999"], "--view 2d"),
        (vec!["render", "sample", o, "--view", "2d", "--yaw", "5"], "3D view"),
        (vec!["render", "sample", o, "--view", "2d", "--hq"], "3D view"),
        (vec!["run", "sample", "graph.cook", "{not json"], "not JSON"),
        (vec!["mcp", "--token", "abcdefghijklmnop"], "--bridge"),
        (vec!["mcp", "--bridge", "9878", "--read-root", o], "headless server"),
        (vec!["mcp", "--bridge", "99999"], "--bridge"),
        (vec!["serve", "--port", "http"], "--port"),
    ] {
        let message = usage_error(&args);
        assert!(message.contains(expect), "{args:?}: {message}");
    }
    assert!(!out.exists());
    assert!(std::fs::read_dir(&dir).unwrap().next().is_none());

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_value_starting_with_a_dash_is_written_after_a_double_dash_and_negative_numbers_are_taken_where_they_mean_something() {
    let got = invoke(["info", "--", "-odd.sbs"]);
    assert_eq!(got.code, 1);
    assert!(got.err.contains("-odd.sbs"), "{}", got.err);

    // A value flag must leave the next flag unconsumed
    usage_error(&["render", "sample", "o.png", "--scene", "--hq"]);

    // Angle arguments accept negative values
    let dir = workdir("negative");
    let png = dir.join("n.png");
    let got = invoke(argv(&[&"render", &"sample", &png, &"--size", &"16x16", &"--yaw", &"-30", &"--pitch", &"-10"]));
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(png.exists());
    let report: serde_json::Value = serde_json::from_str(&got.out).unwrap();
    assert_eq!((report["width"].as_u64(), report["height"].as_u64()), (Some(16), Some(16)));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn commands_nodes_info_and_cook_print_json() {
    for args in [vec!["commands"], vec!["commands", "--filter", "graph"], vec!["nodes", "--category", "noise"], vec!["info", "sample"], vec!["cook", "sample"]]
    {
        let got = invoke(&args);
        assert_eq!((got.code, got.err.as_str()), (0, ""), "{args:?}");
        assert!(serde_json::from_str::<serde_json::Value>(&got.out).is_ok(), "{args:?}: {}", got.out);
    }
}

#[test]
fn new_run_publish_and_export_through_files() {
    let dir = workdir("files");
    let source = package(&dir, "source.sbs");
    let s = source.to_str().unwrap();
    let got = invoke(["run", s, "graph.cook"]);
    assert_eq!((got.code, got.err.as_str()), (0, ""));
    let mcmat = dir.join("oak.mcmat");
    let got = invoke(["publish", s, mcmat.to_str().unwrap(), "--graph", "Oak"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(mcmat.exists());
    let folder = dir.join("maps");
    let got = invoke(["export", mcmat.to_str().unwrap(), folder.to_str().unwrap(), "--profile", "maps", "--size", "16"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(folder.is_dir());
    let again = dir.join("maps2");
    let got = invoke(["export", mcmat.to_str().unwrap(), "--out", again.to_str().unwrap(), "--profile", "maps", "--size", "16"]);
    assert_eq!(got.code, 0, "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn export_selects_maps_and_controls_stored_color() {
    let dir = workdir("export-color");
    let source = package(&dir, "source.sbs");

    // A linear midpoint distinguishes raw samples from sRGB encoding.
    let project = materialcraft_engine::formats::sbs::read_sbs(&std::fs::read(&source).unwrap(), "source", &|_| None).unwrap();
    let graph = &project.pkg.graphs[0];
    let base = graph.nodes.iter().find(|node| node.def == "output" && materialcraft_engine::eval::identifier(node) == "basecolor").unwrap();
    let input = graph.input_of(base.id, "input").unwrap().from;
    let midpoint = serde_json::json!({"id": input.0, "param": "color", "value": [0.5, 0.5, 0.5, 1.0]}).to_string();
    let edit = invoke(argv(&[&"run", &source, &"graph.node.param", &midpoint, &"-o", &source, &"--in-place"]));
    assert_eq!(edit.code, 0, "{}", edit.err);

    let all = dir.join("all");
    let one = dir.join("one");
    let override_only = dir.join("override");
    let read = |folder: &std::path::Path| materialcraft_engine::formats::decode(&std::fs::read(folder.join("basecolor.png")).unwrap(), true).unwrap();

    let default = invoke(argv(&[&"export", &source, &all, &"--pattern", &"$(identifier)"]));
    let linear = invoke(argv(&[&"export", &source, &one, &"--pattern", &"$(identifier)", &"--output-id", &"basecolor", &"--color-space", &"basecolor=Linear"]));
    let raw = invoke(argv(&[&"export", &source, &override_only, &"--pattern", &"$(identifier)", &"--color-space", &"basecolor=raw"]));

    assert_eq!(default.code, 0, "{}", default.err);
    assert_eq!(linear.code, 0, "{}", linear.err);
    assert_eq!(raw.code, 0, "{}", raw.err);
    assert_eq!(std::fs::read_dir(&all).unwrap().count(), 6);
    assert_eq!(std::fs::read_dir(&one).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&override_only).unwrap().count(), 6);

    // Compare stored values before any sRGB decoding
    let image = read(&all);
    assert_eq!((image.width(), image.height()), (16, 16));
    assert!((image.get(0, 0, false)[0] - 0.735).abs() < 0.01);
    assert!((read(&one).get(0, 0, false)[0] - 0.5).abs() < 0.01);
    assert!((read(&override_only).get(0, 0, false)[0] - 0.5).abs() < 0.01);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn maps_profile_reports_each_selected_encoding_and_size() {
    let dir = workdir("export-profile");
    let source = package(&dir, "source.sbs");
    let folder = dir.join("maps");

    let got = invoke([
        "export",
        source.to_str().unwrap(),
        folder.to_str().unwrap(),
        "--profile",
        "maps",
        "--size",
        "32x16",
        "--output-id",
        "basecolor",
        "--output-id",
        "roughness",
        "--color-space",
        "basecolor=raw",
        "--color-space",
        "roughness=srgb",
    ]);

    assert_eq!(got.code, 0, "{}", got.err);

    let report: serde_json::Value = serde_json::from_str(&got.out).unwrap();
    let maps = report["maps"].as_array().unwrap();

    assert_eq!(maps.len(), 2);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);

    for (id, space) in [("basecolor", "linear"), ("roughness", "srgb")] {
        let map = maps.iter().find(|map| map["identifier"] == id).unwrap();
        assert_eq!(map["colorSpace"], space);
        assert_eq!(map["size"], serde_json::json!([32, 16]));
        assert!(folder.join(map["file"].as_str().unwrap()).is_file());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn selected_materialx_export_preserves_an_existing_document() {
    let dir = workdir("export-selected-materialx");
    let source = package(&dir, "source.sbs");
    let folder = dir.join("published");
    let export =
        |target: &std::path::Path| invoke(["export", source.to_str().unwrap(), target.to_str().unwrap(), "--profile", "materialx", "--output-id", "basecolor"]);
    let first = invoke(["export", source.to_str().unwrap(), folder.to_str().unwrap(), "--profile", "materialx"]);

    assert_eq!(first.code, 0, "{}", first.err);

    let document = folder.join("material.mtlx");
    let before = std::fs::read(&document).unwrap();
    let count = std::fs::read_dir(&folder).unwrap().count();
    let refused = export(&folder);

    assert_ne!(refused.code, 0);
    assert!(refused.err.contains("material.mtlx"), "{}", refused.err);
    assert_eq!(std::fs::read(document).unwrap(), before);
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), count);

    let separate = export(&dir.join("inspection"));
    assert_eq!(separate.code, 0, "{}", separate.err);

    let report: serde_json::Value = serde_json::from_str(&separate.out).unwrap();
    assert_eq!(report["maps"].as_array().unwrap().len(), 1);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unknown_export_outputs_leave_the_destination_untouched() {
    let dir = workdir("export-unknown");
    let source = package(&dir, "source.sbs");
    let folder = dir.join("never");

    for (flag, value) in [("--output-id", "missing"), ("--color-space", "missing=raw")] {
        let got = invoke(argv(&[&"export", &source, &folder, &flag, &value]));

        assert_eq!(got.code, 1, "{}", got.err);
        assert!(got.err.contains("no output `missing`"), "{}", got.err);
        assert!(!folder.exists());
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn an_output_that_would_replace_an_input_is_refused_without_in_place() {
    let dir = workdir("replace");
    let source = package(&dir, "a.sbs");
    let a = source.to_str().unwrap();
    let before = std::fs::read(&source).unwrap();
    let again = dir.join(".").join("a.sbs");
    let again = again.to_str().unwrap();

    // A bare output name writes an archive beside the SBS and protects it against accidental replacement
    let stem = dir.join("a");
    let stem = stem.to_str().unwrap();
    let archive = dir.join("a.mcraft");
    let made = invoke(["run", a, "graph.cook", "-o", stem]);
    assert_eq!(made.code, 0, "{}", made.err);
    let archive_before = std::fs::read(&archive).unwrap();
    assert!(materialcraft_engine::formats::project::is_archive(&archive_before));
    assert_eq!(std::fs::read(&source).unwrap(), before);

    for args in [
        vec!["run", a, "graph.cook", "-o", a],
        vec!["run", a, "graph.cook", "-o", again],
        vec!["run", archive.to_str().unwrap(), "graph.cook", "-o", stem],
        vec!["render", a, again],
    ] {
        let message = usage_error(&args);
        assert!(message.contains("would replace"), "{args:?}: {message}");
    }
    assert_eq!(std::fs::read(&source).unwrap(), before, "a refused command changes nothing");
    assert_eq!(std::fs::read(&archive).unwrap(), archive_before);

    // In-place replacement requires the input path as the output
    let got = invoke(["run", a, "graph.cook", "-o", a, "--in-place"]);
    assert_eq!(got.code, 0, "{}", got.err);
    let elsewhere = dir.join("b.sbs");
    assert!(usage_error(&["run", a, "graph.cook", "-o", elsewhere.to_str().unwrap(), "--in-place"]).contains("--in-place"));
    usage_error(&["run", a, "graph.cook", "--in-place"]);
    assert!(!elsewhere.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// `publish` writes `<OUT>.mcmat`: `a.sbs` published as `a.sbs` is a separate file, while a suffix-less
/// name for the published input replaces it.
#[test]
fn publish_compares_the_file_it_writes_with_its_input() {
    let dir = workdir("publish-destination");
    let source = package(&dir, "a.sbs");
    let a = source.to_str().unwrap();
    let got = invoke(["publish", a, a, "--graph", "Oak"]);
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(dir.join("a.sbs.mcmat").exists());
    let mcmat = dir.join("oak.mcmat");
    let got = invoke(["publish", a, mcmat.to_str().unwrap(), "--graph", "Oak"]);
    assert_eq!(got.code, 0, "{}", got.err);
    let before = std::fs::read(&mcmat).unwrap();
    let stem = dir.join("oak");
    let stem = stem.to_str().unwrap();
    let message = usage_error(&["publish", mcmat.to_str().unwrap(), stem, "--graph", "Oak"]);
    assert!(message.contains("would replace"), "{message}");
    assert_eq!(std::fs::read(&mcmat).unwrap(), before, "a refused publish changes nothing");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_runs_a_script_and_a_failing_step_fails_the_command() {
    let dir = workdir("batch");
    let good = dir.join("good.json");
    std::fs::write(&good, r#"[{"id": "graph.cook", "params": {}}]"#).unwrap();
    let got = invoke(argv(&[&"batch", &good]));
    assert_eq!((got.code, got.err.as_str()), (0, ""), "{}", got.out);
    let bad = dir.join("bad.json");
    std::fs::write(&bad, r#"[{"id": "no.such.command"}]"#).unwrap();
    let got = invoke(argv(&[&"batch", &bad]));
    assert_eq!(got.code, 1);
    assert!(got.err.contains("the batch stopped at an error"), "{}", got.err);
    let junk = dir.join("junk.json");
    std::fs::write(&junk, "[").unwrap();
    let got = invoke(argv(&[&"batch", &junk]));
    assert_eq!(got.code, 1);
    assert!(got.err.starts_with("error: script: "), "{}", got.err);
    let got = invoke(argv(&[&"batch", &dir.join("missing.json")]));
    assert_eq!(got.code, 1);
    assert!(got.err.contains("missing.json"), "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_failed_command_exits_1_with_the_message_on_stderr() {
    let got = invoke(["run", "sample", "no.such.command"]);
    assert_eq!((got.code, got.out.as_str()), (1, ""));
    assert!(got.err.starts_with("error: "), "{}", got.err);
    let got = invoke(["info", "missing.sbs"]);
    assert_eq!(got.code, 1);
    assert!(got.err.starts_with("error: ") && got.err.contains("missing.sbs"), "{}", got.err);
}

#[test]
fn the_launchers_nightly_protocol_is_refused_before_any_subcommand() {
    for args in [vec!["--launch-profile", "nightly-v1", "--version"], vec!["--profile-root=/tmp/p", "--version"], vec!["info", "sample", "--launch-profile=x"]]
    {
        let message = usage_error(&args);
        assert!(message.contains("Nightly GUI's protocol"), "{args:?}: {message}");
    }
    assert_eq!(invoke(["run", "sample", "graph.cook", "{}", "-o", "x.sbs", "--in-place"]).code, 2);
}

#[cfg(unix)]
#[test]
fn a_path_that_is_not_valid_unicode_reaches_the_command() {
    use std::os::unix::ffi::OsStringExt;
    let dir = workdir("non-unicode");

    // Render uses the operating system path directly
    let png = dir.join(OsString::from_vec(b"caf\xe9.png".to_vec()));
    let got = invoke(argv(&[&"render", &"sample", &png, &"--size", &"8x8"]));
    assert_eq!(got.code, 0, "{}", got.err);
    assert!(png.exists());

    // JSON command paths require Unicode
    let input = dir.join(OsString::from_vec(b"in-\xff.sbs".to_vec()));
    let got = invoke(argv(&[&"info", &input]));
    assert_eq!(got.code, 1);
    assert!(got.err.contains("the path is not valid Unicode") && got.err.contains("in-"), "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_closed_stdout_is_not_an_error() {
    struct Closed;
    impl std::io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut err = Vec::new();
    assert_eq!(materialcraft_cli::run(["commands"], &mut Closed, &mut err), 0);
    assert_eq!(materialcraft_cli::run(["--help"], &mut Closed, &mut err), 0);
    assert!(err.is_empty());
}

/// The checks added with the clap port: a template the engine doesn't make, a displacement scale
/// without MaterialX, `--when-closed` with a window it can't use, and `--full` on a material.
/// Each is refused before anything is written, and each exits 2 as a usage error.
#[test]
fn the_port_checks_refuse_before_any_file_is_written() {
    let dir = workdir("port-checks");
    let source = package(&dir, "a.sbs");
    let a = source.to_str().unwrap();
    let out = dir.join("out.sbs");
    let out = out.to_str().unwrap();
    assert!(usage_error(&["new", "bogus", out]).contains("is not a template"));

    // Only the MaterialX profile accepts a displacement scale
    assert!(usage_error(&["export", a, "dir", "--profile", "maps", "--displacement-scale", "2"]).contains("MaterialX"));
    assert!(usage_error(&["mcp", "--when-closed", "later"]).contains("launch, headless or error"));
    assert!(usage_error(&["mcp", "--headless", "--when-closed", "error"]).contains("--when-closed"));
    assert!(usage_error(&["mcp", "--bridge", "9878", "--when-closed", "error"]).contains("--when-closed"));
    assert!(usage_error(&["cook", a, "--full", "--size", "16"]).contains("--full applies to a graph cook"));

    // The usage error takes precedence over the missing input file
    assert!(usage_error(&["cook", "missing.mcmat", "--full"]).contains("--full applies to a graph cook"));
    assert!(!dir.join("out.sbs").exists());
    std::fs::remove_dir_all(dir).unwrap();
}

/// `--format` takes the engine's spellings: a leading dot and any case, as the request accepted before.
#[test]
fn export_format_accepts_a_leading_dot_and_any_case() {
    let dir = workdir("format-case");
    let source = package(&dir, "a.sbs");
    let folder = dir.join("out");
    std::fs::create_dir_all(&folder).unwrap();
    for extension in [".PNG", ".DdS"] {
        let got =
            invoke([OsString::from("export"), source.clone().into(), folder.clone().into(), "--format".into(), extension.into(), "--size".into(), "16".into()]);
        assert_eq!(got.code, 0, "{}", got.err);
        let wrote_file = std::fs::read_dir(&folder).unwrap().any(|e| e.unwrap().path().extension().is_some_and(|x| x.eq_ignore_ascii_case(&extension[1..])));
        assert!(wrote_file, "a file is written for --format {extension}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// A result that cannot be written fails the command, unlike a closed pipe.
#[test]
fn a_result_that_cannot_be_written_fails_the_command() {
    struct Full;
    impl std::io::Write for Full {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::Other.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut err = Vec::new();
    assert_eq!(materialcraft_cli::run(["commands"], &mut Full, &mut err), 1);
    assert!(String::from_utf8_lossy(&err).starts_with("error: cannot write the result"), "{}", String::from_utf8_lossy(&err));
    let mut err = Vec::new();
    assert_eq!(materialcraft_cli::run(["--help"], &mut Full, &mut err), 1);
    assert!(String::from_utf8_lossy(&err).starts_with("error: cannot write the result"), "{}", String::from_utf8_lossy(&err));
}

/// `--displacement` scales the 3D relief with or without `--hq`, since each render uses it.
#[test]
fn displacement_renders_with_and_without_hq() {
    let dir = workdir("displacement");
    for (name, hq) in [("plain.png", None), ("hq.png", Some("--hq"))] {
        let png = dir.join(name);
        let mut args = vec!["render", "sample", png.to_str().unwrap(), "--size", "16x16", "--displacement", "0.1"];
        args.extend(hq);
        let got = invoke(&args);
        assert_eq!(got.code, 0, "{name}: {}", got.err);
        assert!(png.exists(), "{name}");
    }
    std::fs::remove_dir_all(dir).unwrap();
}

/// `--node` is the 2D view's output: with `--view 2d` it is accepted, and it is not a usage error in any case.
#[test]
fn a_node_renders_with_the_2d_view() {
    let dir = workdir("node-2d");
    let png = dir.join("node.png");
    let got = invoke(["render", "sample", png.to_str().unwrap(), "--view", "2d", "--node", "0"]);
    assert_ne!(got.code, 2, "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A MaterialX displacement scale of zero, or any positive value the engine's f32 holds, is not a usage error.
#[test]
fn a_displacement_scale_in_range_is_accepted() {
    let dir = workdir("scale");
    let source = package(&dir, "a.sbs");
    let folder = dir.join("out");
    let got =
        invoke([OsString::from("export"), source.into(), folder.into(), "--profile".into(), "materialx".into(), "--displacement-scale".into(), "0".into()]);
    assert_ne!(got.code, 2, "{}", got.err);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn info_reports_missing_library_references_as_warnings() {
    use materialcraft_engine::core::{Graph, GraphInstance, Package};

    let dir = workdir("missing-library-info");
    let path = dir.join("missing.sbs");
    let mut graph = Graph::new("Caller");
    let id = graph.add_node("graph_instance", [0.0; 2]);
    graph.node_mut(id).unwrap().instance = Some(GraphInstance {
        label: String::new(),
        package: "sbs://materialcraft-test-missing-library.sbs".into(),
        graph: "Missing".into(),
        inputs: Vec::new(),
        outputs: Vec::new(),
        defaults: Default::default(),
    });
    let mut package = Package::new("Missing reference");
    package.graphs.push(graph);
    std::fs::write(&path, materialcraft_engine::formats::sbs::write_sbs(&package).unwrap()).unwrap();

    let got = invoke(argv(&[&"info", &path]));
    let info: serde_json::Value = serde_json::from_str(&got.out).unwrap();

    assert_eq!(got.code, 0, "{}", got.err);
    assert!(info["package"]["warnings"].as_array().is_some_and(|warnings| !warnings.is_empty()));
    assert!(invoke(["--help"]).out.contains("load warning"));

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn run_output_warns_when_sbs_uses_the_builtin_font() {
    let dir = workdir("font-run");
    let path = dir.join("text.sbs");
    let got = invoke(argv(&[
        &"run",
        &"sample",
        &"graph.node.add",
        &r#"{"def":"text","params":{"text":"Test","fontdata":"materialcraft://font/stroke"}}"#,
        &"-o",
        &path,
    ]));

    assert_eq!(got.code, 0, "{}", got.err);
    assert!(path.is_file());
    assert!(got.err.contains("built-in stroke font"));

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn batch_output_warns_when_sbs_uses_the_builtin_font() {
    let dir = workdir("font-batch");
    let script = dir.join("script.json");
    let path = dir.join("text.sbs");
    std::fs::write(
        &script,
        serde_json::to_vec(&serde_json::json!({
            "steps": [{"id": "graph.node.add", "params": {"def": "text", "params": {"text": "Test", "fontdata": "materialcraft://font/stroke"}}}],
            "save": path,
        }))
        .unwrap(),
    )
    .unwrap();

    let got = invoke(argv(&[&"batch", &script]));

    assert_eq!(got.code, 0, "{}", got.err);
    assert!(path.is_file());
    assert!(got.err.contains("built-in stroke font"));

    std::fs::remove_dir_all(dir).unwrap();
}
