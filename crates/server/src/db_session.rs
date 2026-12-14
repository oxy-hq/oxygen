//! Names this process's Postgres sessions on the control-plane database
//! (`application_name`), so `pg_stat_activity` says which role holds a lock, a
//! connection slot or a long transaction.
//!
//! `main` calls [`install`] once, before the CLI dispatches, so every command
//! that can reach `oxy_platform::db::establish_connection` connects under the
//! name. That is the reason it is here and not in a command: there are a dozen
//! connect sites and one `main`. The mechanism is
//! `oxy_platform::db::configure_application_name`'s; this module only decides
//! the name. The session *timeouts* are installed separately, by the commands
//! that boot the server (`crate::boot_config`).

/// The `application_name` a process running `command` in fleet `role` gives.
///
/// A server command takes its fleet role's service name, the same one its
/// telemetry carries, so a session in `pg_stat_activity` and a span in the
/// trace store are attributed alike. A decision run is its own process with
/// its own memory limit, so it says so. Everything else is a one-shot CLI
/// command: `oxy-cli`. Migration sessions are `oxy-migrate` whichever command
/// opens them, and a `LISTEN` connection adds `-listen` to its process's name.
pub fn application_name(command: Option<&str>, role: Option<&str>) -> String {
    match command {
        Some("decision-run") => "oxy-decision-run".to_string(),
        Some(_) => oxy_telemetry::resource::service_name_for_role(role),
        None => "oxy-cli".to_string(),
    }
}

/// Name this process's sessions.
pub fn install(command: Option<&str>, role: Option<&str>) {
    let name = application_name(command, role);
    if !oxy_platform::db::configure_application_name(&name) {
        tracing::debug!("the database session name was already set; keeping the first");
    }
}

#[cfg(test)]
mod tests {
    use super::application_name;

    #[test]
    fn a_server_command_is_named_for_its_fleet_role() {
        assert_eq!(application_name(Some("serve"), Some("serve")), "oxy-serve");
        assert_eq!(
            application_name(Some("worker"), Some("worker")),
            "oxy-worker"
        );
        assert_eq!(application_name(Some("serve"), Some("ide")), "oxy-ide");
        // One process doing everything is the product, not a tier of it.
        assert_eq!(application_name(Some("start"), Some("all")), "oxy");
    }

    #[test]
    fn a_decision_run_and_a_cli_command_say_what_they_are() {
        assert_eq!(
            application_name(Some("decision-run"), Some("worker")),
            "oxy-decision-run"
        );
        // `oxy migrate` in a pod that carries OXY_ROLE is still not that role.
        assert_eq!(application_name(None, Some("serve")), "oxy-cli");
        assert_eq!(application_name(None, None), "oxy-cli");
    }
}
