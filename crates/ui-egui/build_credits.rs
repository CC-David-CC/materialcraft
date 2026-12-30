//! Generate Rust source for the embedded contributor and model credits.

use serde_json::Value;
use std::fmt::Write as _;
use std::path::Path;

pub(super) fn write_embedded_credits() -> Result<(), Box<dyn std::error::Error>> {
    let snapshot = "../../contributors/contributors.json";
    let preferences = "../../contributors/people.toml";
    println!("cargo::rerun-if-changed={snapshot}");
    println!("cargo::rerun-if-changed={preferences}");

    let json: Value = serde_json::from_str(&std::fs::read_to_string(snapshot)?)?;
    if json["repo"] != "storytold/materialcraft" || json["schema"] != 1 {
        return Err("expected a version-1 MaterialCraft contributor snapshot".into());
    }

    let people = std::fs::read_to_string(preferences)?.parse()?;
    let source = generate_source(&json, &people)?;
    let output_dir = std::env::var("OUT_DIR")?;

    std::fs::write(Path::new(&output_dir).join("credits.rs"), source)?;
    Ok(())
}

fn name_setter(method: &str, name: Option<&str>) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!(".{method}({name:?})"),
        None => String::new(),
    }
}

fn string_literal(row: &Value, field: &str) -> String {
    format!("{:?}", row.get(field).and_then(Value::as_str).unwrap_or(""))
}

fn count(row: &Value, field: &str) -> u64 {
    row.get(field).and_then(Value::as_u64).unwrap_or(0)
}

fn rows<'a>(json: &'a Value, field: &str) -> &'a [Value] {
    json.get(field).and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

fn generate_source(json: &Value, people: &toml::Table) -> Result<String, String> {
    let contributors = rows(json, "contributors");
    if contributors.is_empty() {
        return Err("expected at least one MaterialCraft contributor".into());
    }

    let mut output = String::new();
    let _ = writeln!(output, "/// The credits tables baked from contributors/contributors.json.");
    let _ = writeln!(output, "pub(crate) fn credits() -> Credits {{");
    let _ = writeln!(output, "    let contributors: Vec<Contributor> = vec![");
    for (index, contributor) in contributors.iter().enumerate() {
        let Some(login) = contributor.get("login").and_then(Value::as_str).filter(|login| !login.trim().is_empty()) else {
            return Err(format!("contributor at row {} is missing a GitHub login", index + 1));
        };

        // Consult preferences only for accounts marked verified in the snapshot
        let entry =
            people.get("people").and_then(|entries| entries.get(login)).filter(|_| contributor.get("people_entry").and_then(Value::as_bool) == Some(true));
        let field = |field| entry.and_then(|entry| entry.get(field)).and_then(toml::Value::as_str);
        let sync_github_name = entry.and_then(|entry| entry.get("sync_github_name")).and_then(toml::Value::as_bool) == Some(true);
        let display_name = field("display_name")
            .filter(|name| !name.trim().is_empty())
            .or_else(|| if sync_github_name { contributor.get("github_name").and_then(Value::as_str) } else { None });
        let profile_url = format!("https://github.com/{login}");

        let _ = writeln!(
            output,
            "        Contributor::new({login:?}){}{}.profile({profile_url:?}).counts({}, {}).lines({}, {}).binary({}, {}).active({}, {}),",
            name_setter("display_name", display_name),
            name_setter("real_name", field("real_name")),
            count(contributor, "prs"),
            count(contributor, "commits"),
            count(contributor, "lines_added"),
            count(contributor, "lines_deleted"),
            count(contributor, "binary_added"),
            count(contributor, "binary_deleted"),
            string_literal(contributor, "first_commit"),
            string_literal(contributor, "last_commit"),
        );
    }
    let _ = writeln!(output, "    ];");

    let _ = writeln!(output, "    let models: Vec<ModelCredit> = vec![");
    for model in rows(json, "models") {
        let _ = writeln!(
            output,
            "        ModelCredit::new({}, {}, {}).work({}, {}, {}),",
            string_literal(model, "company"),
            string_literal(model, "model"),
            string_literal(model, "version"),
            count(model, "commits"),
            count(model, "lines_added"),
            count(model, "lines_deleted"),
        );
    }
    let _ = writeln!(output, "    ];");
    let _ = writeln!(output, "    Credits::new(contributors, models, {})", count(json, "commits"));
    let _ = writeln!(output, "}}");

    Ok(output)
}
