//! The fleet-claim key the asset lifecycle check runs once per
//! ([`super::retention::spawn_lifecycle_verify`]).

/// One build's key: the version, plus the commit CI stamped into the binary
/// (`oxy_server::BUILD_COMMIT`), or `unknown` for a local build, which has
/// none. The version alone repeats across dev images built from one release.
pub(crate) fn lifecycle_build_key(version: &str, build_commit: &str) -> String {
    let commit = Some(build_commit)
        .filter(|c| !c.is_empty())
        .unwrap_or("unknown");
    format!("{version}+{commit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_names_the_commit_ci_stamped() {
        assert_eq!(
            lifecycle_build_key("0.5.160", "1bcefe3fb22711b41a378e31338e7352120f61f5"),
            "0.5.160+1bcefe3fb22711b41a378e31338e7352120f61f5"
        );
    }

    #[test]
    fn a_local_build_without_a_commit_keys_on_unknown() {
        assert_eq!(lifecycle_build_key("0.5.160", ""), "0.5.160+unknown");
    }
}
