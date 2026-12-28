//! The test shards of the CI gate. `cargo xtask ci --shard` runs one of them; the gate sets
//! `GATE_SHARD` (1..=N) and `GATE_SHARDS` (N) on each shard leg.
//!
//! Together the shards run every test that `cargo test --workspace` runs. Shards 1 to 3 split the
//! ui crate's tests by module filter; shards 4 and 5 split the other members by package.

/// Shards in the map. The gate's `test-shards` input must be the same number.
pub const SHARD_COUNT: usize = 5;

/// The ui crate, whose lib and `tests/it` binaries are split across shards 1 to 3.
pub const UI_CRATE: &str = "materialcraft-ui-egui";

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

/// A test (or group of tests) that a Windows shard leg skips, because the Linux legs run it in full and
/// it behaves the same on both platforms. Only the listed `prefix` of one binary is skipped; the
/// Windows leg still compiles every test target, so a new test here is not silently unbuilt.
///
/// Audited entries only. The audit rejected any module that uses cfg, GPU, dialogs, processes,
/// filesystem, fonts, threads (rayon), float or SIMD arithmetic that depends on the platform, images,
/// codecs, atomic IO, Unicode, automation or IPC. Unclassified tests stay duplicated on Windows.
pub struct Portable {
    /// The workspace package whose binary holds the test.
    pub package: &'static str,
    /// The binary the prefix was audited in: `lib`, `bin`, or an integration test's name.
    pub binary: &'static str,
    /// A libtest test-path prefix (`module::path::`). It must name a module, never a crate.
    pub prefix: &'static str,
    /// Why the tests are portable.
    pub why: &'static str,
}

/// The Windows allowlist. Shards 4 and 5 apply the entries of their own packages; no other shard does.
/// Every entry is checked by the unit tests in this file: non-empty, in a shard, not a whole crate, unique.
pub const WINDOWS_PORTABLE: &[Portable] = &[
    Portable {
        package: "xtask",
        binary: "bin",
        prefix: "layers::tests::",
        why: "synthetic layer graphs and one serde_json string; no cfg, filesystem, process or floats",
    },
    Portable {
        package: "materialcraft-nodes",
        binary: "lib",
        prefix: "pattern::tile_runs::inactive_children::tests::",
        why: "integer batch scheduling through `ranges`; no floats, images, threads, cfg or filesystem",
    },
    Portable {
        package: "materialcraft-nodes",
        binary: "lib",
        prefix: "parameter::tests::",
        why: "clamping and resolving parameter values against literal bounds with exact IEEE comparisons; catalog reads are static; no GPU, cfg or filesystem",
    },
];

/// Whether this `ci --shard` run is a full run (every test on every platform). The gate passes the
/// result of its `full-ci` label or nightly schedule check, which may arrive as `1` or `true`.
pub fn full_tests(value: Option<&str>) -> bool {
    matches!(value.map(str::trim), Some("1" | "true"))
}

