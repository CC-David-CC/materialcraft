//! The test shards of the CI gate. `cargo xtask ci --shard` runs one of them; the gate sets
//! `GATE_SHARD` (1..=N) and `GATE_SHARDS` (N) on each shard leg.
//!
//! Together the shards run every test that `cargo test --workspace` runs. Shards 1 to 3 split the
//! ui crate's tests by module filter; shards 4 and 5 split the other members by package. Every
//! shard runs on both Linux and Windows.

use serde_json::Value;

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
    "materialcraft-core",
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

/// Every shard's cargo arguments, in shard order.
pub fn all_shard_commands() -> Result<Vec<Vec<String>>, String> {
    Ok((1..=SHARD_COUNT).map(shard_commands).collect::<Result<Vec<_>, _>>()?.concat())
}

/// A kind of test a target runs as. Each class is run by its own cargo selectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    /// `tests/<name>.rs` or `tests/<name>/main.rs`, whatever its path: `--test <name>` or `--tests`.
    Integration,
    /// The unit tests of a library: `--lib`, `--all-targets`, or no selector.
    LibUnit,
    /// The doc tests of a library: `--doc`, or no selector. `--all-targets` does not run them.
    Doctest,
    /// The unit tests of a binary: `--bin <name>`, `--bins`, `--all-targets`, or no selector.
    BinUnit,
    /// A bench target that runs as a test: `--bench <name>`, `--benches`, `--all-targets`, or no selector.
    Bench,
}

impl Class {
    fn label(self) -> &'static str {
        match self {
            Class::Integration => "integration test",
            Class::LibUnit => "library unit tests",
            Class::Doctest => "doctest",
            Class::BinUnit => "binary unit tests",
            Class::Bench => "bench run as a test",
        }
    }
}

/// The fields of one `cargo metadata` target that the classification reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetRecord {
    pub package: String,
    pub name: String,
    pub kinds: Vec<String>,
    pub test: bool,
    pub doctest: bool,
}

/// A target that runs tests, and the class it runs as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub package: String,
    pub name: String,
    pub class: Class,
}

impl Target {
    fn describe(&self) -> String {
        format!("{} target `{}` ({})", self.package, self.name, self.class.label())
    }
}

/// The `kind` values cargo gives a library target.
const LIB_KINDS: &[&str] = &["lib", "rlib", "dylib", "cdylib", "staticlib", "proc-macro"];

/// The test classes of one target. A library yields its unit class, plus its doctest class when
/// `doctest` is set. An example or build script yields none. Anything unknown or inconsistent is an
/// error, so a new harness kind fails the check instead of being skipped.
pub fn classify(record: &TargetRecord) -> Result<Vec<Class>, String> {
    let kinds: Vec<&str> = record.kinds.iter().map(String::as_str).collect();
    let fail = |why: &str| -> Result<Vec<Class>, String> {
        Err(format!("{} target `{}` (kind {:?}, test {}, doctest {}): {why}", record.package, record.name, kinds, record.test, record.doctest))
    };

    if kinds.is_empty() {
        return fail("no kind");
    }
    if kinds.iter().all(|kind| LIB_KINDS.contains(kind)) {
        if !record.test {
            return fail("library target with test = false");
        }
        let mut classes = vec![Class::LibUnit];
        if record.doctest {
            classes.push(Class::Doctest);
        }
        return Ok(classes);
    }

    let class = match kinds.as_slice() {
        ["test"] => Some(Class::Integration),
        ["bench"] => Some(Class::Bench),
        ["bin"] => Some(Class::BinUnit),
        ["example"] | ["custom-build"] => None,
        _ => return fail("unknown kind, or library kinds mixed with others"),
    };
    if record.doctest {
        return fail("doctest on a target that is not a library");
    }
    match class {
        Some(class) if record.test => Ok(vec![class]),
        Some(_) => fail("test target with test = false"),
        None if record.test => fail("example or build script with test = true"),
        None => Ok(Vec::new()),
    }
}

/// Every test class of every target in `records`, or the first target that does not classify.
pub fn classify_all(records: &[TargetRecord]) -> Result<Vec<Target>, String> {
    let mut targets = Vec::new();
    for record in records {
        for class in classify(record)? {
            targets.push(Target { package: record.package.clone(), name: record.name.clone(), class });
        }
    }
    Ok(targets)
}

