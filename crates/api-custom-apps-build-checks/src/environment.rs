//! Where an attempt of a build's checks runs ([`CheckEnvironment`], the
//! vocabulary in `oxy-custom-apps`), and how a request that names one is
//! answered here: [`Named::named`], whose refusal is this surface's `400
//! invalid_environment`.

pub use oxy_custom_apps::build_checks::environment::*;

use super::error::ChecksError;

/// The environment a request names, answered as the routes answer it.
pub trait Named: Sized {
    /// The environment a request names; staging when it names none. `400
    /// invalid_environment` for any other name (a sandbox's included).
    fn named(raw: Option<&str>) -> Result<Self, ChecksError>;
}

impl Named for CheckEnvironment {
    fn named(raw: Option<&str>) -> Result<Self, ChecksError> {
        match raw.map(str::trim) {
            None | Some("") | Some("staging") => Ok(Self::Staging),
            Some("production") => Ok(Self::Production),
            Some(other) => Err(ChecksError::bad_request(
                "invalid_environment",
                format!(
                    "`{}` is not an environment a build's checks run in: `staging` or `production`",
                    super::kind::cap(other, 40)
                ),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_names_none_reads_staging_and_a_sandbox_is_refused() {
        for staging in [None, Some(""), Some("staging"), Some(" staging ")] {
            assert_eq!(
                CheckEnvironment::named(staging).unwrap(),
                CheckEnvironment::Staging,
                "{staging:?}"
            );
        }
        assert_eq!(
            CheckEnvironment::named(Some("production")).unwrap(),
            CheckEnvironment::Production
        );
        for refused in ["dev-a1", "prod", "Production", "preview"] {
            let e = CheckEnvironment::named(Some(refused)).unwrap_err();
            assert_eq!(e.code(), Some("invalid_environment"), "{refused}");
        }
    }
}
