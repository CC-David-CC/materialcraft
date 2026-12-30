//! The contributor and model credits the About dialog shows, baked by `build.rs`.

use craft_ui::patterns::form_dialogs::{Contributor, Credits, ModelCredit};

include!(concat!(env!("OUT_DIR"), "/credits.rs"));

static CREDITS: std::sync::LazyLock<Credits> = std::sync::LazyLock::new(credits);

pub(crate) fn embedded() -> &'static Credits {
    &CREDITS
}
