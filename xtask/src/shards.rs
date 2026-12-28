//! The test shards of the CI gate. `cargo xtask ci --shard` runs one of them; the gate sets
//! `GATE_SHARD` (1..=N) and `GATE_SHARDS` (N) on each shard leg.
//!
//! Together the shards run every test that `cargo test --workspace` runs. Shards 1 to 3 split the
//! ui crate's tests by module filter; shards 4 and 5 split the other members by package. Every
//! shard runs on both Linux and Windows.

use std::collections::BTreeSet;
use std::path::Path;

/// Shards in the map. The gate's `test-shards` input must be the same number.
pub const SHARD_COUNT: usize = 5;

/// The ui crate, whose lib and `tests/it` binaries are split across shards 1 to 3.
pub const UI_CRATE: &str = "materialcraft-ui-egui";

/// The ui crate's directory, relative to the workspace root.
pub const UI_CRATE_DIR: &str = "crates/ui-egui";

// A filter is a libtest substring of a test path, so `view3d::` matches every test in the `view3d`
// module of both the lib and `tests/it` binaries. Shard 3 runs every ui test the two lists miss,
// by skipping the same substrings.
//
// Balance: estimated from the measured Windows run, not timed per module. The lib binary ran 596 s
// for 619 tests and `tests/it` 632 s for 122, about five lib tests each, so each module's `#[test]`
// count per file is weighted by that. The estimates come out at about 416, 426 and 410 s. Rebalance
// when a shard takes over 1.5x the others.
// `properties::` is the lib's property module (`#[path = "property/mod.rs"]`) and also matches the
// `graph_properties` integration module, so that module runs with it.
const UI_SHARD_1_FILTERS: &[&str] = &["view3d::", "properties::", "numeric_input::", "color_pickers::"];

const UI_SHARD_2_FILTERS: &[&str] = &[
    "view2d::",
    "preferences_window::",
    "canvas_focus::",
    "graph_toolbar::",
    "agent_requests::",
    "menus::",
    "library::",
    "web_files::",
    "slider_round_values::",
    "native_dialogs::",
];

/// Shard 4: render, nodes and engine. Measured on Windows: render lib 237 s, nodes 74 s, engine 53 s.
const SHARD_4_PACKAGES: &[&str] = &["materialcraft-render", "materialcraft-nodes", "materialcraft-engine"];

/// Shard 5: the remaining members other than the ui crate, with the CLI, web app and xtask.
const SHARD_5_PACKAGES: &[&str] = &[
    "materialcraft-geom",
    "materialcraft-eval",
    "materialcraft-formats",
    "materialcraft-automation",
    "materialcraft",
    "materialcraft-cli",
    "materialcraft-web",
    "xtask",
];

/// Validates the gate's `GATE_SHARD` (1-based) and `GATE_SHARDS`, returning the shard index.
pub fn parse_shard(index: Option<&str>, count: Option<&str>) -> Result<usize, String> {
    let count_text = count.ok_or("GATE_SHARDS is not set; the gate sets it to the shard count on each shard leg")?;
    let count: usize = count_text.trim().parse().map_err(|_| format!("GATE_SHARDS must be a whole number, got `{count_text}`"))?;
    if count != SHARD_COUNT {
        return Err(format!(
            "GATE_SHARDS is {count}, but the shard map has {SHARD_COUNT} shards; set the gate's test-shards to {SHARD_COUNT} or update xtask/src/shards.rs"
        ));
    }

    let index_text = index.ok_or("GATE_SHARD is not set; the gate sets it to 1..=GATE_SHARDS on each shard leg")?;
    let index: usize = index_text.trim().parse().map_err(|_| format!("GATE_SHARD must be a whole number, got `{index_text}`"))?;
    if !(1..=SHARD_COUNT).contains(&index) {
        return Err(format!("GATE_SHARD must be between 1 and {SHARD_COUNT}, got {index}"));
    }

    Ok(index)
}

