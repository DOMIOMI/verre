//! Port of `apps/web/src/state/threadState.ts`.

use verre_proto::{ThreadSource, ThreadStatus, ThreadSummary};

/// The agent is working, or is waiting for the user to answer it.
pub fn is_busy(status: ThreadStatus) -> bool {
    matches!(status, ThreadStatus::Running | ThreadStatus::AwaitingInput)
}

pub fn has_unseen_failure(thread: &ThreadSummary) -> bool {
    thread.status == ThreadStatus::Error
        && thread
            .unseen_failure_id
            .as_deref()
            .is_some_and(|id| !id.is_empty())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    Input,
    Error,
    Running,
}

/// Why the sidebar should draw the user's eye to a thread, if it should. A question the agent did
/// not wait on still needs its answer after the turn ends, unless the user put the thread away.
pub fn attention(thread: &ThreadSummary) -> Option<Attention> {
    if thread.status == ThreadStatus::AwaitingInput {
        return Some(Attention::Input);
    }
    if has_unseen_failure(thread) {
        return Some(Attention::Error);
    }
    if thread.status == ThreadStatus::Running {
        return Some(Attention::Running);
    }
    (thread.open_question && !thread.archived).then_some(Attention::Input)
}

pub fn needs_attention(thread: &ThreadSummary) -> bool {
    attention(thread).is_some()
}

pub fn is_excluded_codex(thread: &ThreadSummary) -> bool {
    thread.agent_id == "codex"
        && (thread.source == ThreadSource::Cloud
            || matches!(
                thread.origin.as_deref(),
                Some(
                    "chatgpt" | "Codex desktop catalog (cloud)" | "Codex desktop catalog (remote)"
                )
            ))
}

pub fn is_catalog_stub(thread: &ThreadSummary) -> bool {
    thread
        .origin
        .as_deref()
        .is_some_and(|origin| origin.starts_with("Codex desktop catalog ("))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NotificationKind {
    Complete,
    Input,
    Error,
}

/// What a change of status asks of the user. Finishing arrives as its own event.
pub fn transition_kind(before: ThreadStatus, thread: &ThreadSummary) -> Option<NotificationKind> {
    if before == thread.status || thread.parent.is_some() {
        return None;
    }
    if thread.status == ThreadStatus::AwaitingInput {
        return Some(NotificationKind::Input);
    }
    has_unseen_failure(thread).then_some(NotificationKind::Error)
}

/// Whether a finished thread is one the user would want to hear about.
pub fn completion_counts(thread: &ThreadSummary) -> bool {
    thread.parent.is_none() && !thread.archived && !is_excluded_codex(thread)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use verre_proto::ThreadParent;

    pub(crate) fn summary(id: &str) -> ThreadSummary {
        ThreadSummary {
            id: id.into(),
            agent_id: "claude".into(),
            native_id: id.into(),
            title: id.into(),
            preview: None,
            cwd: None,
            created_at: None,
            updated_at: 0,
            source: ThreadSource::Verre,
            origin: None,
            status: ThreadStatus::Idle,
            live: false,
            resumable: true,
            parent: None,
            child_count: 0,
            model: None,
            archived: false,
            pinned: false,
            internal: false,
            unseen_failure_id: None,
            open_question: false,
            auto_deny: false,
            auto_allow: false,
            forked_from: None,
        }
    }

    #[test]
    fn a_branch_goes_by_its_first_message_until_it_is_named() {
        let mut thread = summary("Fix the login");
        assert_eq!(thread.label(), "Fix the login");
        thread.forked_from = Some(verre_proto::ThreadFork {
            thread_id: "source".into(),
            title: "Fix the login".into(),
            first_message: None,
        });
        assert_eq!(thread.label(), "Fix the login");
        thread.forked_from.as_mut().unwrap().first_message = Some("Try OAuth".into());
        assert_eq!(thread.label(), "Try OAuth");
        thread.title = "OAuth login".into();
        assert_eq!(thread.label(), "OAuth login");
    }

    #[test]
    fn only_an_unseen_failure_asks_for_the_users_eye() {
        for status in [
            ThreadStatus::Idle,
            ThreadStatus::Running,
            ThreadStatus::AwaitingInput,
            ThreadStatus::Error,
        ] {
            for failure in [None, Some("f".to_string())] {
                let mut thread = summary("t");
                thread.status = status;
                thread.unseen_failure_id = failure.clone();
                let unseen = status == ThreadStatus::Error && failure.is_some();
                assert_eq!(has_unseen_failure(&thread), unseen);
                assert_eq!(
                    is_busy(status),
                    matches!(status, ThreadStatus::Running | ThreadStatus::AwaitingInput)
                );
                let expected = match status {
                    ThreadStatus::AwaitingInput => Some(Attention::Input),
                    ThreadStatus::Running => Some(Attention::Running),
                    ThreadStatus::Error if unseen => Some(Attention::Error),
                    _ => None,
                };
                assert_eq!(attention(&thread), expected);
            }
        }
    }

    #[test]
    fn a_seen_failure_is_forgotten() {
        let mut thread = summary("t");
        thread.status = ThreadStatus::Error;
        thread.unseen_failure_id = Some("f".into());
        assert_eq!(attention(&thread), Some(Attention::Error));
        thread.unseen_failure_id = None;
        assert_eq!(attention(&thread), None);
    }

    #[test]
    fn an_open_question_asks_for_an_answer_without_counting_as_busy() {
        let mut thread = summary("t");
        thread.open_question = true;
        assert_eq!(attention(&thread), Some(Attention::Input));
        assert!(!is_busy(thread.status));
        thread.archived = true;
        assert_eq!(attention(&thread), None);
    }

    #[test]
    fn alerts_and_completions_skip_child_threads() {
        let mut thread = summary("t");
        thread.status = ThreadStatus::AwaitingInput;
        assert_eq!(
            transition_kind(ThreadStatus::Running, &thread),
            Some(NotificationKind::Input)
        );
        assert_eq!(transition_kind(ThreadStatus::AwaitingInput, &thread), None);
        thread.parent = Some(ThreadParent {
            thread_id: "p".into(),
            call_id: None,
            confidence: verre_proto::LinkConfidence::Exact,
        });
        assert_eq!(transition_kind(ThreadStatus::Running, &thread), None);
        assert!(!completion_counts(&thread));
    }
}
