//! Embeds contributor credits and translation catalogs for the UI.
//!
//! The translation output is `$OUT_DIR/craft_i18n.rs`, written by craft-i18n-build from the app's own catalogs in
//! `locales/<locale>/materialcraft.tsv` always, merged with a craft-i18n checkout's when `CRAFT_I18N_DIR` names one
//! (a relative path is taken from the package directory).

#[path = "build_i18n_dir.rs"]
mod i18n_dir;

mod build_credits;

fn main() {
    println!("cargo::rerun-if-changed=build_credits.rs");
    if let Err(error) = build_credits::write_embedded_credits() {
        println!("cargo::error=embedding contributor credits: {error}");
    }

    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=build_i18n_dir.rs");
    let mut catalogs = craft_i18n_build::Catalogs::new("materialcraft").app_dir("locales");
    if let Some(dir) = i18n_dir::checkout_dir(std::env::var_os("CRAFT_I18N_DIR")) {
        catalogs = catalogs.dir(dir);
    }

    if let Err(error) = catalogs.write("craft_i18n.rs") {
        println!("cargo::error={error}");
    }
}
