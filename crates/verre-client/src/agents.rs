//! The rules of the Agents settings page, ported from `components/settings/agentDraft.ts`,
//! `components/settings/CustomAgents.tsx`, `components/SignIn.tsx` and the agent cards of
//! `components/settings/SettingsView.tsx`.

use std::collections::{BTreeMap, HashSet};

use serde_json::{json, Map, Value};
use verre_proto::{
    rpc::{AgentSettings, CustomAcpAgent, Settings},
    AgentAuth, AgentInfo, AuthState,
};

/// Environment variables as the text field shows them, one `KEY=value` per line.
pub fn env_text(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines without a name before `=` are dropped; the value is kept as written.
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_owned(), value.to_owned()))
        .filter(|(key, _)| !key.is_empty())
        .collect()
}

/// Numbers of the lines `parse_env` would drop: not blank, and without a name before `=`.
pub fn bad_env_lines(text: &str) -> Vec<usize> {
    text.split('\n')
        .enumerate()
        .filter(|(_, line)| {
            !line.trim().is_empty()
                && line
                    .split_once('=')
                    .is_none_or(|(name, _)| name.trim().is_empty())
        })
        .map(|(index, _)| index + 1)
        .collect()
}

pub fn parse_args(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The patch saving one agent's launch options. The core merges it into what it holds, so a
/// removed variable is sent as null to take it out.
pub fn launch_patch(
    agent_id: &str,
    saved: &AgentSettings,
    binary: &str,
    args: &str,
    env: &str,
) -> Value {
    let next = parse_env(env);
    let mut variables: Map<String, Value> = saved
        .env
        .keys()
        .filter(|key| !next.contains_key(*key))
        .map(|key| (key.clone(), Value::Null))
        .collect();
    variables.extend(next.into_iter().map(|(key, value)| (key, value.into())));
    let binary = Some(binary.trim()).filter(|path| !path.is_empty());
    let mut agents = Map::new();
    agents.insert(
        agent_id.to_owned(),
        json!({
            "enabled": saved.enabled,
            "binaryPath": binary,
            "extraArgs": parse_args(args),
            "env": variables,
        }),
    );
    json!({ "agents": agents })
}

/// What an agent without saved settings runs with.
pub fn agent_settings(settings: Option<&Settings>, agent_id: &str) -> AgentSettings {
    settings
        .and_then(|settings| settings.agents.get(agent_id))
        .cloned()
        .unwrap_or_else(|| AgentSettings {
            enabled: true,
            ..AgentSettings::default()
        })
}

/// Added by the user, and not since taken over by a built-in agent of the same id.
pub fn is_custom(id: &str, builtin: &[String], settings: Option<&Settings>) -> bool {
    !builtin.iter().any(|known| known == id)
        && settings.is_some_and(|s| s.custom_acp_agents.iter().any(|agent| agent.id == id))
}

/// The agents with a card, each id once: those in use first, then the rest the page folds away.
pub fn grouped<'a>(
    agents: &'a [AgentInfo],
    builtin: &[String],
    settings: Option<&Settings>,
) -> (Vec<&'a AgentInfo>, Vec<&'a AgentInfo>) {
    let mut seen = HashSet::new();
    agents
        .iter()
        .filter(|agent| seen.insert(agent.id.as_str()))
        .partition(|agent| {
            agent.installed
                || is_custom(&agent.id, builtin, settings)
                || settings
                    .and_then(|s| s.agents.get(&agent.id))
                    .and_then(|a| a.binary_path.as_deref())
                    .is_some_and(|path| !path.is_empty())
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthBadge<'a> {
    Via(&'a str),
    SignedIn(Option<&'a str>),
    Required,
}

pub fn auth_badge(auth: &AgentAuth) -> Option<AuthBadge<'_>> {
    match (auth.provider.as_deref(), auth.state) {
        (Some(provider), state) if state != AuthState::Required => Some(AuthBadge::Via(provider)),
        (_, AuthState::Ok) => Some(AuthBadge::SignedIn(auth.account.as_deref())),
        (_, AuthState::Required) => Some(AuthBadge::Required),
        (_, AuthState::Unknown) => None,
    }
}

pub fn offers_sign_in(agent: &AgentInfo) -> bool {
    agent.installed
        && (agent.auth.state == AuthState::Required
            || (agent.auth.state != AuthState::Ok && !agent.auth.methods.is_empty()))
}

/// How to sign in from a terminal, for an agent that offers no method of its own.
pub fn terminal_sign_in(agent_id: &str) -> Option<&'static str> {
    match agent_id {
        "claude" => Some("claude auth login"),
        "codex" => Some("codex login"),
        "kiro" => Some("kiro-cli login"),
        "devin" => Some("devin auth login"),
        _ => None,
    }
}

/// The id a custom agent's name turns into.
pub fn slug(name: &str) -> String {
    let lower = name.to_lowercase();
    lower
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// FNV-1a in base 36, to tell apart names an ASCII slug cannot.
fn name_hash(name: &str) -> String {
    let mut hash = name.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit(hash % 36, 36).unwrap_or('0'));
        hash /= 36;
        if hash == 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

/// The stable id of a custom agent, from its name. A name with letters an ASCII slug would drop,
/// such as a Chinese one, adds a hash of the whole name; the web makes the same ids.
pub fn custom_agent_id(name: &str) -> String {
    let trimmed = name.trim();
    let slug = slug(trimmed);
    let lossless = trimmed
        .chars()
        .all(|c| c.is_ascii() || !c.is_alphanumeric());
    if trimmed.is_empty() || (!slug.is_empty() && lossless) {
        return slug;
    }
    let stem = if slug.is_empty() { "agent" } else { &slug };
    format!("{stem}-{}", name_hash(trimmed))
}

/// The custom agent being added or edited. The whole list is saved at once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CustomDraft {
    /// The id of the agent being edited; `None` when adding one.
    pub original: Option<String>,
    pub name: String,
    pub command: String,
    pub args: String,
    pub env: String,
}

impl CustomDraft {
    pub fn new() -> Self {
        Self {
            args: "acp".to_owned(),
            ..Self::default()
        }
    }

    pub fn edit(agent: &CustomAcpAgent) -> Self {
        Self {
            original: Some(agent.id.clone()),
            name: agent.name.clone(),
            command: agent.command.clone(),
            args: agent.args.join("\n"),
            env: env_text(&agent.env),
        }
    }

    /// Fixed once created; a new agent's follows its name.
    pub fn id(&self) -> String {
        self.original
            .clone()
            .unwrap_or_else(|| custom_agent_id(&self.name))
    }

    /// The id belongs to a built-in, detected or other custom agent.
    pub fn clashes(&self, reserved: &[String], list: &[CustomAcpAgent]) -> bool {
        let id = self.id();
        self.original.as_deref() != Some(id.as_str())
            && (reserved.contains(&id) || list.iter().any(|agent| agent.id == id))
    }

    /// The message saying why it cannot be saved yet.
    pub fn missing(&self, reserved: &[String], list: &[CustomAcpAgent]) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some("custom.needName")
        } else if self.command.trim().is_empty() {
            Some("custom.needCommand")
        } else {
            self.clashes(reserved, list).then_some("custom.idTaken")
        }
    }

    pub fn is_valid(&self, reserved: &[String], list: &[CustomAcpAgent]) -> bool {
        self.missing(reserved, list).is_none()
            && !self.id().is_empty()
            && bad_env_lines(&self.env).is_empty()
    }

    /// The list with this agent added or replaced.
    pub fn applied(&self, list: &[CustomAcpAgent]) -> Vec<CustomAcpAgent> {
        let entry = CustomAcpAgent {
            id: self.id(),
            name: self.name.trim().to_owned(),
            command: self.command.trim().to_owned(),
            args: parse_args(&self.args),
            env: parse_env(&self.env),
        };
        let mut next = list.to_vec();
        match &self.original {
            None => next.push(entry),
            Some(original) => {
                for agent in &mut next {
                    if agent.id == *original {
                        *agent = entry.clone();
                    }
                }
            }
        }
        next
    }
}