/// The cargo arguments (after `cargo`) that shard `index` runs, in order.
pub fn shard_commands(index: usize) -> Result<Vec<Vec<String>>, String> {
    let ui_test = || words(&["test", "--locked", "-p", UI_CRATE, "--lib", "--test", "it", "--"]);
    match index {
        1 => {
            let doctests = words(&["test", "--doc", "--locked", "-p", UI_CRATE]);
            let flatpak = words(&["test", "--locked", "-p", UI_CRATE, "--test", "flatpak_updates"]);
            Ok(vec![with_filters(ui_test(), UI_SHARD_1_FILTERS), doctests, flatpak])
        }
        2 => Ok(vec![with_filters(ui_test(), UI_SHARD_2_FILTERS)]),
        3 => Ok(vec![with_skips(ui_test(), &[UI_SHARD_1_FILTERS, UI_SHARD_2_FILTERS])]),
        4 => Ok(vec![package_tests(SHARD_4_PACKAGES)]),
        5 => Ok(vec![package_tests(SHARD_5_PACKAGES)]),
        _ => Err(format!("shard {index} is not in the shard map (1..={SHARD_COUNT})")),
    }
}

/// Fails when a test target of the ui crate runs in no shard. Shards 1 to 3 name their ui targets
/// explicitly, so a new `tests/` target would otherwise pass CI without ever running.
pub fn check_ui_targets(root: &Path) -> Result<(), String> {
    let discovered = ui_test_targets(&root.join(UI_CRATE_DIR))?;
    let commands = (1..=SHARD_COUNT).map(shard_commands).collect::<Result<Vec<_>, _>>()?.concat();
    let missing = uncovered_ui_targets(&discovered, &commands);
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("ui test target(s) run in no shard: {}; assign them to a shard in xtask/src/shards.rs", missing.join(", ")))
    }
}

/// The ui crate's test targets that no command in `commands` runs, sorted and without duplicates.
///
/// Only commands for the ui crate count. A command with no target selector, or with `--tests` or
/// `--all-targets`, runs every target of its package, so nothing is uncovered. Otherwise `--lib`
/// covers `lib`, `--doc` covers `doc` and `--test <name>` covers `<name>`. Other selectors cover
/// nothing, so their targets are reported; that errs on the side of failing.
pub fn uncovered_ui_targets(discovered: &[String], commands: &[Vec<String>]) -> Vec<String> {
    const TARGET_FLAGS: &[&str] = &["--lib", "--doc", "--test", "--tests", "--bin", "--bins", "--example", "--examples", "--all-targets"];

    let mut covered: BTreeSet<&str> = BTreeSet::new();
    for command in commands.iter().filter(|command| targets_ui(command)) {
        let args = cargo_args(command);
        let selects_all = !args.iter().any(|arg| TARGET_FLAGS.contains(&arg.as_str())) || args.iter().any(|arg| arg == "--tests" || arg == "--all-targets");
        if selects_all {
            return Vec::new();
        }
        for (i, arg) in args.iter().enumerate() {
            match arg.as_str() {
                "--lib" => {
                    covered.insert("lib");
                }
                "--doc" => {
                    covered.insert("doc");
                }
                "--test" => {
                    if let Some(name) = args.get(i + 1) {
                        covered.insert(name.as_str());
                    }
                }
                _ => {}
            }
        }
    }

    let mut missing: Vec<String> = discovered.iter().filter(|target| !covered.contains(target.as_str())).cloned().collect();
    missing.sort();
    missing.dedup();
    missing
}

/// The ui crate's test targets by name, read from its directory: `lib` and `doc`, each `tests/<name>.rs`
/// file, each `tests/<name>/main.rs` directory, and every explicit `[[test]] name`. With
/// `autotests = false` cargo finds no targets in `tests/`, so only the explicit names count.
pub fn ui_test_targets(crate_dir: &Path) -> Result<Vec<String>, String> {
    let manifest_path = crate_dir.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).map_err(|e| format!("{}: {e}", manifest_path.display()))?;
    let mut targets = vec!["lib".to_string(), "doc".to_string()];
    targets.extend(explicit_test_names(&manifest));

    let autotests_off = manifest.lines().any(|line| line.split_whitespace().collect::<String>() == "autotests=false");
    if !autotests_off {
        let tests_dir = crate_dir.join("tests");
        let entries = std::fs::read_dir(&tests_dir).map_err(|e| format!("{}: {e}", tests_dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| format!("{}: {e}", tests_dir.display()))?.path();
            if path.is_dir() && path.join("main.rs").is_file() {
                targets.extend(path.file_name().and_then(|name| name.to_str()).map(str::to_string));
            } else if path.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
                targets.extend(path.file_stem().and_then(|stem| stem.to_str()).map(str::to_string));
            }
        }
    }

    targets.sort();
    targets.dedup();
    Ok(targets)
}

