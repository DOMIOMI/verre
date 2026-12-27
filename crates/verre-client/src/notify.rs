//! Port of the state half of `apps/web/src/lib/notifications.ts`.

use std::collections::{BTreeMap, HashMap, HashSet};

use verre_proto::{
    rpc::{
        BadgeClearMode, BadgeScope, BadgeTone, NotificationMode, NotificationSettings, Settings,
    },
    ThreadSummary,
};

use crate::thread_state::{attention, Attention};

pub fn settings(settings: Option<&Settings>) -> NotificationSettings {
    match settings {
        Some(settings) => {
            let mut resolved = settings.notifications.clone();
            // An older settings file turned notifications off with a single switch and has no
            // block of its own.
            if !settings.notifications_enabled && resolved == NotificationSettings::default() {
                resolved.mode = NotificationMode::Off;
            }
            resolved
        }
        None => NotificationSettings::default(),
    }
}

pub fn has_popup(mode: NotificationMode) -> bool {
    matches!(
        mode,
        NotificationMode::Notifications | NotificationMode::NotificationsAndSound
    )
}

pub fn has_sound(mode: NotificationMode) -> bool {
    matches!(
        mode,
        NotificationMode::Sound | NotificationMode::NotificationsAndSound
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Badge {
    pub count: u32,
    pub tone: BadgeTone,
}

impl Badge {
    pub const NONE: Badge = Badge {
        count: 0,
        tone: BadgeTone::Attention,
    };
}

pub fn badge(
    threads: &HashMap<String, ThreadSummary>,
    unread: &BTreeMap<String, bool>,
    settings: &NotificationSettings,
) -> Badge {
    if !settings.badge_enabled {
        return Badge::NONE;
    }
    let mut counted = HashSet::new();
    let mut input = false;
    for thread in threads.values() {
        if thread.parent.is_none() && attention(thread) == Some(Attention::Input) {
            counted.insert(thread.id.as_str());
            input = true;
        }
    }
    if settings.badge_scope == BadgeScope::Attention {
        for (id, flag) in unread {
            let Some(thread) = threads.get(id) else {
                continue;
            };
            if *flag && thread.parent.is_none() && !thread.archived {
                counted.insert(thread.id.as_str());
            }
        }
    }
    Badge {
        count: counted.len() as u32,
        tone: if input {
            BadgeTone::Input
        } else {
            BadgeTone::Attention
        },
    }
}

/// Adds what waits on other hosts.
pub fn add_hosts(
    mut badge: Badge,
    awaiting: u32,
    unread: u32,
    settings: &NotificationSettings,
) -> Badge {
    if !settings.badge_enabled {
        return Badge::NONE;
    }
    if awaiting > 0 {
        badge.tone = BadgeTone::Input;
        badge.count += awaiting;
    }
    if settings.badge_scope == BadgeScope::Attention {
        badge.count += unread;
    }
    badge
}

pub fn clears_on_focus(settings: &NotificationSettings) -> bool {
    settings.badge_clear == BadgeClearMode::OnWindowFocus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thread_state::tests::summary;
    use verre_proto::ThreadStatus;

    fn threads(entries: Vec<ThreadSummary>) -> HashMap<String, ThreadSummary> {
        entries
            .into_iter()
            .map(|thread| (thread.id.clone(), thread))
            .collect()
    }

    #[test]
    fn badge_follows_scope_and_tone() {
        let mut waiting = summary("w");
        waiting.status = ThreadStatus::AwaitingInput;
        let done = summary("d");
        let mut archived = summary("a");
        archived.archived = true;
        let all = threads(vec![waiting.clone(), done, archived]);
        let unread: BTreeMap<String, bool> = [("d", true), ("a", true), ("w", true)]
            .into_iter()
            .map(|(id, flag)| (id.to_string(), flag))
            .collect();
        let mut settings = NotificationSettings::default();
        assert_eq!(
            badge(&all, &unread, &settings),
            Badge {
                count: 2,
                tone: BadgeTone::Input
            }
        );
        settings.badge_scope = BadgeScope::NeedsInput;
        assert_eq!(badge(&all, &unread, &settings).count, 1);
        settings.badge_enabled = false;
        assert_eq!(badge(&all, &unread, &settings), Badge::NONE);
    }

    #[test]
    fn a_legacy_off_switch_turns_the_mode_off() {
        let mut stored = Settings {
            notifications_enabled: false,
            ..Settings::default()
        };
        assert_eq!(settings(Some(&stored)).mode, NotificationMode::Off);
        stored.notifications.mode = NotificationMode::Sound;
        assert_eq!(settings(Some(&stored)).mode, NotificationMode::Sound);
    }
}