/// The commands a shard leg runs on Windows: every command with the portable allowlist's entries for
/// its packages added as `--skip` filters. Linux, full runs, and doctests are returned unchanged.
/// Also returns the entries that were applied, so the run can print them.
pub fn apply_portable(index: usize, commands: Vec<Vec<String>>, windows: bool, full: bool) -> (Vec<Vec<String>>, Vec<&'static Portable>) {
    if !windows || full {
        return (commands, Vec::new());
    }
    let shard_packages: Vec<&str> = match index {
        4 => SHARD_4_PACKAGES.to_vec(),
        5 => SHARD_5_PACKAGES.to_vec(),
        _ => Vec::new(),
    };

    let mut applied = Vec::new();
    let commands = commands
        .into_iter()
        .map(|mut args| {
            if args.iter().any(|arg| arg == "--doc") {
                return args;
            }
            let packages: Vec<String> = args.windows(2).filter(|pair| pair[0] == "-p").map(|pair| pair[1].clone()).collect();
            let entries: Vec<&'static Portable> = WINDOWS_PORTABLE
                .iter()
                .filter(|entry| packages.iter().any(|package| package == entry.package) && shard_packages.contains(&entry.package))
                .collect();
            if entries.is_empty() {
                return args;
            }
            if !args.iter().any(|arg| arg == "--") {
                args.push("--".into());
            }
            for entry in &entries {
                args.push("--skip".into());
                args.push(entry.prefix.into());
            }
            applied.extend(entries);
            args
        })
        .collect();

    (commands, applied)
}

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
    fn portable_entries_are_valid() {
        let packages: Vec<&str> = SHARD_4_PACKAGES.iter().chain(SHARD_5_PACKAGES).copied().collect();
        assert!(!WINDOWS_PORTABLE.is_empty(), "the Windows allowlist is empty");

        for (i, entry) in WINDOWS_PORTABLE.iter().enumerate() {
            assert!(!entry.binary.is_empty() && !entry.why.is_empty(), "`{}` lacks a binary or a reason", entry.prefix);
            assert!(packages.contains(&entry.package), "`{}` belongs to no shard", entry.package);
            assert_ne!(entry.package, UI_CRATE, "the ui crate is split across shards 1 to 3, not allowlisted by package");

            assert!(entry.prefix.ends_with("::"), "`{}` is not a module path", entry.prefix);
            let segments: Vec<&str> = entry.prefix.trim_end_matches("::").split("::").collect();
            assert!(segments.len() >= 2 && segments.iter().all(|s| !s.is_empty()), "`{}` is not a module path", entry.prefix);
            assert!(!packages.iter().any(|package| entry.prefix.trim_end_matches("::") == *package), "`{}` names a whole crate", entry.prefix);

            for other in &WINDOWS_PORTABLE[i + 1..] {
                assert!(!(other.package == entry.package && other.prefix == entry.prefix), "`{}` is listed twice for {}", entry.prefix, entry.package);
            }
        }
    }

    #[test]
    fn full_runs_are_recognised_from_the_gate_value() {
        assert!(full_tests(Some("true")));
        assert!(full_tests(Some("1")));
        assert!(!full_tests(Some("false")));
        assert!(!full_tests(Some("")));
        assert!(!full_tests(None));
    }

    #[test]
    fn windows_skips_the_allowlist_in_the_shards_that_hold_it() {
        let (four, applied) = apply_portable(4, shard_commands(4).unwrap(), true, false);
        assert!(applied.iter().any(|entry| entry.prefix == "parameter::tests::"));
        assert!(!applied.iter().any(|entry| entry.package == "xtask"));
        let four = four.concat();
        assert!(four.windows(2).any(|pair| pair[0] == "--skip" && pair[1] == "parameter::tests::"));

        let (five, applied) = apply_portable(5, shard_commands(5).unwrap(), true, false);
        assert_eq!(applied.iter().map(|entry| entry.prefix).collect::<Vec<_>>(), ["layers::tests::"]);
        assert!(five.concat().windows(2).any(|pair| pair[0] == "--skip" && pair[1] == "layers::tests::"));
    }

    #[test]
    fn windows_leaves_other_shards_and_doctests_alone() {
        for index in [1, 2, 3] {
            let before = shard_commands(index).unwrap();
            let (after, applied) = apply_portable(index, before.clone(), true, false);
            assert_eq!(after, before, "shard {index} changed");
            assert!(applied.is_empty(), "shard {index} applied entries");
        }
        let doc = words(&["test", "--doc", "--locked", "-p", "materialcraft-nodes"]);
        let (after, _) = apply_portable(4, vec![doc.clone()], true, false);
        assert_eq!(after, vec![doc], "doctests are duplicated per platform");
    }

    #[test]
    fn linux_and_full_runs_skip_nothing() {
        for index in [4, 5] {
            let before = shard_commands(index).unwrap();
            let (linux, applied) = apply_portable(index, before.clone(), false, false);
            assert_eq!(linux, before);
            assert!(applied.is_empty());

            let (full, applied) = apply_portable(index, before.clone(), true, true);
            assert_eq!(full, before);
            assert!(applied.is_empty());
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
}
