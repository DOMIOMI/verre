//! The new-thread page: which agent, which folder, and the settings it offers before the thread
//! exists. Ported from `apps/web/src/components/chat/NewThread.tsx`.

use std::collections::BTreeMap;

use serde_json::{json, Value};
use verre_proto::{
    rpc::AgentOptionsResult, AgentInfo, AgentKind, AuthState, ConfigCategory, ConfigOption,
    SlashCommand,
};

use super::Store;
use crate::{
    format::{basename, path_key},
    prefs::{self, remember_agent_option, saved_agent_options, OptionChange},
    sidebar::{is_quick_chat_folder, is_scratch_or_temp},
};

#[derive(Debug, Clone, Default)]
pub struct NewThread {
    /// The agent the user picked, or the route or the last one.
    chosen_agent: Option<String>,
    project: Option<String>,
    /// What the options below were read for.
    context: String,
    seq: u64,
    base: Vec<ConfigOption>,
    pub commands: Vec<SlashCommand>,
    overrides: BTreeMap<String, String>,
    defaults: BTreeMap<String, String>,
    /// Some options only show after a session exists.
    pub needs_session: bool,
    pub error: Option<String>,
    pub loading: bool,
    default_model_accepted: bool,
    attempt: u64,
}

fn usable(agent: &AgentInfo) -> bool {
    agent.installed && agent.error.is_none()
}

/// Why a thread cannot go on, although it can still be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentGone {
    TurnedOff,
    Removed,
}

impl Store {
    pub fn agent_gone(&self, id: &str) -> Option<AgentGone> {
        if !self.agent_enabled(id) {
            return Some(AgentGone::TurnedOff);
        }
        let settled = self.settings.is_some() && !self.agents_loading && !self.agents.is_empty();
        let known = self.agents.iter().any(|agent| agent.id == id);
        (settled && !known).then_some(AgentGone::Removed)
    }

    fn agent_enabled(&self, id: &str) -> bool {
        self.settings
            .as_ref()
            .and_then(|s| s.agents.get(id))
            .is_none_or(|a| a.enabled)
    }

    /// Picks the preselected agent: the chosen one if usable, else a signed-in one, else any.
    /// A turned-off agent is never picked.
    pub fn new_thread_agent(&self) -> Option<&AgentInfo> {
        let chosen = self.new_thread.chosen_agent.as_deref();
        let agents = &self.agents;
        let enabled = |a: &&AgentInfo| self.agent_enabled(&a.id) && usable(a);
        let signed_in = |a: &&AgentInfo| a.auth.state != AuthState::Required;
        agents
            .iter()
            .find(|a| Some(a.id.as_str()) == chosen && enabled(a))
            .or_else(|| agents.iter().find(|a| enabled(a) && signed_in(a)))
            .or_else(|| agents.iter().find(enabled))
    }

    /// Agents the picker lists: enabled installed ones, else every enabled one.
    pub fn picker_agents(&self) -> Vec<&AgentInfo> {
        let installed: Vec<&AgentInfo> = self
            .agents
            .iter()
            .filter(|a| self.agent_enabled(&a.id) && a.installed)
            .collect();
        if !installed.is_empty() {
            return installed;
        }
        self.agents
            .iter()
            .filter(|a| self.agent_enabled(&a.id))
            .collect()
    }

    /// Turning agents off left nothing to start a thread with, rather than none being installed.
    pub fn no_agents_enabled(&self) -> bool {
        self.settings.is_some()
            && !self.agents_loading
            && !self
                .agents
                .iter()
                .any(|a| a.installed && self.agent_enabled(&a.id))
            && (self.agents.iter().any(|a| a.installed)
                || !self.agents.is_empty() && self.picker_agents().is_empty())
    }

    /// The folder a new thread starts in, as the project names it.
    pub fn new_thread_cwd(&self) -> Option<String> {
        let project = self.new_thread.project.as_deref()?;
        Some(
            self.projects
                .iter()
                .find(|p| path_key(&p.path) == path_key(project))
                .map_or_else(|| project.to_owned(), |p| p.path.clone()),
        )
    }

    pub fn missing_folder(&self) -> bool {
        self.new_thread_cwd().is_some_and(|cwd| {
            self.projects
                .iter()
                .any(|p| path_key(&p.path) == path_key(&cwd) && !p.exists)
        })
    }

