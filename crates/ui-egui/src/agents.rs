//! Agents in the open window. While agents may use MaterialCraft (with the suite's `AI-MCP` flag the
//! ArtCraft Launcher's switch, Settings › AI agents; without it Edit › Preferences › AI Agents › Let
//! AI agents use this window), the window serves its control channel on loopback for them, with a token kept
//! in its settings folder, and publishes where in `agent-connection.json` beside it;
//! `materialcraft-cli mcp` reads that file on every tool call. When the switch turns off, the server
//! stops and the file goes, without a restart. The link, the switch and the AI Agents page are the
//! framework's (`craft_automation::agents`, `craft_automation::ui::agents`); MaterialCraft runs the
//! requests through its own control methods ([`crate::control`]) and holds them to the agent
//! folders: the folders set in Edit › Preferences › AI Agents, or
//! `Documents/ArtCraft/Agents/MaterialCraft` for an empty one ([`AgentScope`]).
//!
//! `materialcraft --control` manages its own server for the whole run instead; the AI Agents page
//! then says the launch options manage the connection.

use std::path::PathBuf;
use std::sync::Arc;

use craft_automation::ControlChannel;
use craft_automation::agents::{AgentLink, AgentLinkStatus, AgentSwitch, LinkProblem};
use craft_control::agents::AgentFolders;
use craft_ui::patterns::preferences::SettingsDraft;
use craft_ui::runtime::windows::WindowHost;
use materialcraft_automation::AuthorizedWorkspace;
use materialcraft_automation::agents::{APP_NAME, AgentPrefs};
use serde_json::{Value, json};

/// Saves the agent settings where `materialcraft-cli mcp` reads them; `Err` says why it couldn't.
pub type SaveFn = Box<dyn Fn(&AgentPrefs) -> Result<(), String>>;

/// The key the AI Agents page keeps the agent settings under in its draft.
const PAGE: &str = "agents";
/// MaterialCraft's own consent in the draft and in `agents.json` ([`AgentPrefs::connect_agents`]).
const CONSENT_KEY: &str = "connectAgents";

/// Where the agent link stands, for the AI Agents page without the suite's `AI-MCP` flag: the launch
/// options manage it, its problem, the port agents connect on, that it is starting, or off.
fn status_line(ui: &mut egui::Ui, status: &AgentLinkStatus) {
    use craft_theme::variant::Tone;
    use craft_ui::contract::Show as _;
    use craft_ui::display::{Shade, Text};
    use craft_ui::notices::{Notice, NoticeLayout};
    use craft_ui::runtime::env::{Env, Label};

    use crate::i18n::{tr, trf};

    if status.launch_flags {
        Text::new(tr("Managed by the launch options (--control).").to_string()).shade(Shade::Muted).show(ui);
    } else if let Some(problem) = &status.problem {
        let line = match problem {
            LinkProblem::NotAllowed => tr("Agents can't connect: Allow Agent Control is off.").to_string(),
            other => Env::of(ui).words::<craft_automation::ui::agents::AgentsWords>().problem(other, APP_NAME),
        };
        Notice::new(Tone::Bad, Label::from(line)).layout(NoticeLayout::Inline).show(ui);
    } else if let Some(port) = status.port {
        Text::new(trf("Agents can connect on 127.0.0.1:{port}.", &[("port", &port)])).show(ui);
    } else if status.starting {
        let line = Env::of(ui).words::<craft_automation::ui::agents::AgentsWords>().starting.clone();
        Text::new(line).shade(Shade::Muted).show(ui);
    } else {
        Text::new(tr("Off: agents can't use this window.").to_string()).shade(Shade::Faint).show(ui);
    }
}

/// What an agent request may do with files: open and save only below the agent folders.
pub struct AgentScope {
    /// The folders as the person set them (the default agent folder for an empty one), for
    /// `agent_folders` and the paths the window shows.
    pub folders: AgentFolders,
    pub workspace: AuthorizedWorkspace,
}

impl AgentScope {
    /// The scope of `folders`, with nothing written in the settings folder `settings`.
    pub fn new(folders: AgentFolders, settings: Option<&std::path::Path>) -> Result<Self, String> {
        let workspace = materialcraft_automation::agents::workspace(&folders, settings).map_err(|e| e.to_string())?;
        Ok(AgentScope { folders, workspace })
    }

    /// The folder agents open files from (the write folder when there is none).
    pub fn read_folder(&self) -> Option<&std::path::Path> {
        self.folders.read.as_deref().or(self.folders.write.as_deref())
    }