/// The target records of `cargo metadata` output. A missing or mistyped field is an error.
pub fn records_from_metadata(metadata: &Value) -> Result<Vec<TargetRecord>, String> {
    let mut records = Vec::new();
    for package in array_of(metadata, "packages", "the output")? {
        let package_name = str_of(package, "name", "a package")?;
        for target in array_of(package, "targets", package_name)? {
            let name = str_of(target, "name", package_name)?;
            let owner = format!("{package_name} target `{name}`");
            let kinds = array_of(target, "kind", &owner)?
                .iter()
                .map(|kind| kind.as_str().map(str::to_string).ok_or_else(|| format!("cargo metadata: {owner} has a kind that is not a string")))
                .collect::<Result<Vec<_>, _>>()?;
            records.push(TargetRecord {
                package: package_name.to_string(),
                name: name.to_string(),
                kinds,
                test: bool_of(target, "test", &owner)?,
                doctest: bool_of(target, "doctest", &owner)?,
            });
        }
    }
    Ok(records)
}

fn str_of<'a>(value: &'a Value, key: &str, owner: &str) -> Result<&'a str, String> {
    value.get(key).and_then(Value::as_str).ok_or_else(|| format!("cargo metadata: {owner} has no string `{key}`"))
}

fn bool_of(value: &Value, key: &str, owner: &str) -> Result<bool, String> {
    value.get(key).and_then(Value::as_bool).ok_or_else(|| format!("cargo metadata: {owner} has no boolean `{key}`"))
}

fn array_of<'a>(value: &'a Value, key: &str, owner: &str) -> Result<&'a [Value], String> {
    value.get(key).and_then(Value::as_array).map(Vec::as_slice).ok_or_else(|| format!("cargo metadata: {owner} has no array `{key}`"))
}

/// The cargo selectors that name a target class, or a whole package of targets.
const SELECTORS: &[&str] = &["--lib", "--doc", "--test", "--tests", "--bin", "--bins", "--bench", "--benches", "--all-targets", "--example", "--examples"];

/// Whether one cargo command runs `target`. Only a command that names the target's package with `-p`
/// counts. A command with no selector runs every target of its package, doctests included. Otherwise
/// each selector covers its own class: `--lib` the library unit tests, `--doc` the doctests, `--tests`
/// every integration test, `--test <name>` one of them, and `--all-targets` every class but doctests,
/// since cargo does not run doctests under it. `--example` and `--examples` cover no test class.
pub fn covers(command: &[String], target: &Target) -> bool {
    let args = cargo_args(command);
    if !packages_of(args).contains(&target.package.as_str()) {
        return false;
    }
    if !args.iter().any(|arg| SELECTORS.contains(&arg.as_str())) {
        return true;
    }

    args.iter().enumerate().any(|(i, arg)| {
        let named = args.get(i + 1).is_some_and(|name| name.as_str() == target.name);
        match (arg.as_str(), target.class) {
            ("--lib", Class::LibUnit)
            | ("--doc", Class::Doctest)
            | ("--tests", Class::Integration)
            | ("--bins", Class::BinUnit)
            | ("--benches", Class::Bench) => true,
            ("--test", Class::Integration) | ("--bin", Class::BinUnit) | ("--bench", Class::Bench) => named,
            ("--all-targets", class) => class != Class::Doctest,
            _ => false,
        }
    })
}

/// The targets that no command in `commands` runs, in the order given.
pub fn uncovered(targets: &[Target], commands: &[Vec<String>]) -> Vec<Target> {
    targets.iter().filter(|target| !commands.iter().any(|command| covers(command, target))).cloned().collect()
}

/// Fails before any test runs when a test target of any workspace package runs in no shard, or a
/// target does not classify. Takes the `cargo metadata` output the xtask binary already reads.
pub fn check_metadata(metadata: &Value) -> Result<(), String> {
    let targets = classify_all(&records_from_metadata(metadata)?)?;
    let missing = uncovered(&targets, &all_shard_commands()?);
    if missing.is_empty() {
        Ok(())
    } else {
        let list: Vec<String> = missing.iter().map(Target::describe).collect();
        Err(format!("test target(s) run in no shard: {}; assign them to a shard in xtask/src/shards.rs", list.join(", ")))
    }
}

/// The arguments of a cargo command before its `--` separator, where the target selectors are.
fn cargo_args(command: &[String]) -> &[String] {
    let end = command.iter().position(|arg| arg == "--").unwrap_or(command.len());
    &command[..end]
}

