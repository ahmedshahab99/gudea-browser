//! Downloads-tab model entry and notification data (no UI).
//!
//! **Status: Implemented and tested.**
//!
//! This module is pure bookkeeping: it models the *Downloads* tab's state
//! (filter, sort order, notification feed) without rendering anything and
//! without performing downloads. Notification entries reference download ids
//! as plain `u64`s, so this crate does not depend on `gudea-downloads`. The
//! phase used by filter matching is `gudea_storage::DownloadPhase`, which this
//! crate already depends on.
//!
//! No wall-clock is read here: every notification carries a caller-injected
//! `timestamp_ms`.

use gudea_storage::DownloadPhase;

/// Maximum number of retained notifications (oldest dropped beyond this).
pub const MAX_NOTIFICATIONS: usize = 100;

/// Which downloads the tab is showing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DownloadsFilter {
    /// Every download.
    All,
    /// Currently transferring.
    Active,
    /// Waiting for a slot.
    Queued,
    /// Paused.
    Paused,
    /// Finished successfully.
    Completed,
    /// Failed.
    Failed,
    /// Canceled.
    Canceled,
}

impl DownloadsFilter {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            DownloadsFilter::All => "all",
            DownloadsFilter::Active => "active",
            DownloadsFilter::Queued => "queued",
            DownloadsFilter::Paused => "paused",
            DownloadsFilter::Completed => "completed",
            DownloadsFilter::Failed => "failed",
            DownloadsFilter::Canceled => "canceled",
        }
    }

    /// Whether a download in `phase` belongs in this filter.
    pub fn matches(self, phase: DownloadPhase) -> bool {
        match self {
            DownloadsFilter::All => true,
            DownloadsFilter::Active => phase == DownloadPhase::Active,
            DownloadsFilter::Queued => phase == DownloadPhase::Queued,
            DownloadsFilter::Paused => phase == DownloadPhase::Paused,
            DownloadsFilter::Completed => phase == DownloadPhase::Completed,
            DownloadsFilter::Failed => phase == DownloadPhase::Failed,
            DownloadsFilter::Canceled => phase == DownloadPhase::Canceled,
        }
    }
}

/// Ordering of the downloads list (model data; sorting itself is the UI's job).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DownloadsSort {
    /// Newest first.
    Newest,
    /// Oldest first.
    Oldest,
    /// By target filename.
    Name,
    /// By byte size.
    Size,
}

impl DownloadsSort {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            DownloadsSort::Newest => "newest",
            DownloadsSort::Oldest => "oldest",
            DownloadsSort::Name => "name",
            DownloadsSort::Size => "size",
        }
    }
}

/// The kind of change a notification reports.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NotificationKind {
    /// Download accepted/started.
    Started,
    /// Progress was reported.
    Progress,
    /// Download paused.
    Paused,
    /// Download resumed.
    Resumed,
    /// Download completed.
    Completed,
    /// Download failed.
    Failed,
    /// Download canceled.
    Canceled,
}

impl NotificationKind {
    /// Short lowercase name, for logs and UI.
    pub fn as_str(self) -> &'static str {
        match self {
            NotificationKind::Started => "started",
            NotificationKind::Progress => "progress",
            NotificationKind::Paused => "paused",
            NotificationKind::Resumed => "resumed",
            NotificationKind::Completed => "completed",
            NotificationKind::Failed => "failed",
            NotificationKind::Canceled => "canceled",
        }
    }
}

/// One notification entry in the downloads feed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DownloadNotification {
    /// Notification id (monotonic, never reused within a tab).
    pub id: u64,
    /// Download this notification refers to.
    pub download_id: u64,
    /// What happened.
    pub kind: NotificationKind,
    /// Human-readable summary.
    pub message: String,
    /// Caller-injected timestamp (Unix-epoch milliseconds).
    pub timestamp_ms: u64,
    /// Whether the user has acknowledged it.
    pub read: bool,
}

/// The Downloads tab model entry: configuration plus a notification feed.
///
/// There is no widget, no rendering and no download execution here — this is
/// the state an embedder would bind to a downloads panel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DownloadsTab {
    /// Display label (UI decides whether to show it).
    pub label: String,
    /// Active filter.
    pub filter: DownloadsFilter,
    /// Active sort order.
    pub sort: DownloadsSort,
    notifications: Vec<DownloadNotification>,
    next_notification_id: u64,
}

impl Default for DownloadsTab {
    fn default() -> Self {
        DownloadsTab::new()
    }
}