    /// The folder agents save to.
    pub fn write_folder(&self) -> Option<&std::path::Path> {
        self.folders.write.as_deref()
    }
}

/// The agents link of the open window.
pub struct Agents {
    /// The link; `None` while the launch options (`--control`) manage the control channel.
    link: Option<AgentLink>,
    /// The status shown while the launch options manage the control channel.
    launch: AgentLinkStatus,
    switch: AgentSwitch,
    settings: AgentPrefs,
    /// The settings folder: the link's token and connection file, and the agent settings.
    dir: Option<PathBuf>,
    save: SaveFn,
    channel: Option<ControlChannel>,
    /// What agent requests may do now; `None` until the link runs.
    scope: Option<Arc<AgentScope>>,
    default_folder: Option<PathBuf>,
    /// The AI Agents page's working copy while Preferences is open.
    draft: Option<SettingsDraft>,
}

impl Agents {
    /// The link for the window, keeping its token and connection file in the settings folder
    /// `dir`, naming `app` (the version string) in the connection file, following `switch` with the
    /// saved `settings`; `save` stores the settings when Edit › Preferences › AI Agents changes them.
    pub fn new(dir: Option<PathBuf>, app: String, switch: AgentSwitch, settings: AgentPrefs, save: SaveFn) -> Self {
        Self {
            link: Some(AgentLink::new(dir.clone(), app)),
            launch: AgentLinkStatus::default(),
            switch,
            settings,
            dir,
            save,
            channel: None,
            scope: None,
            default_folder: craft_control::agents::default_folder(APP_NAME),
            draft: None,
        }
    }

    /// The window was started with `--control port`: that channel stays as it is for the whole run
    /// and the AI Agents page says the launch options manage it.
    pub fn launched_with_control(mut self, port: u16) -> Self {
        self.link = None;
        self.launch.port = Some(port);
        self.launch.launch_flags = true;
        self
    }

    /// Started with `--control`: that channel's client is not the person at the keyboard.
    pub(crate) fn launched_with_control_flag(&self) -> bool {
        self.link.is_none()
    }

    /// The AI Agents page as if the person had made these edits (`shown` as the page shows them).
    #[cfg(test)]
    pub(crate) fn stage_page(&mut self, shown: &AgentPrefs) {
        let mut draft = SettingsDraft::default();
        let _ = draft.replace(&json!({ PAGE: shown }));
        self.draft = Some(draft);
    }

    /// The link does its file work inside [`Self::sync`], so a test reads the result at once.
    #[cfg(test)]
    fn with_inline_jobs(mut self) -> Self {
        self.link = self.link.take().map(|link| link.jobs(Arc::new(craft_host::InlineJobs)));
        self
    }

    /// `default` replaces the default agent folder (tests).
    pub fn with_default_folder(mut self, default: Option<PathBuf>) -> Self {
        self.default_folder = default;
        self
    }

    /// The saved agent settings.
    pub fn settings(&self) -> &AgentPrefs {
        &self.settings
    }

    /// Where the link stands, for the AI Agents page and `ui.inspect`.
    pub fn status(&self) -> &AgentLinkStatus {
        self.link.as_ref().map_or(&self.launch, AgentLink::status)
    }

    /// The suite's `AI-MCP` flag: the launcher's switch decides, and the AI Agents page shows the folders.
    pub fn mcp_flag(&self) -> bool {
        self.switch.mcp_flag()
    }

    /// Whether agents may use MaterialCraft now: with the suite's `AI-MCP` flag the launcher's
    /// switch, without it Let AI agents use this window ([`AgentPrefs::connect_agents`]).
    pub fn allowed(&self) -> bool {
        self.switch.allows(self.settings.connect_agents)
    }

    /// Saves `settings` and applies them on the next [`Self::sync`].
    pub fn set(&mut self, settings: AgentPrefs) -> Result<(), String> {
        (self.save)(&settings)?;
        self.settings = settings;
        Ok(())
    }

    /// Where the link stands, the switch and the folders, for `ui.inspect`.
    pub fn inspect(&self) -> Value {
        let mut v = serde_json::to_value(self.status()).unwrap_or(Value::Null);
        v["mcpFlag"] = json!(self.mcp_flag());
        v["allowed"] = json!(self.allowed());
        v
    }

