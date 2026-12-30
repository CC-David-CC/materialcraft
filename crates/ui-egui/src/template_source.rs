use craft_ui::primitives::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use craft_ui::shell::ThumbKey;

use super::template_preview::{TEMPLATE_REVISION, TemplatePreview};

/// Standalone template pictures without disk persistence. The function card is blank.
pub struct TemplateSource;

impl ThumbSource<ThumbKey> for TemplateSource {
    fn revision(&self, _key: &ThumbKey, _request: &ThumbRequest) -> Revision {
        TEMPLATE_REVISION
    }

    fn render(&self, key: &ThumbKey, request: &ThumbRequest) -> ThumbRender {
        TemplatePreview::default().render(key, request)
    }
}
