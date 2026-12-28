//! What this computer's update rows show, ported from `state/updates.ts` and the About page.
//! The store carries the requests out; see `store/updates.rs`.

use verre_proto::rpc::{AppInfo, UpdateCheckResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub stage: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Updates {
    pub check: Option<UpdateCheckResult>,
    pub checking: bool,
    pub installing: bool,
    /// Work is still running; the user decides whether to stop it.
    pub confirm: bool,
    pub progress: Option<Progress>,
    /// The version already announced in a toast.
    pub(crate) announced: Option<String>,
}

/// Whether this window may update that computer and change its switch.
pub fn manages(info: Option<&AppInfo>) -> bool {
    info.is_some_and(|info| !info.remote_client || info.manage_host)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status<'a> {
    Failed(&'a str),
    Restarting,
    Installing,
    Downloading(u32),
    NotChecked,
    UpToDate,
    Available {
        version: &'a str,
        installable: bool,
        manages: bool,
    },
}

impl Updates {
    pub fn new_version(&self) -> Option<&str> {
        self.check
            .as_ref()
            .filter(|check| check.available)
            .and_then(|check| check.latest_version.as_deref())
    }

    /// Whether to draw attention to an update, as the About entry's dot does.
    pub fn offered(&self) -> bool {
        self.installing || self.new_version().is_some()
    }

    /// Only this computer can open the release page for the user; another one has to replace
    /// itself.
    pub fn installable(&self, info: Option<&AppInfo>) -> bool {
        self.new_version().is_some()
            && manages(info)
            && (self.check.as_ref().is_some_and(|c| c.can_auto_install)
                || info.is_some_and(|i| !i.remote_client))
    }

    pub fn percent(&self) -> u32 {
        self.progress
            .as_ref()
            .and_then(|p| Some((p.downloaded_bytes, p.total_bytes.filter(|t| *t > 0)?)))
            .map_or(0, |(done, total)| {
                (done as f64 / total as f64 * 100.0).round().min(100.0) as u32
            })
    }

    pub fn status(&self, info: Option<&AppInfo>) -> Status<'_> {
        if let Some(progress) = &self.progress {
            if let Some(error) = &progress.error {
                return Status::Failed(error);
            }
            match progress.stage.as_str() {
                "restarting" => return Status::Restarting,
                "installing" => return Status::Installing,
                _ => {}
            }
        }
        if self.installing {
            return Status::Downloading(self.percent());
        }
        if self.check.is_none() {
            return Status::NotChecked;
        }
        match self.new_version() {
            None => Status::UpToDate,
            Some(version) => Status::Available {
                version,
                installable: self.installable(info),
                manages: manages(info),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn info(remote: bool, manage: bool) -> AppInfo {
        serde_json::from_value(json!({
            "version": "1.0.0", "protocolVersion": 1, "platform": "windows", "hostname": "pc",
            "homeDir": "/h", "dataDir": "/d", "quickChatDirs": [],
            "remoteClient": remote, "manageHost": manage,
        }))
        .unwrap()
    }

    fn available(can_auto_install: bool) -> UpdateCheckResult {
        UpdateCheckResult {
            current_version: "1.0.0".into(),
            latest_version: Some("1.1.0".into()),
            available: true,
            can_auto_install,
            release_url: None,
            notes: None,
            published_at: None,
        }
    }

    #[test]
    fn the_status_line_follows_check_and_progress() {
        let local = info(false, false);
        let mut updates = Updates::default();
        assert_eq!(updates.status(Some(&local)), Status::NotChecked);
        updates.check = Some(available(false));
        assert!(updates.offered() && updates.installable(Some(&local)));
        assert!(!updates.installable(Some(&info(true, true))));
        assert!(!updates.installable(Some(&info(true, false))));
        assert_eq!(
            updates.status(Some(&info(true, false))),
            Status::Available {
                version: "1.1.0",
                installable: false,
                manages: false
            }
        );
        updates.installing = true;
        updates.progress = Some(Progress {
            stage: "downloading".into(),
            downloaded_bytes: 1,
            total_bytes: Some(3),
            error: None,
        });
        assert_eq!(updates.status(Some(&local)), Status::Downloading(33));
        updates.progress.as_mut().unwrap().stage = "restarting".into();
        assert_eq!(updates.status(Some(&local)), Status::Restarting);
        updates.progress.as_mut().unwrap().error = Some("broke".into());
        assert_eq!(updates.status(Some(&local)), Status::Failed("broke"));
        updates = Updates {
            check: Some(UpdateCheckResult {
                available: false,
                ..available(true)
            }),
            ..Updates::default()
        };
        assert_eq!(updates.status(Some(&local)), Status::UpToDate);
        assert!(!updates.offered());
    }
}
