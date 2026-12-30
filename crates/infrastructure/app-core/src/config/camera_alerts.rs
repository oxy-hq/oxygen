//! `OXY_CAMERA_ALERTS_SKIP_WORKSPACES`: the workspaces the camera health alerter
//! (`oxy_cameras::service::alerts`) leaves out, as comma-separated workspace UUIDs.
//!
//! Each pass reads a workspace's camera health from its Airhouse tenant, on every
//! serving process, whether or not anyone uses the cameras. A listed workspace gets no
//! such read, and no camera alert, until it is taken off the list.
//!
//! Lenient: an entry that is not a UUID is skipped with a warning, so a typo leaves
//! alerts on rather than turning any off.

use uuid::Uuid;

const VAR: &str = "OXY_CAMERA_ALERTS_SKIP_WORKSPACES";

pub fn parse(var: &dyn Fn(&str) -> Option<String>) -> Vec<Uuid> {
    super::comma_list_var(var, VAR)
        .iter()
        .filter_map(|entry| match Uuid::parse_str(entry) {
            Ok(id) => Some(id),
            Err(_) => {
                tracing::warn!(
                    entry,
                    "{VAR}: skipping an entry that is not a workspace UUID"
                );
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "0f8e2b9c-3a51-4d6e-9c1f-2b7a4e5d6c01";
    const B: &str = "7c2d1e4f-5a6b-4c3d-8e9f-0a1b2c3d4e02";

    fn parsed(value: Option<&str>) -> Vec<Uuid> {
        parse(&|name| (name == VAR).then(|| value.map(str::to_owned)).flatten())
    }

    #[test]
    fn unset_or_blank_skips_no_workspace() {
        assert!(parsed(None).is_empty());
        assert!(parsed(Some(" , ")).is_empty());
    }

    #[test]
    fn the_uuids_are_kept_and_junk_is_dropped() {
        assert_eq!(
            parsed(Some(&format!(" {A}, poke-house ,{B},"))),
            vec![Uuid::parse_str(A).unwrap(), Uuid::parse_str(B).unwrap()]
        );
    }
}