    /// The AI Agents page of Preferences over its working copy (made from the saved settings the
    /// first time the page shows). With the suite's `AI-MCP` flag the shared page's launcher view.
    /// Without it, first MaterialCraft's own consent, Let AI agents use this window
    /// ([`AgentPrefs::connect_agents`]), then the shared page's Allow Agent Control (its own setting,
    /// `allowAgentControl`, which refuses agents when off) and Control Port.
    pub(crate) fn page(&mut self, ui: &mut egui::Ui) {
        use craft_ui::choice::Checkbox;
        use craft_ui::contract::{Bind, FieldLayout, Props as _, ShowContainer as _};
        use craft_ui::form::Field;

        let mcp_flag = self.mcp_flag();
        let status = self.link.as_ref().map_or(&self.launch, AgentLink::status);
        let settings = &self.settings;
        let draft = self.draft.get_or_insert_with(|| {
            let mut draft = SettingsDraft::default();
            if let Err(error) = draft.replace(&json!({ PAGE: settings })) {
                log::warn!("the agent settings could not be shown: {error}");
            }
            draft
        });
        if !mcp_flag {
            let key = format!("{PAGE}.{CONSENT_KEY}");
            let on = draft.get::<bool>(&key).unwrap_or(settings.connect_agents);
            let mut next = None;
            Field::new(crate::i18n::tr("Let AI agents use this window").to_string()).id_salt("connect").layout(FieldLayout::After).show(ui, |ui, _| {
                next = crate::toolbar::checkbox::indicator(ui, Checkbox::new(Bind::given(on)), on).landed().cloned();
            });
            if let Some(next) = next.filter(|next| *next != on) {
                draft.set(&key, &next);
            }
            // The shared page shows where the link stands only with the flag.
            status_line(ui, status);
        }
        craft_automation::ui::agents::AgentsPage::new(PAGE, draft, status).mcp_flag(mcp_flag).show(ui);
    }

    /// The settings the AI Agents page shows, when they differ from the saved ones.
    pub(crate) fn edited(&self) -> Option<AgentPrefs> {
        self.draft.as_ref().and_then(|draft| draft.get::<AgentPrefs>(PAGE)).filter(|next| next != &self.settings)
    }

    /// Preferences closed (or Cancel): the page's working copy goes, the next opening starts from
    /// the saved settings.
    pub(crate) fn discard_draft(&mut self) {
        self.draft = None;
    }

    /// Once per frame: brings the link in line with the switch and the settings (the control server
    /// starts, moves or stops, and the agent folders are opened again when they changed), then hands
    /// over its server's channel ([`Self::take_channel`]), whose requests run under the agent folders' rules.
    pub(crate) fn sync(&mut self, ctx: &egui::Context) {
        let allowed = self.allowed();
        let Some(link) = self.link.as_mut() else { return };
        let update = link.sync(allowed.then_some(&self.settings.agents), &WindowHost::of(ctx));
        if update.stopped {
            self.channel = None;
        }
        if let Some(requests) = update.requests {
            self.channel = Some(ControlChannel::new(requests));
        }
        if update.changed {
            self.scope = None;
            if link.status().port.is_some() {
                let folders = self.settings.agents.folders_with(self.default_folder.as_deref());
                let settings_dir = self.dir.as_deref();
                let scope = AgentScope::new(folders, settings_dir).or_else(|e| {
                    link.note(LinkProblem::App(format!("Agents can't open or save files: {e}")));
                    AgentScope::new(AgentFolders::default(), settings_dir)
                });
                self.scope = scope.ok().map(Arc::new);
            }
        }
    }

    /// The server's channel and the folders its requests are held to, lent for one frame's requests and handed back
    /// with [`Self::put_channel`]. `None` while the link has no server, or no scope: without one nothing an agent sends
    /// may run.
    pub(crate) fn take_channel(&mut self) -> Option<(ControlChannel, Arc<AgentScope>)> {
        let scope = self.scope.clone()?;
        Some((self.channel.take()?, scope))
    }

    /// Hands back the channel [`Self::take_channel`] lent, unless the link replaced it meanwhile.
    pub(crate) fn put_channel(&mut self, channel: ControlChannel) {
        self.channel.get_or_insert(channel);
    }

