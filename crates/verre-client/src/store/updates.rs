//! Checking for and installing updates of this computer's Verre and of the shown host's, as
//! `state/updates.ts` does.

use serde_json::{json, Value};
use verre_proto::rpc::{AppInfo, ErrorCode, UpdateCheckResult, UpdateInstallResult};

use super::{Status, Store, Timer};
use crate::{
    transport::Conn,
    updates::{Progress, Updates},
};

const FIRST_CHECK_MS: i64 = 4_500;
const CHECK_EVERY_MS: i64 = 6 * 3_600_000;
const CHECK_AGAIN_MS: i64 = 30 * 60_000;

/// The core of this computer, or that of the host the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Machine {
    Device,
    Host,
}

impl Machine {
    fn conn(self) -> Conn {
        match self {
            Machine::Device => Conn::Device,
            Machine::Host => Conn::Host,
        }
    }
}

impl Store {
    pub fn updates_of(&self, machine: Machine) -> &Updates {
        match machine {
            Machine::Device => &self.updates,
            Machine::Host => &self.host_updates,
        }
    }

    fn updates_mut(&mut self, machine: Machine) -> &mut Updates {
        match machine {
            Machine::Device => &mut self.updates,
            Machine::Host => &mut self.host_updates,
        }
    }

    pub fn machine_info(&self, machine: Machine) -> Option<&AppInfo> {
        match machine {
            Machine::Device => self.device.as_ref(),
            Machine::Host => self.app.as_ref(),
        }
    }

    /// The machine whose update to draw attention to: this computer first, then a shown host
    /// that can install it by itself.
    pub fn offered_update(&self) -> Option<&Updates> {
        if self.updates.offered() {
            return Some(&self.updates);
        }
        let host = &self.host_updates;
        let installs = host.installing || host.check.as_ref().is_some_and(|c| c.can_auto_install);
        (self.host.is_some() && host.offered() && installs).then_some(host)
    }

    /// A machine answered, the first time or after a restart, which also ends its update.
    pub(super) fn machine_ready(&mut self, machine: Machine, info: AppInfo) {
        let updates = self.updates_mut(machine);
        updates.installing = false;
        updates.progress = None;
        if updates
            .check
            .as_ref()
            .is_some_and(|check| check.current_version != info.version)
        {
            updates.check = None;
        }
        let unchecked = updates.check.is_none();
        // A paired device looks for updates only when asked to.
        let watches = match machine {
            Machine::Host => info.manage_host,
            Machine::Device => !info.remote_client,
        };
        if watches && unchecked {
            self.schedule(FIRST_CHECK_MS, Timer::Updates(machine));
        }
    }

    /// The check the user asked for; a failure is shown.
    pub fn check_update(&mut self, machine: Machine) {
        self.request_check(machine, false, |_, _| {});
    }

    fn request_check(
        &mut self,
        machine: Machine,
        silent: bool,
        then: impl FnOnce(&mut Store, bool) + 'static,
    ) {
        if self.updates_of(machine).checking {
            return;
        }
        self.updates_mut(machine).checking = true;
        let conn = machine.conn();
        self.call_on::<UpdateCheckResult>(
            conn,
            "app.checkUpdate",
            json!({}),
            move |store, result| {
                store.updates_mut(machine).checking = false;
                match result {
                    Ok(check) => {
                        store.updates_mut(machine).check = Some(check);
                        then(store, true);
                    }
                    Err(error) => {
                        if !silent {
                            store.toast_error(error.message);
                        }
                        then(store, false);
                    }
                }
            },
        );
        self.touch();
    }

    pub(super) fn scheduled_update_check(&mut self, machine: Machine) {
        if self.connection != Status::Open || self.updates_of(machine).checking {
            self.schedule(CHECK_AGAIN_MS, Timer::Updates(machine));
            return;
        }
        self.request_check(machine, true, move |store, found| {
            if found && machine == Machine::Device {
                store.announce_update();
            }
            let delay = if found {
                CHECK_EVERY_MS
            } else {
                CHECK_AGAIN_MS
            };
            store.schedule(delay, Timer::Updates(machine));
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

    /// That machine's own automatic update switch, once read.
    pub fn auto_update(&self, machine: Machine) -> Option<bool> {
        let settings = match machine {
            Machine::Device => &self.device_settings,
            Machine::Host => &self.settings,
        };
        settings.as_ref().map(|settings| settings.auto_update)
    }

    pub fn beta_updates(&self, machine: Machine) -> Option<bool> {
        match machine {
            Machine::Device => &self.device_settings,
            Machine::Host => &self.settings,
        }
        .as_ref()
        .map(|s| s.beta_updates)
    }

    pub fn set_beta_updates(&mut self, machine: Machine, on: bool) {
        let updates = self.updates_mut(machine);
        if updates.installing || updates.checking {
            return;
        }
        updates.check = None;
        updates.progress = None;
        updates.confirm = false;
        updates.checking = true;
        self.call_on::<Value>(
            machine.conn(),
            "settings.update",
            json!({"patch":{"betaUpdates":on}}),
            move |store, result| {
                store.updates_mut(machine).checking = false;
                match result {
                    Ok(settings) if settings["betaUpdates"] == on => {
                        store.fetch_settings();
                        store.check_update(machine);
                    }
                    Ok(_) => store.toast_error("Update the host to enable beta releases"),
                    Err(error) => store.toast_error(error.message),
                }
            },
        );
    }

    pub fn set_auto_update(
        &mut self,
        machine: Machine,
        on: bool,
        then: impl FnOnce(&mut Store) + 'static,
    ) {
        let patch = json!({"patch": {"autoUpdate": on}});
        self.call_on::<Value>(
            machine.conn(),
            "settings.update",
            patch,
            move |store, result| {
                if let Err(error) = result {
                    store.toast_error(error.message);
                }
                store.fetch_settings();
                then(store);
            },
        );
    }

    /// Installs the newest release, or opens its page. Running work is asked about first.
    pub fn install_update(&mut self, machine: Machine, force: bool) {
        let updates = self.updates_mut(machine);
        if updates.installing {
            return;
        }
        updates.installing = true;
        updates.progress = None;
        updates.confirm = false;
        let params = if force {
            json!({"force": true})
        } else {
            json!({})
        };
        let conn = machine.conn();
        self.call_on::<UpdateInstallResult>(
            conn,
            "app.installUpdate",
            params,
            move |store, result| match result {
                Ok(result) => {
                    if !result.restarting {
                        store.updates_mut(machine).installing = false;
                    }
                }
                Err(error) => {
                    store.updates_mut(machine).installing = false;
                    if !force && error.is(ErrorCode::BackgroundWork) {
                        store.updates_mut(machine).confirm = true;
                    } else {
                        store.toast_error(error.message);
                    }
                }
            },
        );
        self.touch();
    }

    pub fn dismiss_update_confirm(&mut self, machine: Machine) {
        if std::mem::take(&mut self.updates_mut(machine).confirm) {
            self.touch();
        }
    }

    pub(super) fn update_progressed(&mut self, machine: Machine, progress: Progress, done: bool) {
        self.updates_mut(machine).installing = !done || progress.stage == "restarting";
        if let Some(error) = &progress.error {
            self.toast_error(error.clone());
        }
        self.updates_mut(machine).progress = Some(progress);
    }
}