impl DownloadsTab {
    /// A tab labelled `"Downloads"`, with `All`/`Newest` defaults.
    pub fn new() -> Self {
        DownloadsTab {
            label: "Downloads".to_string(),
            filter: DownloadsFilter::All,
            sort: DownloadsSort::Newest,
            notifications: Vec::new(),
            next_notification_id: 1,
        }
    }

    /// Set the display label.
    pub fn set_label(&mut self, label: &str) {
        self.label = label.to_string();
    }

    /// Set the active filter.
    pub fn set_filter(&mut self, filter: DownloadsFilter) {
        self.filter = filter;
    }

    /// Set the active sort order.
    pub fn set_sort(&mut self, sort: DownloadsSort) {
        self.sort = sort;
    }

    /// Append a notification and return its id. The oldest notification is
    /// dropped when the feed exceeds [`MAX_NOTIFICATIONS`].
    pub fn notify(
        &mut self,
        download_id: u64,
        kind: NotificationKind,
        message: &str,
        timestamp_ms: u64,
    ) -> u64 {
        let id = self.next_notification_id;
        self.next_notification_id = self.next_notification_id.saturating_add(1);
        self.notifications.push(DownloadNotification {
            id,
            download_id,
            kind,
            message: message.to_string(),
            timestamp_ms,
            read: false,
        });
        while self.notifications.len() > MAX_NOTIFICATIONS {
            self.notifications.remove(0);
        }
        id
    }

    /// All notifications in insertion order (oldest first).
    pub fn notifications(&self) -> &[DownloadNotification] {
        &self.notifications
    }

    /// Notifications for a single download, in insertion order.
    pub fn notifications_for(&self, download_id: u64) -> Vec<&DownloadNotification> {
        self.notifications
            .iter()
            .filter(|n| n.download_id == download_id)
            .collect()
    }

    /// Number of unread notifications.
    pub fn unread_count(&self) -> usize {
        self.notifications.iter().filter(|n| !n.read).count()
    }

    /// Mark a notification read; `true` when the id existed.
    pub fn mark_read(&mut self, id: u64) -> bool {
        match self.notifications.iter_mut().find(|n| n.id == id) {
            Some(n) => {
                n.read = true;
                true
            }
            None => false,
        }
    }

    /// Mark every notification read.
    pub fn mark_all_read(&mut self) {
        for n in &mut self.notifications {
            n.read = true;
        }
    }

    /// Clear the notification feed. Notification ids are never reused.
    pub fn clear_notifications(&mut self) {
        self.notifications.clear();
    }

    /// Number of retained notifications.
    pub fn notification_count(&self) -> usize {
        self.notifications.len()
    }

    /// Whether this tab's filter would include `phase`.
    pub fn shows(&self, phase: DownloadPhase) -> bool {
        self.filter.matches(phase)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_all_and_newest() {
        let tab = DownloadsTab::new();
        assert_eq!(tab.label, "Downloads");
        assert_eq!(tab.filter, DownloadsFilter::All);
        assert_eq!(tab.sort, DownloadsSort::Newest);
        assert_eq!(tab.notification_count(), 0);
    }

    #[test]
    fn filter_matches_phases() {
        assert!(DownloadsFilter::All.matches(DownloadPhase::Paused));
        assert!(DownloadsFilter::Active.matches(DownloadPhase::Active));
        assert!(!DownloadsFilter::Active.matches(DownloadPhase::Queued));
        assert!(DownloadsFilter::Canceled.matches(DownloadPhase::Canceled));
    }

    #[test]
    fn notify_tracks_unread_and_ids() {
        let mut tab = DownloadsTab::new();
        let a = tab.notify(7, NotificationKind::Started, "began", 100);
        let b = tab.notify(7, NotificationKind::Progress, "half", 200);
        assert_eq!((a, b), (1, 2));
        assert_eq!(tab.unread_count(), 2);
        assert!(tab.mark_read(a));
        assert_eq!(tab.unread_count(), 1);
        assert!(!tab.mark_read(999));
    }

    #[test]
    fn feed_is_bounded() {
        let mut tab = DownloadsTab::new();
        for i in 0..(MAX_NOTIFICATIONS + 5) {
            tab.notify(i as u64, NotificationKind::Progress, "x", i as u64);
        }
        assert_eq!(tab.notification_count(), MAX_NOTIFICATIONS);
        assert_eq!(tab.notifications()[0].download_id, 5);
    }

    #[test]
    fn clear_keeps_id_counter_monotonic() {
        let mut tab = DownloadsTab::new();
        let first = tab.notify(1, NotificationKind::Started, "a", 1);
        tab.clear_notifications();
        let second = tab.notify(1, NotificationKind::Started, "b", 2);
        assert_eq!(second, first + 1);
    }
}
