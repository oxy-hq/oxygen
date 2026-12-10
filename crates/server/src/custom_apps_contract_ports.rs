//! The custom-apps domain's driver ports (`oxy-custom-apps-contracts`), each
//! over its one implementation in `oxy-custom-apps`. The one place they are put
//! together; each caller takes its port as a required value, never through
//! `AppState`, as `notifications_ports` does for notifications.
//!
//! Empty until the ports land (custom-apps contracts PRs 2-5): created first so
//! those PRs each append a constructor rather than meet on a new file.