    /// The server's channel, for the captures and input waiters of each pass's UI phase.
    pub(crate) fn channel_mut(&mut self) -> Option<&mut ControlChannel> {
        self.channel.as_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft_control::agents::{CONNECTION_FILE, read_connection};
    use std::path::Path;

    fn agents(dir: &Path, switch: AgentSwitch) -> Agents {
        agents_with(dir, switch, AgentPrefs::default())
    }

    fn agents_with(dir: &Path, switch: AgentSwitch, settings: AgentPrefs) -> Agents {
        Agents::new(Some(dir.to_path_buf()), "MaterialCraft test".into(), switch, settings, Box::new(|_| Ok(())))
            .with_default_folder(Some(dir.join("Agents")))
            .with_inline_jobs()
    }

    /// The link starts off the UI thread, and the page doesn't call it off meanwhile.
    #[test]
    fn a_starting_link_is_not_shown_as_off() {
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
        let status_shapes = |starting| {
            let mut status = AgentLinkStatus::default();
            status.starting = starting;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| status_line(ui, &status));
            output.textures_delta.clear();
            output.shapes
        };
        let shows = |shapes: &[egui::epaint::ClippedShape], label: &str| {
            shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label))
        };
        let off = crate::i18n::tr("Off: agents can't use this window.");
        let starting = status_shapes(true);
        assert!(shows(&status_shapes(false), off));
        assert!(!shows(&starting, off));
        assert!(shows(&starting, "Starting the connection for agents…"));
    }

    /// Guards the agent rule for the commands an agent's last input step fired (review on #347): they run a frame after
    /// the pass that took the step, after the input waiter was answered, and must still be refused File > Save of the
    /// package's own file outside the agent folders. The person's own Save works once they have run.
    #[test]
    fn commands_fired_by_an_agents_last_input_stay_agent_driven() {
        let (dir, outside) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
        let mut app = crate::MaterialCraftApp::headless(materialcraft_engine::sample_session(), crate::UiState::default());
        let mut on = agents(dir.path(), AgentSwitch::fixed(true, true));
        on.sync(&ctx);
        assert!(on.channel_mut().is_some_and(|channel| channel.waiting() == 0), "the agent link holds a channel");
        app.agents = Some(on);
        let own = outside.path().join("own.sbs");
        assert!(app.run("file.saveAs", json!({"path": own.to_string_lossy()})).is_some());
        std::fs::remove_file(&own).unwrap();
        app.session.modified = true;
        let save = || {
            craft_ui::runtime::commands::Fired::new(
                craft_keymap::CommandRef::new("file.save"),
                craft_ui::runtime::commands::FireSource::Menu,
                craft_ui::runtime::commands::FirePhase::Press,
                0.0,
            )
        };

        // The pass took the agent's last step and answered its waiter; the step fired File > Save.
        app.agent_input = true;
        crate::control::ui_pass(&mut app, &ctx);
        app.fired.push(save());
        app.step(&ctx);
        assert!(!own.exists(), "a command the agent's input fired saved outside its folders");
        assert!(!app.agent_driven(), "the agent's input has all run");

        app.fired.push(save());
        app.step(&ctx);
        assert!(own.is_file(), "the person's own File > Save stopped working");
    }

    /// Without the suite's `AI-MCP` flag and with Let AI agents use this window off (its default) MaterialCraft
    /// takes no agents this way. With `--control` the launch options manage the channel.
    #[test]
    fn without_the_flag_or_with_control_nothing_listens() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
        let mut off = agents(dir, AgentSwitch::fixed(false, true));
        off.sync(&ctx);
        assert_eq!(off.status().port, None);
        let mut control = agents(dir, AgentSwitch::fixed(true, true)).launched_with_control(7);
        control.sync(&ctx);
        assert!(control.status().launch_flags);
        assert!(!dir.join(CONNECTION_FILE).exists());
    }

    /// Without the suite's `AI-MCP` flag, Let AI agents use this window turns the same agent link on: the
    /// window listens and publishes its connection for plain `materialcraft-cli mcp`, whatever the
    /// launcher's switch says, and stops again when it is turned off.
    #[test]
    fn without_the_flag_consent_turns_the_link_on() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let ctx = egui::Context::default();
        crate::MaterialCraftApp::install_headless_runtime(&ctx, None).expect("runtime");
        let mut consent = AgentPrefs::default();
        consent.connect_agents = true;
        let mut on = agents_with(dir, AgentSwitch::fixed(false, false), consent);
        on.sync(&ctx);
        let port = on.status().port.unwrap_or_else(|| panic!("not listening while Let AI agents use this window is on: {:?}", on.status().problem));
        assert!(read_connection(dir).unwrap().is_some_and(|c| c.port == port), "the CLI finds the window through the connection file");

        on.set(AgentPrefs::default()).unwrap();
        on.sync(&ctx);
        assert_eq!(on.status().port, None, "stopped when Let AI agents use this window turned off");
        assert!(!dir.join(CONNECTION_FILE).exists());
    }
}