/// The `name` of each `[[test]]` table in a manifest.
fn explicit_test_names(manifest: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_test_table = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_test_table = line == "[[test]]";
        } else if in_test_table {
            let value = line.split_once('=').filter(|(key, _)| key.trim() == "name").map(|(_, value)| value.trim());
            names.extend(value.and_then(|value| value.strip_prefix('"')).and_then(|rest| rest.strip_suffix('"')).map(str::to_string));
        }
    }
    names
}

/// The arguments of a cargo command before its `--` separator, where the target selectors are.
fn cargo_args(command: &[String]) -> &[String] {
    let end = command.iter().position(|arg| arg == "--").unwrap_or(command.len());
    &command[..end]
}

/// Whether a cargo command selects the ui crate.
fn targets_ui(command: &[String]) -> bool {
    cargo_args(command).windows(2).any(|pair| pair[0] == "-p" && pair[1] == UI_CRATE)
}

fn words(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

fn with_filters(mut args: Vec<String>, filters: &[&str]) -> Vec<String> {
    args.extend(filters.iter().map(|filter| (*filter).to_string()));
    args
}

fn with_skips(mut args: Vec<String>, filter_lists: &[&[&str]]) -> Vec<String> {
    for filter in filter_lists.iter().flat_map(|list| list.iter()) {
        args.push("--skip".into());
        args.push((*filter).to_string());
    }
    args
}

fn package_tests(packages: &[&str]) -> Vec<String> {
    let mut args = words(&["test", "--locked"]);
    for package in packages {
        args.push("-p".into());
        args.push((*package).to_string());
    }
    args
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn ui_filters() -> Vec<&'static str> {
        UI_SHARD_1_FILTERS.iter().chain(UI_SHARD_2_FILTERS).copied().collect()
    }

    fn args_of(index: usize) -> Vec<String> {
        shard_commands(index).expect("valid shard").concat()
    }

    fn all_commands() -> Vec<Vec<String>> {
        (1..=SHARD_COUNT).flat_map(|index| shard_commands(index).expect("valid shard")).collect()
    }

    /// The workspace members' package names, from the root manifest and each member's `Cargo.toml`.
    fn member_packages(root: &Path) -> Result<Vec<String>, String> {
        let manifest = std::fs::read_to_string(root.join("Cargo.toml")).map_err(|e| format!("Cargo.toml: {e}"))?;
        let start = manifest.find("members = [").ok_or("Cargo.toml has no `members` list")?;
        let list = &manifest[start..];
        let list = &list[..list.find(']').ok_or("unterminated `members` list")?];

        let mut names = Vec::new();
        for member in list.split('"').skip(1).step_by(2) {
            let text = std::fs::read_to_string(root.join(member).join("Cargo.toml")).map_err(|e| format!("{member}/Cargo.toml: {e}"))?;
            let name = text
                .lines()
                .find_map(|line| line.trim().strip_prefix("name = \"").and_then(|rest| rest.split('"').next()))
                .ok_or_else(|| format!("{member}/Cargo.toml has no package name"))?;
            names.push(name.to_string());
        }

        Ok(names)
    }

    #[test]
    fn every_member_runs_in_exactly_one_shard() {
        let members = member_packages(&crate::root()).expect("workspace members");
        let packages: Vec<&str> = SHARD_4_PACKAGES.iter().chain(SHARD_5_PACKAGES).copied().collect();

        for member in members.iter().filter(|member| member.as_str() != UI_CRATE) {
            let count = packages.iter().filter(|package| **package == member.as_str()).count();
            assert_eq!(count, 1, "{member} runs in {count} shards");
        }
        for package in &packages {
            assert!(members.iter().any(|member| member.as_str() == *package), "{package} is not a workspace member");
        }

        assert!(members.iter().any(|member| member.as_str() == UI_CRATE), "the ui crate is a workspace member");
        assert!(!packages.contains(&UI_CRATE), "the ui crate is split across shards 1 to 3, not a package shard");
    }

    #[test]
    fn ui_filters_do_not_overlap() {
        let filters = ui_filters();

        for (i, first) in filters.iter().enumerate() {
            for second in &filters[i + 1..] {
                assert!(!first.contains(*second) && !second.contains(*first), "`{first}` and `{second}` match each other's tests");
            }
        }
    }

    #[test]
    fn shard_one_and_two_run_their_own_filters_only() {
        let first = args_of(1);
        let second = args_of(2);

        for filter in UI_SHARD_1_FILTERS {
            assert!(first.iter().any(|arg| arg.as_str() == *filter), "shard 1 misses `{filter}`");
        }
        for filter in UI_SHARD_2_FILTERS {
            assert!(!first.iter().any(|arg| arg.as_str() == *filter), "shard 1 runs `{filter}`");
            assert!(second.iter().any(|arg| arg.as_str() == *filter), "shard 2 misses `{filter}`");
        }
        assert!(!second.iter().any(|arg| arg == "--skip"), "shard 2 skips tests instead of filtering");
    }

    #[test]
    fn shard_three_skips_exactly_the_filters_of_shards_one_and_two() {
        let third = args_of(3);
        let separator = third.iter().position(|arg| arg == "--").expect("the filter separator");
        let tail = &third[separator + 1..];
        let expected = ui_filters();

        assert_eq!(tail.len(), 2 * expected.len(), "shard 3 runs a positional filter as well as skipping");
        for (pair, filter) in tail.chunks(2).zip(&expected) {
            assert_eq!(pair[0], "--skip");
            assert_eq!(pair[1].as_str(), *filter);
        }
    }

    #[test]
    fn every_test_command_is_locked() {
        for index in 1..=SHARD_COUNT {
            for command in shard_commands(index).expect("valid shard") {
                assert!(command.iter().any(|arg| arg == "--locked"), "shard {index} runs `{}` unlocked", command.join(" "));
            }
        }
    }

    #[test]
    fn shard_index_out_of_range_is_an_error() {
        assert!(shard_commands(0).is_err());
        assert!(shard_commands(SHARD_COUNT + 1).is_err());
    }

    #[test]
    fn parses_valid_shard_index() {
        let count = SHARD_COUNT.to_string();

        assert_eq!(parse_shard(Some("1"), Some(&count)), Ok(1));
        assert_eq!(parse_shard(Some(&format!(" {SHARD_COUNT} ")), Some(&count)), Ok(SHARD_COUNT));
    }

    #[test]
    fn rejects_bad_shard_environment() {
        let count = SHARD_COUNT.to_string();

        assert!(parse_shard(None, Some(&count)).is_err());
        assert!(parse_shard(Some("1"), None).is_err());
        assert!(parse_shard(Some("0"), Some(&count)).is_err());
        assert!(parse_shard(Some("6"), Some(&count)).is_err());
        assert!(parse_shard(Some("two"), Some(&count)).is_err());
        assert!(parse_shard(Some("1"), Some("3")).is_err());
        assert!(parse_shard(Some("1"), Some("many")).is_err());
    }

    #[test]
    fn every_real_ui_test_target_runs_in_a_shard() {
        let discovered = ui_test_targets(&crate::root().join(UI_CRATE_DIR)).expect("ui test targets");
        assert!(discovered.iter().any(|target| target == "it"), "discovery missed tests/it: {discovered:?}");

        let missing = uncovered_ui_targets(&discovered, &all_commands());
        assert!(missing.is_empty(), "ui test targets run in no shard: {missing:?}");
    }

    #[test]
    fn an_omitted_ui_target_is_reported() {
        let discovered: Vec<String> = ["lib", "it", "brand_new_target"].iter().map(|target| target.to_string()).collect();

        assert_eq!(uncovered_ui_targets(&discovered, &all_commands()), vec!["brand_new_target".to_string()]);
    }

    #[test]
    fn an_unrestricted_ui_command_covers_every_target() {
        let discovered: Vec<String> = ["lib", "it", "brand_new_target"].iter().map(|target| target.to_string()).collect();
        let commands = vec![words(&["test", "--locked", "-p", UI_CRATE, "--"])];

        assert!(uncovered_ui_targets(&discovered, &commands).is_empty());
    }

    #[test]
    fn shards_four_and_five_run_whole_packages() {
        for index in [4, 5] {
            for command in shard_commands(index).expect("valid shard") {
                assert!(
                    !command.iter().any(|arg| matches!(arg.as_str(), "--lib" | "--test" | "--doc")),
                    "shard {index} restricts `{}` to named targets",
                    command.join(" ")
                );
            }
        }
    }

    #[test]
    fn reads_explicit_test_names_from_the_manifest() {
        let manifest = "[package]\nname = \"x\"\n\n[[test]]\nname = \"smoke\"\npath = \"tests/smoke.rs\"\n\n[dependencies]\nname = \"not-a-target\"\n";

        assert_eq!(explicit_test_names(manifest), vec!["smoke".to_string()]);
    }
}
