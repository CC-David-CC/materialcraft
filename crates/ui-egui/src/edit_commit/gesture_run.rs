use craft_behavior::value::GestureId;

use crate::MaterialCraftApp;

/// The command a gesture's `Update` last ran through [`super::send`], and the session revision it left. A `Commit` carries
/// the last proposed value, which that `Update` usually ran already (only an `Update` of the release's own pass is
/// folded into the `Commit` and never ran). While the revision is unchanged nothing else edited the document since,
/// so the same command with the same parameters would change nothing.
pub(crate) struct GestureRun {
    pub(super) gesture: GestureId,
    pub(super) command: String,
    pub(super) params: serde_json::Value,
    pub(super) revision: u64,
}

impl GestureRun {
    /// The gesture's last run was `command` with `params`, and the document is still as that run left it.
    pub(super) fn repeats(app: &MaterialCraftApp, gesture: GestureId, command: &str, params: &serde_json::Value) -> bool {
        app.gesture_run
            .as_ref()
            .is_some_and(|run| run.gesture == gesture && run.command == command && run.revision == app.session.revision() && run.params == *params)
    }
}