    /// The folder remembered choices and the last project belong to; none for quick chats.
    fn real_project(&self) -> Option<String> {
        self.new_thread_cwd().filter(|cwd| {
            !is_scratch_or_temp(cwd)
                && !is_quick_chat_folder(cwd, &self.projects, self.app.as_ref())
        })
    }

    fn can_prepare(&self, agent: &AgentInfo) -> bool {
        agent.kind != AgentKind::Acp || agent.capabilities.session_management.delete
    }

    /// Called whenever the page shows; reads the options again when anything they depend on
    /// changed.
    pub fn show_new_thread(&mut self, project: Option<&str>, agent: Option<&str>) {
        if let Some(agent) = agent {
            self.new_thread.chosen_agent = Some(agent.to_owned());
        } else if self.new_thread.chosen_agent.is_none() {
            self.new_thread.chosen_agent = self.ui.last_agent.clone();
        }
        self.new_thread.project = project.map(str::to_owned);
        let cwd = self.new_thread_cwd();
        let agent = self.new_thread_agent().map(|a| {
            (
                a.id.clone(),
                a.version.clone(),
                a.auth.state == AuthState::Required,
                a.kind,
            )
        });
        let revision = agent
            .as_ref()
            .map_or(0, |a| self.options_revision.get(&a.0).copied().unwrap_or(0));
        let context = json!([
            agent.as_ref().map(|a| (&a.0, &a.1, a.2)),
            cwd,
            self.real_project(),
            self.ui.bypass_memory_scope == prefs::BypassScope::Global,
            self.missing_folder(),
            self.new_thread.attempt,
            revision
        ])
        .to_string();
        if context == self.new_thread.context {
            return;
        }
        self.new_thread.context = context;
        self.read_options();
    }

    pub fn choose_agent(&mut self, id: &str) {
        self.new_thread.chosen_agent = Some(id.to_owned());
        let project = self.new_thread.project.clone();
        self.show_new_thread(project.as_deref(), None);
        self.touch_lists();
    }

    pub fn retry_options(&mut self) {
        self.new_thread.attempt += 1;
        let project = self.new_thread.project.clone();
        self.show_new_thread(project.as_deref(), None);
    }

    fn reset_options(&mut self) {
        let page = &mut self.new_thread;
        page.seq += 1;
        page.base.clear();
        page.defaults.clear();
        page.commands.clear();
        page.overrides.clear();
        page.needs_session = false;
        page.error = None;
        page.default_model_accepted = false;
        page.loading = false;
    }

    fn options_params(&self, agent: &str) -> Value {
        let mut params = json!({ "agentId": agent });
        if let Some(cwd) = self.new_thread_cwd() {
            params["cwd"] = cwd.into();
        }
        params
    }

    fn read_options(&mut self) {
        self.reset_options();
        let missing = self.missing_folder();
        let Some(agent) = self
            .new_thread_agent()
            .filter(|a| a.auth.state != AuthState::Required && !missing)
            .map(|a| a.id.clone())
        else {
            return;
        };
        self.new_thread.loading = true;
        let seq = self.new_thread.seq;
        let params = self.options_params(&agent);
        self.call::<AgentOptionsResult>("agents.options", params, move |store, result| {
            if store.new_thread.seq != seq {
                return;
            }
            store.new_thread.loading = false;
            match result {
                Ok(result) => store.hydrate_options(&agent, result, false),
                Err(error) => store.new_thread.error = Some(error.message),
            }
        });
    }

    fn set_base(&mut self, options: Vec<ConfigOption>) {
        self.new_thread.defaults = options
            .iter()
            .map(|o| (o.id.clone(), o.current_value.clone()))
            .collect();
        self.new_thread.base = options;
    }

    fn saved(&self, agent: &str, options: &[ConfigOption]) -> BTreeMap<String, String> {
        saved_agent_options(
            &self.prefs,
            agent,
            self.real_project().as_deref(),
            options,
            self.ui.bypass_memory_scope,
        )
    }

