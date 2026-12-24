//! What a network change does to the active HTTP download. Going offline
//! marks it reconnecting and starts a 15 s grace window; still offline (and
//! still reconnecting) after it, the download pauses with its partial file
//! kept. Coming back (or a switch to another network) aborts the stalled
//! attempt and resumes at once, at most every 2 s. The app's network watcher
//! calls it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Manager, Transfer};
use crate::layout;

const NO_INTERNET_GRACE: Duration = Duration::from_millis(15_000);
const RECONNECT_DEBOUNCE: Duration = Duration::from_millis(2_000);

/// The online flag, the grace window and the last reconnect.
pub(crate) struct NetworkState {
    online: bool,
    /// The running grace window's number (a cleared one is stale).
    grace: Option<u64>,
    next_grace: u64,
    last_reconnect: Option<Instant>,
    /// The download stopped for lack of a network: it goes on with it.
    stopped: Option<String>,
}

impl Default for NetworkState {
    fn default() -> Self {
        NetworkState {
            online: true,
            grace: None,
            next_grace: 0,
            last_reconnect: None,
            stopped: None,
        }
    }
}

/// What a change asks of the active download.
#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    /// Mark it reconnecting, and the grace window `n` to start
    Offline(Option<u64>),
    /// Reconnect the active download
    Reconnect,
}

impl NetworkState {
    fn clear_grace(&mut self) {
        self.grace = None;
    }

    fn on_change(&mut self, online: bool, active: bool, now: Instant) -> Step {
        if !active {
            self.online = online;
            self.clear_grace();
            return Step::Nothing;
        }
        if !online {
            if self.online {
                log::info!(
                    "[DownloadOrchestrator] Connection lost during download; waiting for it to come back"
                );
            }
            self.online = false;
            if self.grace.is_some() {
                return Step::Offline(None);
            }
            self.next_grace += 1;
            self.grace = Some(self.next_grace);
            return Step::Offline(Some(self.next_grace));
        }
        self.online = true;
        self.clear_grace();
        if self
            .last_reconnect
            .is_some_and(|at| now.duration_since(at) < RECONNECT_DEBOUNCE)
        {
            return Step::Nothing;
        }
        self.last_reconnect = Some(now);
        Step::Reconnect
    }

    /// The stopped download, once the network is back and nothing else runs.
    fn take_stopped(&mut self, online: bool, active: bool) -> Option<String> {
        if active {
            self.stopped = None;
        }
        if !online {
            return None;
        }
        self.stopped.take()
    }

    /// The grace window `n` ran out: true when the download should stop.
    fn on_grace_end(&mut self, n: u64, reconnecting: bool) -> bool {
        if self.grace != Some(n) {
            return false;
        }
        self.grace = None;
        if self.online {
            return false;
        }
        if !reconnecting {
            self.online = true;
            return false;
        }
        true
    }
}

impl Transfer {
    fn set_reconnecting(&self, value: bool) {
        match self {
            Transfer::Http(d) => d.set_reconnecting(value),
            Transfer::TorBox(d) => d.set_reconnecting(value),
        }
    }

    fn reconnect(&self) {
        match self {
            Transfer::Http(d) => d.reconnect(),
            Transfer::TorBox(d) => d.reconnect(),
        }
    }
}

impl Manager {
    fn network(&self) -> std::sync::MutexGuard<'_, NetworkState> {
        self.network.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The running transfer (an HTTP or TorBox download past its preparation).
    fn active_transfer(&self) -> Option<Transfer> {
        let core = self.core();
        core.downloading_id.as_ref()?;
        core.http.clone()
    }

    pub fn on_network_status_changed(self: &Arc<Self>, online: bool) {
        let transfer = self.active_transfer();
        let (step, stopped) = {
            let mut network = self.network();
            let step = network.on_change(online, transfer.is_some(), Instant::now());
            (step, network.take_stopped(online, transfer.is_some()))
        };
        if let Some(id) = stopped {
            self.go_on(id);
        }
        match (step, transfer) {
            (Step::Offline(grace), Some(transfer)) => {
                transfer.set_reconnecting(true);
                if let Some(n) = grace {
                    let this = self.clone();
                    let _ = std::thread::Builder::new()
                        .name("download-offline-grace".into())
                        .spawn(move || {
                            std::thread::sleep(NO_INTERNET_GRACE);
                            this.end_grace(n);
                        });
                }
            }
            (Step::Reconnect, Some(transfer)) => {
                log::info!(
                    "[DownloadOrchestrator] Connection available; resuming the active download"
                );
                transfer.reconnect();
            }
            _ => {}
        }
    }

    /// The grace window's timeout: the download stops for lack of a network
    /// while it still waits for one.
    fn end_grace(self: &Arc<Self>, n: u64) {
        let reconnecting = self
            .active_transfer()
            .and_then(|t| t.status())
            .is_some_and(|s| s.is_reconnecting);
        if !self.network().on_grace_end(n, reconnecting) {
            return;
        }
        let Some(id) = self.active_download_id() else {
            return;
        };
        let Some(download) = layout::get(&self.db, &id) else {
            return;
        };
        log::info!(
            "[DownloadOrchestrator] No connection after the grace window; pausing the download"
        );
        self.pause_download(download, "paused", false);
        self.stopped_for_network(&id);
        self.emit(super::Event::Updated);
    }

    /// Remembers a download the network stopped, for when it is back.
    pub(crate) fn stopped_for_network(&self, id: &str) {
        self.network().stopped = Some(id.to_string());
    }

    /// The user paused or removed it: it stays that way.
    pub(crate) fn forget_stopped(&self, id: &str) {
        let mut network = self.network();
        if network.stopped.as_deref() == Some(id) {
            network.stopped = None;
        }
    }

    /// Resumes what the network had stopped.
    fn go_on(self: &Arc<Self>, id: String) {
        let paused = layout::get(&self.db, &id).is_some_and(|d| layout::status(&d) == "paused");
        let Some((shop, object_id)) = id.split_once(':').filter(|_| paused) else {
            return;
        };
        let (this, shop, object_id) = (self.clone(), shop.to_string(), object_id.to_string());
        let _ = std::thread::Builder::new()
            .name("download-back-online".into())
            .spawn(move || {
                log::info!(
                    "[DownloadOrchestrator] Connection available; resuming {shop}:{object_id}"
                );
                if this.held_for_game() {
                    this.resume(&shop, &object_id, "queue", Some(0));
                } else {
                    this.resume(&shop, &object_id, "queueIfActive", None);
                }
                this.emit(super::Event::Updated);
            });
    }

    /// Whether the network is online.
    pub(crate) fn is_online(&self) -> bool {
        self.network().online
    }

    /// Clears the grace window (quitting).
    pub(crate) fn clear_reconnect_grace(&self) {
        self.network().clear_grace();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_the_network_stopped_goes_on_with_it() {
        let mut network = NetworkState::default();
        let now = Instant::now();
        assert_eq!(network.on_change(false, true, now), Step::Offline(Some(1)));
        assert!(network.on_grace_end(1, true));
        network.stopped = Some("steam:1".into());
        assert_eq!(network.take_stopped(false, false), None);
        assert_eq!(
            network.take_stopped(true, false).as_deref(),
            Some("steam:1")
        );
        assert_eq!(network.take_stopped(true, false), None);
    }

    #[test]
    fn a_short_drop_reconnects_in_place() {
        let mut network = NetworkState::default();
        let now = Instant::now();
        network.on_change(false, true, now);
        assert_eq!(network.on_change(true, true, now), Step::Reconnect);
        assert!(!network.on_grace_end(1, true));
    }
}
