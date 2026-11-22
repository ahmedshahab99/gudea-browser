//! Integration tests for the downloads-tab model entry and notifications.

use gudea_storage::DownloadPhase;
use gudea_tabs::{
    DownloadNotification, DownloadsFilter, DownloadsSort, DownloadsTab, NotificationKind,
    MAX_NOTIFICATIONS,
};

#[test]
fn tab_entry_is_configurable() {
    let mut tab = DownloadsTab::new();
    tab.set_label("Transfers");
    tab.set_filter(DownloadsFilter::Failed);
    tab.set_sort(DownloadsSort::Size);
    assert_eq!(tab.label, "Transfers");
    assert_eq!(tab.filter, DownloadsFilter::Failed);
    assert_eq!(tab.sort, DownloadsSort::Size);
}

#[test]
fn filter_accepts_storage_phases() {
    let tab = DownloadsTab::new();
    assert!(tab.shows(DownloadPhase::Queued));
    let mut only_active = DownloadsTab::new();
    only_active.set_filter(DownloadsFilter::Active);
    assert!(only_active.shows(DownloadPhase::Active));
    assert!(!only_active.shows(DownloadPhase::Completed));
}

#[test]
fn notifications_reference_download_ids_only() {
    let mut tab = DownloadsTab::new();
    tab.notify(42, NotificationKind::Completed, "a.bin done", 9_000);
    tab.notify(7, NotificationKind::Failed, "b.bin failed", 9_100);
    let first: &DownloadNotification = &tab.notifications()[0];
    assert_eq!(first.download_id, 42);
    assert_eq!(first.kind.as_str(), "completed");
    assert_eq!(first.message, "a.bin done");
    assert_eq!(first.timestamp_ms, 9_000);
    assert_eq!(tab.notifications_for(7).len(), 1);
    assert_eq!(tab.notifications_for(7)[0].kind, NotificationKind::Failed);
}

#[test]
fn read_state_lifecycle() {
    let mut tab = DownloadsTab::new();
    let a = tab.notify(1, NotificationKind::Started, "start", 1);
    tab.notify(2, NotificationKind::Progress, "mid", 2);
    assert_eq!(tab.unread_count(), 2);
    assert!(tab.mark_read(a));
    assert_eq!(tab.unread_count(), 1);
    tab.mark_all_read();
    assert_eq!(tab.unread_count(), 0);
    tab.clear_notifications();
    assert_eq!(tab.notification_count(), 0);
}

#[test]
fn feed_is_bounded_and_ids_never_reused() {
    let mut tab = DownloadsTab::new();
    for i in 0..(MAX_NOTIFICATIONS as u64 + 10) {
        tab.notify(i, NotificationKind::Progress, "x", i);
    }
    assert_eq!(tab.notification_count(), MAX_NOTIFICATIONS);
    assert_eq!(tab.notifications()[0].download_id, 10);
    let next = tab.notify(999, NotificationKind::Canceled, "stop", 1);
    assert_eq!(next, MAX_NOTIFICATIONS as u64 + 11);
}