    /// Applies remembered choices; a remembered model is read again for its thinking levels.
    fn hydrate_options(&mut self, agent: &str, result: AgentOptionsResult, prepare: bool) {
        self.new_thread.commands = result.commands;
        self.new_thread.needs_session = result.needs_session;
        let saved = self.saved(agent, &result.options);
        let model = result
            .options
            .iter()
            .find(|o| o.category == ConfigCategory::Model)
            .cloned();
        self.set_base(result.options);
        self.new_thread.overrides = saved.clone();
        let Some(model) = model else { return };
        let Some(chosen) = saved
            .get(&model.id)
            .filter(|chosen| **chosen != model.current_value)
            .cloned()
        else {
            return;
        };
        let mut params = self.options_params(agent);
        params["selected"] = json!({ model.id.clone(): chosen });
        if prepare {
            params["prepare"] = true.into();
        }
        let seq = self.new_thread.seq;
        let agent = agent.to_owned();
        self.call::<AgentOptionsResult>("agents.options", params, move |store, result| {
            if store.new_thread.seq != seq {
                return;
            }
            match result {
                Ok(result) => store.hydrate_model(&agent, &chosen, result),
                Err(error) => store.new_thread.error = Some(error.message),
            }
        });
    }

    fn hydrate_model(&mut self, agent: &str, saved_model: &str, result: AgentOptionsResult) {
        if result.needs_session {
            self.new_thread.needs_session = true;
            let mut merged: Vec<ConfigOption> = self
                .new_thread
                .base
                .iter()
                .filter(|o| o.category != ConfigCategory::ThoughtLevel)
                .cloned()
                .collect();
            for option in result.options {
                if option.category == ConfigCategory::Model {
                    continue;
                }
                match merged.iter_mut().find(|o| o.id == option.id) {
                    Some(known) => *known = option,
                    None => merged.push(option),
                }
            }
            self.new_thread.base = merged;
            return;
        }
        let selected = result
            .options
            .iter()
            .find(|o| o.category == ConfigCategory::Model)
            .cloned();
        if selected.as_ref().map(|o| o.current_value.as_str()) != Some(saved_model) {
            let mut available = self.saved(agent, &result.options);
            if let Some(model) = &selected {
                available.remove(&model.id);
            }
            for option in &result.options {
                if option.category == ConfigCategory::ThoughtLevel {
                    available.remove(&option.id);
                }
            }
            self.set_base(result.options);
            self.new_thread.overrides = available;
            return;
        }
        let saved = self.saved(agent, &result.options);
        for option in &result.options {
            if option.category != ConfigCategory::Model {
                self.new_thread
                    .defaults
                    .insert(option.id.clone(), option.current_value.clone());
            }
            if option.category == ConfigCategory::ThoughtLevel {
                self.new_thread.overrides.remove(&option.id);
                if let Some(value) = saved.get(&option.id) {
                    self.new_thread
                        .overrides
                        .insert(option.id.clone(), value.clone());
                }
            }
        }
        self.new_thread.base = result.options;
    }

    /// The settings as the page shows them.
    /// What the agent itself has selected, before the user's choices.
    pub fn new_option_defaults(&self) -> &BTreeMap<String, String> {
        &self.new_thread.defaults
    }

    pub fn new_thread_options(&self) -> Vec<ConfigOption> {
        self.new_thread
            .base
            .iter()
            .map(|option| {
                let mut option = option.clone();
                if let Some(value) = self.new_thread.overrides.get(&option.id) {
                    if option.choices.iter().any(|c| c.value == *value) {
                        option.current_value = value.clone();
                    }
                }
                option
            })
            .collect()
    }

    fn saved_model(&self) -> Option<String> {
        let agent = self.new_thread_agent()?;
        let memory = self.prefs.get("agentOptions")?.get(&agent.id)?;
        let model_id = self
            .new_thread
            .base
            .iter()
            .find(|o| o.category == ConfigCategory::Model)
            .map_or("model", |o| o.id.as_str());
        memory
            .get("model")
            .or_else(|| memory.get("options")?.get(model_id))
            .and_then(Value::as_str)
            .map(str::to_owned)
    }

