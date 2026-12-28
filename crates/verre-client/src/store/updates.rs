//! Checking for and installing updates of this computer's Verre, as `state/updates.ts` does.

use serde_json::json;
use verre_proto::rpc::{ErrorCode, UpdateCheckResult, UpdateInstallResult};

use super::{Status, Store, Timer};
use crate::updates::Progress;

const FIRST_CHECK_MS: i64 = 4_500;
const CHECK_EVERY_MS: i64 = 6 * 3_600_000;
const CHECK_AGAIN_MS: i64 = 30 * 60_000;

impl Store {
    /// The core answered, the first time or after a restart, which also ends its update.
    pub(super) fn updates_ready(&mut self) {
        let Some(device) = &self.device else {
            return;
        };
        let (version, remote) = (device.version.clone(), device.remote_client);
        self.updates.installing = false;
        self.updates.progress = None;
        if self
            .updates
            .check
            .as_ref()
            .is_some_and(|check| check.current_version != version)
        {
            self.updates.check = None;
        }
        // A paired device looks for updates only when asked to.
        if !remote && self.updates.check.is_none() {
            self.schedule(FIRST_CHECK_MS, Timer::Updates);
        }
    }

    /// The check the user asked for; a failure is shown.
    pub fn check_update(&mut self) {
        self.request_check(false, |_, _| {});
    }

    fn request_check(&mut self, silent: bool, then: impl FnOnce(&mut Store, bool) + 'static) {
        if self.updates.checking {
            return;
        }
        self.updates.checking = true;
        self.call::<UpdateCheckResult>("app.checkUpdate", json!({}), move |store, result| {
            store.updates.checking = false;
            match result {
                Ok(check) => {
                    store.updates.check = Some(check);
                    then(store, true);
                }
                Err(error) => {
                    if !silent {
                        store.toast_error(error.message);
                    }
                    then(store, false);
                }
            }
        });
        self.touch();
    }

    pub(super) fn scheduled_update_check(&mut self) {
        if self.connection != Status::Open || self.updates.checking {
            self.schedule(CHECK_AGAIN_MS, Timer::Updates);
            return;
        }
        self.request_check(true, |store, found| {
            if found {
                store.announce_update();
            }
            let delay = if found {
                CHECK_EVERY_MS
            } else {
                CHECK_AGAIN_MS
            };
            store.schedule(delay, Timer::Updates);
        });
    }

    /// One toast per new version, unless it will be installed without asking.
    fn announce_update(&mut self) {
        let Some(version) = self.updates.new_version().map(str::to_owned) else {
            return;
        };
        if self.updates.announced.as_deref() == Some(&version) {
            return;
        }
        let automatic = self.device_settings.as_ref().is_some_and(|s| s.auto_update)
            && self.device.as_ref().is_some_and(|d| d.self_update);
        if automatic {
            return;
        }
        let message = self.trv(
            "update.availableToast",
            &[("version", &format!("v{version}"))],
        );
        self.updates.announced = Some(version);
        self.toast_info(message);
    }

    /// Installs the newest release, or opens its page. Running work is asked about first.
    pub fn install_update(&mut self, force: bool) {
        if self.updates.installing {
            return;
        }
        self.updates.installing = true;
        self.updates.progress = None;
        self.updates.confirm = false;
        let params = if force {
            json!({"force": true})
        } else {
            json!({})
        };
        self.call::<UpdateInstallResult>("app.installUpdate", params, move |store, result| {
            match result {
                Ok(result) => {
                    if !result.restarting {
                        store.updates.installing = false;
                    }
                }
                Err(error) => {
                    store.updates.installing = false;
                    if !force && error.is(ErrorCode::BackgroundWork) {
                        store.updates.confirm = true;
                    } else {
                        store.toast_error(error.message);
                    }
                }
            }
        });
        self.touch();
    }

    pub fn dismiss_update_confirm(&mut self) {
        if std::mem::take(&mut self.updates.confirm) {
            self.touch();
        }
    }

    pub(super) fn update_progressed(&mut self, progress: Progress, done: bool) {
        self.updates.installing = !done || progress.stage == "restarting";
        if let Some(error) = &progress.error {
            self.toast_error(error.clone());
        }
        self.updates.progress = Some(progress);
    }
}