/// Ids a custom agent may not take: built in, or detected and not the user's own.
pub fn reserved_ids(
    agents: &[AgentInfo],
    builtin: &[String],
    settings: Option<&Settings>,
) -> Vec<String> {
    let mut ids = builtin.to_vec();
    for agent in agents {
        if !is_custom(&agent.id, builtin, settings) && !ids.contains(&agent.id) {
            ids.push(agent.id.clone());
        }
    }
    ids
}

#[cfg(test)]
mod tests {
    use super::*;
    use verre_proto::AuthMethod;

    fn agent(id: &str, installed: bool) -> AgentInfo {
        serde_json::from_value(json!({
            "id": id, "name": id, "kind": "acp", "installed": installed,
            "path": null, "version": null, "error": null,
            "auth": {"state": "unknown", "methods": [], "account": null},
            "capabilities": {"imageInput": false, "midTurnInput": false, "resume": false,
                             "listSessions": false},
        }))
        .unwrap()
    }

    fn custom(id: &str) -> CustomAcpAgent {
        CustomAcpAgent {
            id: id.into(),
            name: id.into(),
            command: "run".into(),
            args: vec!["acp".into()],
            env: BTreeMap::new(),
        }
    }

    #[test]
    fn launch_options_read_as_the_web_reads_them() {
        assert_eq!(parse_args(" --a \r\n\n--b=1\n"), ["--a", "--b=1"]);
        let env = parse_env("A=1\r\n B = x=y \nnone\n=lost\n  =lost\n");
        assert_eq!(env_text(&env), "A=1\nB= x=y ");
    }

