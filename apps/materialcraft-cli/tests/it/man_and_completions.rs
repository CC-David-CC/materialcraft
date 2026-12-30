//! The clap definition is consistent, and every shell's completions and every man page
//! (`examples/man-and-completions.rs`) can be generated from it.

use clap::ValueEnum;
use clap_complete::Shell;

// Run the packaging example to verify the files as shipped
#[allow(dead_code)]
#[path = "../../examples/man-and-completions.rs"]
mod example;

#[test]
fn command_is_consistent() {
    materialcraft_cli::command().debug_assert();
}

#[test]
fn completions_generate_for_every_shell() {
    for &shell in Shell::value_variants() {
        let mut out = Vec::new();
        clap_complete::generate(shell, &mut materialcraft_cli::command(), "materialcraft-cli", &mut out);
        assert!(!out.is_empty(), "{shell}");
    }
}

#[test]
fn man_pages_render_for_the_command_and_every_subcommand() {
    let cmd = materialcraft_cli::command();
    for page in std::iter::once(&cmd).chain(cmd.get_subcommands()) {
        let mut out = Vec::new();
        clap_mangen::Man::new(page.clone()).render(&mut out).unwrap();
        assert!(!out.is_empty(), "{}", page.get_name());
    }
}

/// The example writes the five completion files under the names `packaging/linux/package.sh` and
/// `packaging/freebsd/package.sh` install, `materialcraft-cli.1` and a page per subcommand, and no
/// pages for the `help` subcommand.
#[test]
fn the_example_writes_the_files_the_packages_install() {
    let dir = std::env::temp_dir().join(format!("mc-cli-{}-man-and-completions", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    example::generate(&dir).unwrap();

    let mut written: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    written.sort();
    let completions = ["materialcraft-cli.bash", "_materialcraft-cli", "materialcraft-cli.fish", "materialcraft-cli.elv", "_materialcraft-cli.ps1"];
    let subcommands = ["info", "publish", "commands", "nodes", "run", "batch", "new", "cook", "export", "render", "mcp", "serve"];
    let mut expected: Vec<String> = completions.map(String::from).into();
    expected.push("materialcraft-cli.1".into());
    expected.extend(subcommands.iter().map(|s| format!("materialcraft-cli-{s}.1")));
    expected.sort();
    assert_eq!(written, expected);
    std::fs::remove_dir_all(&dir).unwrap();
}