    /// The message shown when a remembered model is not offered any more.
    pub fn missing_model(&self) -> Option<String> {
        let saved = self.saved_model()?;
        let options = self.new_thread_options();
        let model = options.iter().find(|o| o.category == ConfigCategory::Model);
        if model.is_some_and(|m| m.current_value == saved)
            || self.new_thread.default_model_accepted
            || self.new_thread.loading
            || model.is_none()
        {
            return None;
        }
        let withdrawn = model.is_some_and(|m| !m.choices.iter().any(|c| c.value == saved));
        Some(if withdrawn {
            let agent = self.new_thread_agent().map_or("", |a| a.name.as_str());
            self.trv("composer.modelWithdrawn", &[("agent", agent)])
        } else {
            self.tr("composer.modelUnavailable").to_owned()
        })
    }

    pub fn use_default_model(&mut self) {
        self.new_thread.default_model_accepted = true;
        self.touch_lists();
    }

    /// Reads options from a session created for that purpose and removed again.
    pub fn prepare_options(&mut self) {
        let Some(agent) = self.new_thread_agent().map(|a| a.id.clone()) else {
            return;
        };
        self.new_thread.seq += 1;
        let seq = self.new_thread.seq;
        self.new_thread.loading = true;
        let mut params = self.options_params(&agent);
        params["prepare"] = true.into();
        self.call::<AgentOptionsResult>("agents.options", params, move |store, result| {
            if store.new_thread.seq != seq {
                return;
            }
            store.new_thread.loading = false;
            match result {
                Ok(result) => {
                    store.new_thread.error = None;
                    store.hydrate_options(&agent, result, true);
                }
                Err(error) => store.toast_error(error.message),
            }
        });
    }

    pub fn can_prepare_options(&self) -> bool {
        let page = &self.new_thread;
        !page.loading
            && !page.needs_session
            && !self.missing_folder()
            && self
                .new_thread_agent()
                .is_some_and(|a| a.auth.state != AuthState::Required && self.can_prepare(a))
    }

    /// The options only show in a session, and this agent's can be removed afterwards.
    pub fn can_load_options(&self) -> bool {
        self.new_thread.needs_session
            && !self.new_thread.loading
            && self
                .new_thread_agent()
                .is_some_and(|a| a.auth.state != AuthState::Required && self.can_prepare(a))
    }

    fn remember(
        &mut self,
        agent: &str,
        option: &ConfigOption,
        value: &str,
        active_model: Option<&str>,
    ) {
        let cwd = self.real_project();
        let default = self.new_thread.defaults.get(&option.id).cloned();
        let value = remember_agent_option(
            &self.prefs,
            OptionChange {
                agent_id: agent,
                cwd: cwd.as_deref(),
                option,
                value,
                default_value: default.as_deref(),
                active_model,
                scope: self.ui.bypass_memory_scope,
            },
        );
        self.save_pref("agentOptions", value, true);
    }

    pub fn choose_new_option(&mut self, id: &str, value: &str) {
        let Some(changed) = self.new_thread.base.iter().find(|o| o.id == id).cloned() else {
            return;
        };
        let Some(agent) = self.new_thread_agent().cloned() else {
            return;
        };
        if changed.category != ConfigCategory::Model {
            self.new_thread
                .overrides
                .insert(id.to_owned(), value.to_owned());
            let active = self
                .new_thread_options()
                .into_iter()
                .find(|o| o.category == ConfigCategory::Model)
                .map(|o| o.current_value);
            self.remember(&agent.id, &changed, value, active.as_deref());
            self.touch_lists();
            return;
        }
        self.new_thread.seq += 1;
        let seq = self.new_thread.seq;
        self.new_thread.loading = true;
        let can_prepare = self.can_prepare(&agent);
        let mut params = self.options_params(&agent.id);
        params["selected"] = json!({ id: value });
        if can_prepare {
            params["prepare"] = true.into();
        }
        let (id, value) = (id.to_owned(), value.to_owned());
        self.call::<AgentOptionsResult>("agents.options", params, move |store, result| {
            if store.new_thread.seq != seq {
                return;
            }
            store.new_thread.loading = false;
            match result {
                Ok(result) => store.model_chosen(agent, changed, id, value, can_prepare, result),
                Err(error) => store.toast_error(error.message),
            }
        });
        self.touch_lists();
    }