    #[test]
    fn saving_removes_variables_the_text_no_longer_names() {
        let saved = AgentSettings {
            enabled: false,
            env: BTreeMap::from([("OLD".into(), "1".into()), ("KEPT".into(), "2".into())]),
            ..AgentSettings::default()
        };
        assert_eq!(
            launch_patch("codex", &saved, "  ", "-v", "KEPT=3\nNEW=4"),
            json!({"agents": {"codex": {
                "enabled": false,
                "binaryPath": null,
                "extraArgs": ["-v"],
                "env": {"OLD": null, "KEPT": "3", "NEW": "4"},
            }}})
        );
        assert_eq!(
            launch_patch("codex", &saved, " /bin/codex ", "", "")["agents"]["codex"],
            json!({"enabled": false, "binaryPath": "/bin/codex", "extraArgs": [],
                   "env": {"OLD": null, "KEPT": null}})
        );
    }

    #[test]
    fn cards_in_use_come_first_and_ids_once() {
        let agents = [
            agent("claude", false),
            agent("codex", true),
            agent("codex", true),
            agent("mine", false),
            agent("goose", false),
        ];
        let builtin = vec!["claude".to_owned(), "codex".into(), "goose".into()];
        let mut settings = Settings {
            custom_acp_agents: vec![custom("mine")],
            ..Settings::default()
        };
        settings.agents.insert(
            "goose".into(),
            AgentSettings {
                binary_path: Some("/g".into()),
                ..AgentSettings::default()
            },
        );
        let (used, more) = grouped(&agents, &builtin, Some(&settings));
        let ids = |list: &[&AgentInfo]| list.iter().map(|a| a.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&used), ["codex", "mine", "goose"]);
        assert_eq!(ids(&more), ["claude"]);
        assert!(!is_custom("codex", &builtin, Some(&settings)));
        assert_eq!(
            reserved_ids(&agents, &builtin, Some(&settings)),
            ["claude", "codex", "goose"]
        );
    }

    #[test]
    fn badges_and_sign_in_follow_the_auth_state() {
        let mut info = agent("x", true);
        assert_eq!(auth_badge(&info.auth), None);
        assert!(!offers_sign_in(&info));
        info.auth.methods = vec![AuthMethod {
            id: "m".into(),
            name: "M".into(),
            description: None,
        }];
        assert!(offers_sign_in(&info));
        info.auth.state = AuthState::Ok;
        assert_eq!(auth_badge(&info.auth), Some(AuthBadge::SignedIn(None)));
        assert!(!offers_sign_in(&info));
        info.auth.provider = Some("bedrock".into());
        assert_eq!(auth_badge(&info.auth), Some(AuthBadge::Via("bedrock")));
        info.auth.state = AuthState::Required;
        assert_eq!(auth_badge(&info.auth), Some(AuthBadge::Required));
        assert!(offers_sign_in(&info));
        info.installed = false;
        assert!(!offers_sign_in(&info));
    }

    #[test]
    fn custom_agents_take_a_free_id_from_their_name() {
        assert_eq!(slug("  My Agent_2! "), "my-agent-2");
        assert_eq!(slug("!!!"), "");
        // The ids the web gives the same names.
        for (name, id) in [
            ("My Agent", "my-agent"),
            (" 助手 ", "agent-j3mx75"),
            ("写作 agent", "agent-bmyytr"),
            ("翻译 agent", "agent-1kocqbh"),
            ("Café", "caf-1ln98yx"),
            ("!!!", "agent-ckr8de"),
            ("  ", ""),
        ] {
            assert_eq!(custom_agent_id(name), id, "{name}");
        }
        assert_eq!(
            bad_env_lines("KEY=value\n\nEXPORT KEY\n=x\n  =y\nA==b"),
            [3, 4, 5]
        );
        let list = vec![custom("mine")];
        let reserved = vec!["claude".to_owned()];
        let mut draft = CustomDraft::new();
        assert!(!draft.is_valid(&reserved, &list));
        draft.name = "Claude".into();
        draft.command = "agent".into();
        assert!(draft.clashes(&reserved, &list));
        draft.name = "Mine".into();
        assert!(!draft.is_valid(&reserved, &list));
        draft.name = "Other".into();
        assert!(draft.is_valid(&reserved, &list));
        assert_eq!(draft.applied(&list).len(), 2);
        assert_eq!(draft.applied(&list)[1].args, ["acp"]);

        let mut edit = CustomDraft::edit(&list[0]);
        edit.name = "Renamed".into();
        assert_eq!(edit.id(), "mine");
        assert!(edit.is_valid(&reserved, &list));
        assert_eq!(edit.applied(&list)[0].name, "Renamed");
        assert_eq!(edit.applied(&list).len(), 1);
    }
}
