//! Workspace tooling: `cargo xtask <command>`.
//!
//! Pure Rust (std + serde_json). `cargo` itself is invoked through `std::process::Command`.

mod ico;
mod layers;
mod shards;
mod version;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  layers          enforce the crate dependency layering (xtask/src/layers.rs)
  wasm            cargo check --target wasm32-unknown-unknown for the wasm crates and the web app
  ci              fmt --check, layers, clippy -D warnings, test, wasm (stops at the first failure)
  ci --lint       fmt --check, layers, clippy -D warnings, wasm (the CI lint leg)
  ci --shard      run the test shard named by GATE_SHARD of GATE_SHARDS (xtask/src/shards.rs)
  version [set X.Y.Z[-pre]]
                  print the workspace version, or set it (Cargo.toml + Cargo.lock)
  ico <out.ico> <in.png>...
                  pack square PNGs (<= 256 px) into a Windows .ico (see packaging/icons.sh)
  icns <out.icns> <in.png>...
                  pack square PNGs (16-1024 px) into a macOS .icns (see packaging/icons.sh)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest: Vec<&str> = args.iter().skip(1).map(String::as_str).collect();
    let result = match args.first().map(String::as_str) {
        Some("layers") => cmd_layers(),
        Some("wasm") => cmd_wasm(),
        Some("ci") => cmd_ci(&rest),
        Some("version") => version::run(&root(), &rest),
        Some("ico") => ico::run_ico(&rest),
        Some("icns") => ico::run_icns(&rest),
        Some("-h" | "--help" | "help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Workspace root (parent of the xtask crate).
pub fn root() -> PathBuf {
    let xtask = Path::new(env!("CARGO_MANIFEST_DIR"));
    xtask.parent().unwrap_or(xtask).to_path_buf()
}

pub fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    c
}

pub fn run(mut cmd: Command, what: &str) -> Result<(), String> {
    eprintln!("$ {what}");
    let status = cmd.status().map_err(|e| format!("{what}: failed to spawn: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("{what}: exited with {status}")) }
}

/// `cargo metadata --no-deps`: the workspace members and their declared dependencies.
fn metadata() -> Result<serde_json::Value, String> {
    let out = cargo().args(["metadata", "--format-version", "1", "--no-deps"]).output().map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!("cargo metadata failed:\n{}", String::from_utf8_lossy(&out.stderr)));
    }

    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

fn cmd_layers() -> Result<(), String> {
    let crates = layers::from_metadata(&metadata()?)?;
    println!("Dependency layering (xtask/src/layers.rs)\n");
    for (dir, _) in layers::TABLE {
        let present = crates.iter().any(|c| c.name == layers::package(dir));
        if !present {
            if root().join("crates").join(dir).join("Cargo.toml").is_file() {
                println!("note: crates/{dir} has a Cargo.toml but is not a workspace member; not checked");
            } else {
                println!("skip: crates/{dir} (no Cargo.toml yet)");
            }
        }
    }

    println!("\n{:<28} {:<8} workspace deps", "crate", "layer");
    for c in &crates {
        let ws: Vec<&str> = c.deps.iter().filter(|d| d.workspace).map(|d| d.name.as_str()).collect();
        println!("{:<28} {:<8} {}", c.name, layers::describe(&c.name), ws.join(", "));
    }

    let violations = layers::check(&crates);
    println!();
    if violations.is_empty() {
        println!("OK: {} crates, no layering violations.", crates.len());
        Ok(())
    } else {
        println!("{} violation(s):", violations.len());
        for v in &violations {
            println!("  - {v}");
        }

        Err(format!("{} layering violation(s)", violations.len()))
    }
}

/// Packages that must build for wasm32-unknown-unknown, in dependency order.
const WASM_PACKAGES: &[&str] = &[
    "materialcraft-geom",
    "materialcraft-nodes",
    "materialcraft-eval",
    "materialcraft-formats",
    "materialcraft-engine",
    "materialcraft-render",
    "materialcraft-ui-egui",
    "materialcraft-web",
];

fn cmd_wasm() -> Result<(), String> {
    let members = layers::from_metadata(&metadata()?)?;
    let mut results = Vec::new();
    for pkg in WASM_PACKAGES {
        if !members.iter().any(|c| c.name == *pkg) {
            println!("skip: {pkg} (not a workspace member yet)");
            continue;
        }

        // One package per invocation, so no crate passes only thanks to features another enables
        let mut c = cargo();
        c.args(["check", "--target", "wasm32-unknown-unknown", "-p", pkg]);
        let ok = run(c, &format!("cargo check --target wasm32-unknown-unknown -p {pkg}")).is_ok();
        results.push((*pkg, ok));
    }

    println!("\nwasm32-unknown-unknown check:");
    for (p, ok) in &results {
        println!("  {:<6} {p}", if *ok { "ok" } else { "FAIL" });
    }
    let failed = results.iter().filter(|r| !r.1).count();
    if failed == 0 { Ok(()) } else { Err(format!("{failed} package(s) failed the wasm check")) }
}

/// One named step of a `ci` mode; the steps run in order and stop at the first failure.
type Step = (String, Box<dyn Fn() -> Result<(), String>>);

fn cargo_step(args: &[&str]) -> Box<dyn Fn() -> Result<(), String>> {
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    Box::new(move || {
        let mut c = cargo();
        c.args(&args);
        run(c, &format!("cargo {}", args.join(" ")))
    })
}

fn named(name: &str, step: Box<dyn Fn() -> Result<(), String>>) -> Step {
    (name.to_string(), step)
}

fn cmd_ci(options: &[&str]) -> Result<(), String> {
    match options {
        [] => cmd_ci_full(),
        ["--lint"] => cmd_ci_lint(),
        ["--shard"] => cmd_ci_shard(),
        _ => Err(format!("unknown ci option(s) {options:?}; usage: cargo xtask ci [--lint | --shard]")),
    }
}

/// The full serial gate: every check, with the whole workspace's tests in one `cargo test`.
fn cmd_ci_full() -> Result<(), String> {
    // Reject invalid dependency layering before spending time compiling and running the workspace
    let steps: Vec<Step> = vec![
        named("fmt", cargo_step(&["fmt", "--all", "--", "--check"])),
        named("layers", Box::new(cmd_layers)),
        named("clippy", cargo_step(&["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"])),
        named("test", cargo_step(&["test", "--workspace"])),
        named("wasm", Box::new(cmd_wasm)),
    ];
    run_steps(&steps)
}

/// The CI lint leg: everything in the full gate except the tests.
fn cmd_ci_lint() -> Result<(), String> {
    let steps: Vec<Step> = vec![
        named("fmt", cargo_step(&["fmt", "--all", "--", "--check"])),
        named("layers", Box::new(cmd_layers)),
        named("clippy", cargo_step(&["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"])),
        named("wasm", Box::new(cmd_wasm)),
    ];
    run_steps(&steps)
}

/// One test shard of the CI gate, chosen by the gate's `GATE_SHARD` and `GATE_SHARDS`.
fn cmd_ci_shard() -> Result<(), String> {
    let index = shards::parse_shard(std::env::var("GATE_SHARD").ok().as_deref(), std::env::var("GATE_SHARDS").ok().as_deref())?;
    let full = shards::full_tests(std::env::var("CRAFT_CI_FULL_TESTS").ok().as_deref());
    let windows = cfg!(windows);
    let (commands, applied) = shards::apply_portable(index, shards::shard_commands(index)?, windows, full);
    if !windows {
        eprintln!("ci --shard: Linux runs the full suite");
    } else if full {
        eprintln!("ci --shard: full run (CRAFT_CI_FULL_TESTS), no Windows allowlist applied");
    } else if applied.is_empty() {
        eprintln!("ci --shard: Windows allowlist applies to no test in shard {index}");
    } else {
        eprintln!("ci --shard: Windows allowlist applied in shard {index}:");
        for entry in &applied {
            eprintln!("  skip {} `{}` in {} ({})", entry.package, entry.prefix, entry.binary, entry.why);
        }
    }
    let steps: Vec<Step> = commands
        .iter()
        .map(|args| {
            let words: Vec<&str> = args.iter().map(String::as_str).collect();
            named(&format!("shard {index}/{}: cargo {}", shards::SHARD_COUNT, words.join(" ")), cargo_step(&words))
        })
        .collect();
    run_steps(&steps)
}

fn run_steps(steps: &[Step]) -> Result<(), String> {
    for (i, (name, step)) in steps.iter().enumerate() {
        eprintln!("\n=== ci: {name} ===");
        if let Err(e) = step() {
            println!("\nCI summary:");
            for (done, _) in &steps[..i] {
                println!("  ok    {done}");
            }
            println!("  FAIL  {name}: {e}");
            for (skipped, _) in steps.iter().skip(i + 1) {
                println!("  skip  {skipped}");
            }
            return Err(format!("ci failed at `{name}`"));
        }
    }

    println!("\nCI summary: all {} steps passed", steps.len());
    Ok(())
}