    fn model_chosen(
        &mut self,
        agent: AgentInfo,
        changed: ConfigOption,
        id: String,
        value: String,
        can_prepare: bool,
        result: AgentOptionsResult,
    ) {
        if !can_prepare && result.needs_session {
            self.new_thread.default_model_accepted = false;
            self.new_thread.needs_session = true;
            let levels: Vec<String> = self
                .new_thread
                .base
                .iter()
                .filter(|o| o.category == ConfigCategory::ThoughtLevel)
                .map(|o| o.id.clone())
                .collect();
            self.new_thread
                .base
                .retain(|o| o.category != ConfigCategory::ThoughtLevel);
            self.new_thread.overrides.insert(id, value.clone());
            for level in levels {
                self.new_thread.overrides.remove(&level);
            }
            self.remember(&agent.id, &changed, &value, Some(&value));
            return;
        }
        let applied = result.options.iter().find(|o| o.id == id);
        let Some(applied) = applied.filter(|_| !result.needs_session) else {
            let message = self.tr("composer.modelUnavailable");
            return self.toast_error(message);
        };
        if applied.current_value != value {
            let message = self.trv("composer.modelWithdrawn", &[("agent", &agent.name)]);
            self.toast_error(message);
            return self.hydrate_options(&agent.id, result, false);
        }
        self.new_thread.default_model_accepted = false;
        self.remember(&agent.id, &changed, &value, Some(&value));
        self.new_thread.commands = result.commands;
        self.new_thread.needs_session = false;
        for option in &result.options {
            if option.category != ConfigCategory::Model
                || !self.new_thread.defaults.contains_key(&option.id)
            {
                self.new_thread
                    .defaults
                    .insert(option.id.clone(), option.current_value.clone());
            }
        }
        let remembered = self.saved(&agent.id, &result.options);
        let mut kept: BTreeMap<String, String> = self
            .new_thread
            .overrides
            .iter()
            .filter(|(key, chosen)| {
                result
                    .options
                    .iter()
                    .any(|o| o.id == **key && o.choices.iter().any(|c| c.value == **chosen))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for option in &result.options {
            if option.category == ConfigCategory::ThoughtLevel {
                match remembered.get(&option.id) {
                    Some(level) => kept.insert(option.id.clone(), level.clone()),
                    None => kept.remove(&option.id),
                };
            }
        }
        kept.insert(id, value);
        self.new_thread.overrides = kept;
        self.new_thread.base = result.options;
    }

    /// Why the first message cannot be sent yet.
    pub fn new_thread_blocked(&self) -> Option<String> {
        let agent = self.new_thread_agent()?;
        if agent.auth.state == AuthState::Required {
            return Some(self.tr("composer.needsSignIn").into());
        }
        let cwd = self.new_thread_cwd();
        let remote = self.app.as_ref().is_some_and(|a| a.remote_client);
        let known = cwd.as_ref().is_some_and(|cwd| {
            self.projects
                .iter()
                .any(|p| path_key(&p.path) == path_key(cwd))
        });
        if remote && cwd.is_some() && !known {
            return Some(self.tr("remote.knownProject").into());
        }
        if self.missing_folder() {
            return Some(self.tr("sidebar.missing").into());
        }
        if self.new_thread.loading {
            return Some(self.tr("common.loading").into());
        }
        self.missing_model()
    }

    /// Only the options the user's choice changes from the agent's default.
    pub fn start_options(&self) -> BTreeMap<String, String> {
        let shown = self.new_thread_options();
        self.new_thread
            .overrides
            .iter()
            .filter(|(id, value)| {
                shown
                    .iter()
                    .any(|o| o.id == **id && o.current_value == **value)
                    && self.new_thread.defaults.get(*id) != Some(value)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect()
    }

    /// Remembers the agent and project of a thread about to start.
    pub fn remember_start(&mut self) {
        if let Some(agent) = self.new_thread_agent().map(|a| a.id.clone()) {
            self.save_pref("lastAgent", agent.into(), false);
        }
        if let Some(cwd) = self.real_project() {
            self.save_pref("lastProject", cwd.into(), false);
        }
    }

    /// The display name of the chosen folder.
    pub fn new_thread_folder_name(&self) -> Option<String> {
        let cwd = self.new_thread_cwd()?;
        Some(
            self.projects
                .iter()
                .find(|p| path_key(&p.path) == path_key(&cwd))
                .map_or_else(|| basename(&cwd).to_owned(), |p| p.name.clone()),
        )
    }
}
