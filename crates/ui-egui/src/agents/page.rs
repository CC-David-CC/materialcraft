//! Agent settings participate in the same searchable groups and field columns
//! as other Preferences pages. Only the controls and the staged values live here.

use std::sync::Arc;

use craft_automation::agents::{AgentLink, WhenAppClosed};
use craft_automation::ui::agents::AgentsWords;
use craft_behavior::NumberCodec;
use craft_host::PickRequest;
use craft_ui::contract::{Bind, Entry, Show as _};
use craft_ui::display::{Shade, Text};
use craft_ui::patterns::preferences::{GroupSpec, PageSpec, PathSetting, RowKind, RowSpec, SettingsDraft};
use craft_ui::pickers::Select;
use craft_ui::runtime::env::{Env, Label};
use craft_ui::text::NumberField;
use egui::Ui;
use materialcraft_automation::agents::APP_NAME;
use serde_json::json;

use super::{Agents, PAGE, status_line};
use crate::i18n::tr;
use crate::toolbar::dropdown::Picker as _;

const ACCESS: &str = "agents.connectAgents";
const STATUS: &str = "agents.status";
const ALLOW: &str = "agents.allowAgentControl";
const PORT: &str = "agents.controlPort";
const READ: &str = "agents.readRoot";
const WRITE: &str = "agents.writeRoot";
const CLOSED: &str = "agents.whenAppClosed";

pub(crate) struct PageLabels {
    words: Arc<AgentsWords>,
    closed: String,
}

impl PageLabels {
    pub(crate) fn new(ui: &Ui) -> Self {
        let words = Env::of(ui).words::<AgentsWords>();
        Self { closed: words.when_closed.fill(&[("app", APP_NAME)]), words }
    }
}

impl Agents {
    pub(crate) fn page<'a>(&self, labels: &'a PageLabels) -> PageSpec<'a> {
        let words = &labels.words;
        let launcher = self.mcp_flag();
        let mut page = PageSpec::new(PAGE, tr("AI Agents"), Vec::new());
        page.groups = vec![
            GroupSpec::new(
                Some(tr("Window access")),
                vec![
                    RowSpec::new(ACCESS, tr("Let AI agents use this window"), RowKind::CustomRows).visible(!launcher),
                    RowSpec::new(STATUS, tr("Connection status"), RowKind::CustomRows),
                ],
            ),
            GroupSpec::new(
                Some(tr("Connection")),
                vec![
                    RowSpec::new(ALLOW, words.allow_agent_control.as_str(), RowKind::CustomRows).visible(!launcher),
                    RowSpec::new(PORT, words.control_port.as_str(), RowKind::Custom).help(words.port_hint.as_str()),
                    RowSpec::new(READ, words.read_root.as_str(), RowKind::CustomRows).visible(launcher),
                    RowSpec::new(WRITE, words.write_root.as_str(), RowKind::CustomRows).visible(launcher),
                    RowSpec::new(CLOSED, &labels.closed, RowKind::Custom).visible(launcher),
                ],
            ),
        ];
        page
    }

    pub(crate) fn row(&mut self, ui: &mut Ui, key: &str, labels: &PageLabels) -> bool {
        let words = &labels.words;
        if key == STATUS {
            let launcher = self.mcp_flag();
            if launcher {
                Text::new(words.intro.clone()).shade(Shade::Muted).show(ui);
            }
            let status = self.link.as_ref().map_or(&self.launch, AgentLink::status);
            status_line(ui, status, launcher);
            return false;
        }
        let settings = &self.settings;
        let draft = self.draft.get_or_insert_with(|| {
            let mut draft = SettingsDraft::default();
            if let Err(error) = draft.replace(&json!({ PAGE: settings })) {
                log::warn!("the agent settings could not be shown: {error}");
            }
            draft
        });
        match key {
            ACCESS => flag(ui, draft, key, tr("Let AI agents use this window").into(), settings.connect_agents),
            ALLOW => flag(ui, draft, key, words.allow_agent_control.clone(), settings.agents.allow_agent_control),
            PORT => port(ui, draft, words, settings.agents.control_port),
            READ | WRITE => {
                let label = if key == READ { &words.read_root } else { &words.write_root };
                PathSetting::new(label.clone(), key, draft, PickRequest::folder(PAGE)).placeholder(words.none.clone()).show(ui).changed
            }
            CLOSED => when_closed(ui, draft, labels, settings.agents.when_app_closed),
            _ => false,
        }
    }
}

fn flag(ui: &mut Ui, draft: &mut SettingsDraft, key: &str, label: Label, default: bool) -> bool {
    let mut value = draft.get(key).unwrap_or(default);
    if crate::preferences::check(ui, label, &mut value) {
        draft.set(key, &value);
        return true;
    }
    false
}

fn port(ui: &mut Ui, draft: &mut SettingsDraft, words: &AgentsWords, default: u32) -> bool {
    let current = draft.get::<u32>(PORT).unwrap_or(default);
    let number = NumberField::new(words.control_port.clone(), Bind::given(Some(f64::from(current))))
        .codec(NumberCodec::new(Env::of(ui).units().reader(None), 0))
        .range(0.0..=f64::from(u16::MAX))
        .step(1.0);
    let next = number.show(ui).edit.events.landed().copied().flatten();
    if let Some(port) = next.map(|value| value.round() as u32).filter(|port| *port != current) {
        draft.set(PORT, &port);
        return true;
    }
    false
}

fn when_closed(ui: &mut Ui, draft: &mut SettingsDraft, labels: &PageLabels, default: WhenAppClosed) -> bool {
    let current = draft.get::<WhenAppClosed>(CLOSED).unwrap_or(default);
    let words = &labels.words;
    let app = [("app", APP_NAME)];
    let entries = WhenAppClosed::ALL.map(|mode| {
        let caption: Label = match mode {
            WhenAppClosed::Launch => words.launch.fill(&app).into(),
            WhenAppClosed::Headless => words.headless.clone(),
            WhenAppClosed::Error => words.ask.fill(&app).into(),
        };
        Entry::new(mode, caption)
    });
    let select = Select::new(labels.closed.clone(), Bind::given(current), &entries).show_picker(ui);
    if let Some(next) = select.events.landed().filter(|next| **next != current) {
        draft.set(CLOSED, next);
        return true;
    }
    false
}