/// The packages a cargo command names with `-p` or `--package`.
fn packages_of(args: &[String]) -> Vec<&str> {
    args.windows(2).filter(|pair| pair[0] == "-p" || pair[0] == "--package").map(|pair| pair[1].as_str()).collect()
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
        all_shard_commands().expect("valid shards")
    }

    fn record(package: &str, name: &str, kind: &str, test: bool, doctest: bool) -> TargetRecord {
        TargetRecord { package: package.into(), name: name.into(), kinds: vec![kind.into()], test, doctest }
    }

    fn target(package: &str, name: &str, class: Class) -> Target {
        Target { package: package.into(), name: name.into(), class }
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
    fn real_metadata_is_covered_by_the_shards() {
        let metadata = crate::metadata().expect("cargo metadata");
        let targets = classify_all(&records_from_metadata(&metadata).expect("metadata records")).expect("every target classifies");

        assert!(targets.contains(&target(UI_CRATE, "it", Class::Integration)), "tests/it was not seen");
        assert!(targets.contains(&target(UI_CRATE, "flatpak_updates", Class::Integration)), "flatpak_updates was not seen");
        assert!(targets.iter().any(|t| t.class == Class::Doctest), "no doctest class was seen");

        let missing = uncovered(&targets, &all_commands());
        assert!(missing.is_empty(), "test targets run in no shard: {missing:?}");
        assert!(check_metadata(&metadata).is_ok());
    }

    #[test]
    fn an_omitted_ui_integration_target_is_reported() {
        let records = vec![
            record(UI_CRATE, "materialcraft_ui_egui", "lib", true, true),
            record(UI_CRATE, "it", "test", true, false),
            record(UI_CRATE, "custom_harness", "test", true, false),
        ];
        let targets = classify_all(&records).expect("classify");

        assert_eq!(uncovered(&targets, &all_commands()), vec![target(UI_CRATE, "custom_harness", Class::Integration)]);
    }

    #[test]
    fn a_library_doctest_is_not_covered_by_lib_selectors() {
        // Shard 2 runs `--lib --test it` and no `--doc`, so the lib's unit tests are covered and its doctests are not.
        let records = vec![record(UI_CRATE, "materialcraft_ui_egui", "lib", true, true)];
        let targets = classify_all(&records).expect("classify");

        assert_eq!(uncovered(&targets, &shard_commands(2).expect("shard 2")), vec![target(UI_CRATE, "materialcraft_ui_egui", Class::Doctest)]);
    }

    #[test]
    fn each_selector_covers_only_its_own_classes() {
        let lib = target(UI_CRATE, "materialcraft_ui_egui", Class::LibUnit);
        let doctest = target(UI_CRATE, "materialcraft_ui_egui", Class::Doctest);
        let it = target(UI_CRATE, "it", Class::Integration);

        let plain = words(&["test", "--locked", "-p", UI_CRATE, "--"]);
        assert!(covers(&plain, &lib) && covers(&plain, &it) && covers(&plain, &doctest), "no selector runs every class");

        let all_targets = words(&["test", "--locked", "-p", UI_CRATE, "--all-targets", "--"]);
        assert!(covers(&all_targets, &lib) && covers(&all_targets, &it));
        assert!(!covers(&all_targets, &doctest), "--all-targets runs doctests");

        let tests = words(&["test", "--locked", "-p", UI_CRATE, "--tests"]);
        assert!(covers(&tests, &it) && !covers(&tests, &lib) && !covers(&tests, &doctest), "--tests covers more than integration tests");

        let other_package = words(&["test", "--locked", "-p", "materialcraft-engine"]);
        assert!(!covers(&other_package, &it), "a command for another package covers this target");
    }

    #[test]
    fn an_unknown_kind_fails_closed() {
        let error = classify(&record(UI_CRATE, "fuzz_harness", "harness", true, false)).expect_err("unknown kind");

        assert!(error.contains(UI_CRATE) && error.contains("fuzz_harness"), "{error}");
    }

    #[test]
    fn a_test_kind_with_test_false_fails_closed() {
        assert!(classify(&record(UI_CRATE, "it", "test", false, false)).is_err());
        assert!(classify(&record(UI_CRATE, "materialcraft_ui_egui", "lib", false, false)).is_err());
    }

    #[test]
    fn examples_and_build_scripts_are_not_test_targets() {
        assert_eq!(classify(&record(UI_CRATE, "editor_workflows", "example", false, false)), Ok(Vec::new()));
        assert_eq!(classify(&record(UI_CRATE, "build-script-build", "custom-build", false, false)), Ok(Vec::new()));
    }

    #[test]
    fn a_package_in_no_shard_is_reported() {
        let records = vec![record("materialcraft-orphan", "smoke", "test", true, false)];
        let targets = classify_all(&records).expect("classify");

        assert_eq!(uncovered(&targets, &all_commands()), vec![target("materialcraft-orphan", "smoke", Class::Integration)]);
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
}
