//! Which source paths a pipeline may read with the **server's own** credentials.
//!
//! A `filesystem` or `ubereats` source reads its `base_path` with whatever the
//! process can reach: an object-store URL (`s3://`, `gs://`, `az://`, …)
//! authenticates from the ambient environment (`AWS_*` / `GOOGLE_*` /
//! `AZURE_*`, then IRSA / instance metadata), and a local path reads the pod's
//! own filesystem. Neither carries a login of the pipeline's. A pipeline is
//! workspace-authored YAML, so trusting its `base_path` would let any editor
//! name another tenant's upload zone (`s3://<zone>/<other workspace>/…`), a
//! platform bucket the pod role reaches (`s3://<cluster>-customer-apps/…`), or
//! `/proc/self/environ`, and have the server copy the bytes into their
//! warehouse: a confused deputy.
//!
//! So such a path is admitted only when it lies under one of:
//!
//! - **this workspace's upload zone**, `<OXY_SOURCE_UPLOAD_ZONE>/<workspace>`
//!   ([`crate::upload_zone::workspace_zone_root`]), derived by the server; or
//! - a prefix the **operator** lists in [`PREFIXES_VAR`] (server configuration,
//!   installed at boot by `oxy-server` through [`install_extra_prefixes`];
//!   never pipeline configuration), for local development's `/data/…` or a
//!   legacy bucket someone vouches for.
//!
//! Nothing configured admits nothing: every ambient path is refused, naming
//! both settings.
//!
//! `sftp://` is not ambient: it logs in with the pipeline's own credential, so
//! it passes here (its egress is a separate question).
//!
//! # Where it is checked
//!
//! [`crate::build_source_connector`] takes an [`AmbientReadScope`] and admits
//! the config before building anything, so a connector that can read exists
//! only after this check. The run's scope is built in the worker
//! (`run_pipeline`), after the executor resolved `base_path_var` into
//! `base_path`, so the value checked is the value read. The offline builds
//! (staff previews, schema checks) skip it through
//! [`crate::placeholder::offline_source_connector`], which hands back an
//! [`crate::placeholder::OfflineSource`] exposing metadata only: it has no
//! `extract`, so an unchecked connector can never read.
//!
//! # Matching
//!
//! Classification mirrors the engine exactly, case-sensitively, because the
//! engine decides how it reads by the same test (`is_object_store_url` in
//! airway's `filesystem` and `ubereats` sources): a path starting with one of
//! [`OBJECT_STORE_SCHEMES`] is an object store, `sftp://` (any case) is SFTP,
//! and anything else is a local path. So `S3://b/k` is a *relative local path*
//! to the engine, and refused here as one.
//!
//! Only `base_path` is checked: `filesystem`'s `pattern` cannot leave it, since
//! the engine's `validate_pattern` refuses a pattern containing `/` (it matches
//! file names only, under the admitted base).
//!
//! Prefixes match whole path segments (`s3://b/ws1` never admits
//! `s3://b/ws10`). Object-store paths are normalised as the URL parser the
//! engine hands them to does: empty and `.` segments drop, `..` pops. A
//! character that parser would reinterpret (`%`, `?`, `#`, `\`, control
//! characters) is refused rather than modelled. A local path must be absolute
//! and contain no `..` at all: the filesystem resolves `..` through symlinks,
//! so a lexical answer would be wrong.

use std::sync::OnceLock;

use serde_json::Value;
use uuid::Uuid;

use crate::config::SourceConfig;
use crate::error::AirwayError;
use crate::upload_zone::{ZONE_VAR, ZoneError};

/// The server setting listing extra prefixes an operator vouches for:
/// comma-separated absolute local paths or object-store URLs. Parsed by
/// `oxy-surface-core`'s `BootConfig` and installed by `oxy-server` at boot.
pub const PREFIXES_VAR: &str = "OXY_AIRWAY_AMBIENT_READ_PREFIXES";

/// Source kinds whose `base_path` the engine reads with ambient credentials.
pub const AMBIENT_PATH_KINDS: &[&str] = &["filesystem", "ubereats"];

/// The schemes the engine reads through `object_store` with ambient
/// credentials: exactly airway's `is_object_store_url` list (0.1.72), matched
/// the same way, case-sensitively.
pub const OBJECT_STORE_SCHEMES: [&str; 8] = [
    "s3://", "s3a://", "gs://", "az://", "adl://", "azure://", "abfs://", "abfss://",
];

/// A path the engine would read with ambient credentials, normalised.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Location {
    ObjectStore {
        /// `s3a` folds into `s3`: both are the S3 backend.
        scheme: &'static str,
        authority: String,
        segments: Vec<String>,
    },
    Local {
        segments: Vec<String>,
    },
}

impl Location {
    /// Whether `other` lies at or below `self`, by whole segments.
    fn contains(&self, other: &Location) -> bool {
        match (self, other) {
            (
                Location::ObjectStore {
                    scheme: s1,
                    authority: a1,
                    segments: p1,
                },
                Location::ObjectStore {
                    scheme: s2,
                    authority: a2,
                    segments: p2,
                },
            ) => s1 == s2 && a1 == a2 && p2.starts_with(p1),
            (Location::Local { segments: p1 }, Location::Local { segments: p2 }) => {
                p2.starts_with(p1)
            }
            _ => false,
        }
    }
}

/// How the engine would read a `base_path`.
enum Classified {
    /// Logs in with the pipeline's own credential: not ambient.
    Sftp,
    Ambient(Location),
}

fn classify(raw: &str) -> Result<Classified, String> {
    if airway::connector::sftp::SftpLocation::is_sftp_url(raw) {
        return Ok(Classified::Sftp);
    }
    if let Some(scheme) = OBJECT_STORE_SCHEMES.iter().find(|s| raw.starts_with(**s)) {
        return object_store(scheme, &raw[scheme.len()..]).map(Classified::Ambient);
    }
    local(raw).map(Classified::Ambient)
}

fn object_store(scheme: &str, rest: &str) -> Result<Location, String> {
    if rest
        .chars()
        .any(|c| c.is_control() || matches!(c, '%' | '?' | '#' | '\\'))
    {
        return Err(
            "an object-store path may not contain `%`, `?`, `#`, `\\` or control \
                    characters, which the URL parser would reinterpret"
                .to_string(),
        );
    }
    // The URL parser strips trailing spaces before it resolves `..`, so
    // `…/ws/.. ` reads `…/`: strip them here too, then resolve the same way.
    let rest = rest.trim_end_matches(' ');
    let mut parts = rest.split('/');
    let authority = parts.next().unwrap_or_default();
    if authority.is_empty() {
        return Err("an object-store path must name a bucket".to_string());
    }
    let mut segments: Vec<String> = Vec::new();
    for part in parts {
        match part {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            p => segments.push(p.to_string()),
        }
    }
    let scheme = match scheme.trim_end_matches("://") {
        "s3a" | "s3" => "s3",
        "gs" => "gs",
        "az" => "az",
        "adl" => "adl",
        "azure" => "azure",
        "abfs" => "abfs",
        _ => "abfss",
    };
    Ok(Location::ObjectStore {
        scheme,
        authority: authority.to_string(),
        segments,
    })
}

fn local(raw: &str) -> Result<Location, String> {
    if !raw.starts_with('/') {
        return Err(
            "a local path must be absolute (a relative one reads from the server's working \
             directory); an object-store URL must use a lowercase scheme"
                .to_string(),
        );
    }
    let mut segments = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                return Err(
                    "a local path may not contain `..`: the filesystem resolves it through \
                     symlinks, so where it leads cannot be known from the text"
                        .to_string(),
                );
            }
            p => segments.push(p.to_string()),
        }
    }
    Ok(Location::Local { segments })
}

/// Parse one operator prefix: an ambient location that names something
/// narrower than a whole filesystem.
fn parse_prefix(raw: &str) -> Result<Location, String> {
    let raw = raw.trim();
    match classify(raw)? {
        Classified::Sftp => {
            Err("an sftp:// prefix means nothing here: sftp logs in with its own credential".into())
        }
        Classified::Ambient(Location::Local { segments }) if segments.is_empty() => {
            Err("`/` would admit the server's whole filesystem".into())
        }
        Classified::Ambient(location) => Ok(location),
    }
}

/// The extra prefixes [`install_extra_prefixes`] stored for this process: as
/// the operator wrote them, and parsed.
static EXTRA: OnceLock<(Vec<String>, Vec<Location>)> = OnceLock::new();

/// Install the operator's [`PREFIXES_VAR`] for this process. Called once at
/// boot by `oxy-server`, on every role, before any run; a process that never
/// calls it admits no extra prefix. The first call wins, and the return says
/// whether this was it. A prefix that cannot be used is an error naming it, so
/// the boot refuses rather than silently admitting less (or more).
pub fn install_extra_prefixes(prefixes: &[String]) -> Result<bool, String> {
    let parsed = prefixes
        .iter()
        .filter(|p| !p.trim().is_empty())
        .map(|p| parse_prefix(p).map_err(|why| format!("{PREFIXES_VAR} entry `{p}`: {why}")))
        .collect::<Result<Vec<_>, _>>()?;
    let raw = prefixes
        .iter()
        .filter(|p| !p.trim().is_empty())
        .cloned()
        .collect();
    Ok(EXTRA.set((raw, parsed)).is_ok())
}

fn installed_extras() -> &'static [Location] {
    EXTRA
        .get()
        .map(|(_, parsed)| parsed.as_slice())
        .unwrap_or(&[])
}

/// The installed prefixes as the operator wrote them, for the `RunSettings`
/// an `oxy airway-runner` is started with (`crate::runner`): the runner has no
/// environment, so the parent hands it the prefixes it installed, and the
/// runner parses them as this process did. Empty when none were installed.
pub fn installed_prefixes() -> Vec<String> {
    EXTRA.get().map(|(raw, _)| raw.clone()).unwrap_or_default()
}

/// What one run may read with ambient credentials. [`Default`] admits nothing.
#[derive(Debug, Clone)]
pub struct AmbientReadScope {
    /// This workspace's upload zone root, or why there is none to admit: the
    /// reason is kept so a refusal says "not set" only when it is not set.
    zone: Result<(String, Location), String>,
    extra: Vec<Location>,
}

impl Default for AmbientReadScope {
    fn default() -> Self {
        Self {
            zone: zone_from(Err(ZoneError::NotConfigured)),
            extra: Vec::new(),
        }
    }
}

/// The zone a scope admits, from what [`crate::upload_zone`] made of the
/// configured value, or why there is none.
///
/// Only [`ZoneError::NotConfigured`] reads as "not set". A value that is set
/// but unusable (`gs://b`, `/`, a bucket the matcher refuses) is named with
/// its own reason, the distinction `upload_zone` keeps between `NotConfigured`
/// and `NotS3Url`: "not set" sends an operator to a manifest where they find
/// it set.
fn zone_from(root: Result<String, ZoneError>) -> Result<(String, Location), String> {
    match root {
        Err(ZoneError::NotConfigured) => Err(format!("none: {ZONE_VAR} is not set")),
        Err(e) => Err(format!("none: {e}")),
        Ok(root) => match parse_prefix(&root) {
            Ok(location) => Ok((root, location)),
            Err(why) => Err(format!(
                "none: {ZONE_VAR} gives the zone root `{root}`, which cannot be used: {why}"
            )),
        },
    }
}

impl AmbientReadScope {
    /// The scope of a run in `workspace_id`: its upload zone, when
    /// `OXY_SOURCE_UPLOAD_ZONE` is set, and the operator's installed prefixes.
    pub fn for_workspace(workspace_id: Uuid) -> Self {
        Self {
            zone: zone_from(crate::upload_zone::workspace_zone_root(workspace_id)),
            extra: installed_extras().to_vec(),
        }
    }

    /// A scope from explicit parts, for a host that has them in hand (and
    /// tests): `zone_root` is a workspace's zone root, `extra` operator
    /// prefixes. Both are validated as [`install_extra_prefixes`] does.
    pub fn from_parts(zone_root: Option<&str>, extra: &[String]) -> Result<Self, String> {
        let zone = match zone_root {
            None => zone_from(Err(ZoneError::NotConfigured)),
            Some(root) => Ok(parse_prefix(root)
                .map(|loc| (root.trim().to_string(), loc))
                .map_err(|why| format!("zone root `{root}`: {why}"))?),
        };
        let extra = extra
            .iter()
            .filter(|p| !p.trim().is_empty())
            .map(|p| parse_prefix(p).map_err(|why| format!("prefix `{p}`: {why}")))
            .collect::<Result<_, _>>()?;
        Ok(Self { zone, extra })
    }

    /// Refuse `source` if it would read a path with the server's credentials
    /// that this scope does not cover. Kinds outside [`AMBIENT_PATH_KINDS`],
    /// and a config with no string `base_path` (the factory refuses that
    /// itself), pass.
    pub fn admit(&self, source: &SourceConfig) -> Result<(), AirwayError> {
        let kind = source.kind.as_str();
        if !AMBIENT_PATH_KINDS.contains(&kind) {
            return Ok(());
        }
        match source.config.get("base_path") {
            Some(Value::String(path)) => self.admit_path(kind, path),
            _ => Ok(()),
        }
    }

    /// [`Self::admit`] for one `base_path` of a source of `kind`.
    pub fn admit_path(&self, kind: &str, path: &str) -> Result<(), AirwayError> {
        let refused = |why: String| {
            AirwayError::Other(format!(
                "airway: `{kind}` source base_path `{path}` refused: {why}"
            ))
        };
        let location = match classify(path).map_err(refused)? {
            // Only the filesystem source speaks sftp; ubereats would read the
            // string as a relative local path.
            Classified::Sftp if kind == "filesystem" => return Ok(()),
            Classified::Sftp => return Err(refused(format!("`{kind}` does not read sftp"))),
            Classified::Ambient(location) => location,
        };
        let in_zone = self
            .zone
            .as_ref()
            .is_ok_and(|(_, zone)| zone.contains(&location));
        if in_zone || self.extra.iter().any(|p| p.contains(&location)) {
            return Ok(());
        }
        let zone = match &self.zone {
            Ok((root, _)) => format!("this workspace's upload zone `{root}`"),
            Err(why) => format!("this workspace's upload zone ({why})"),
        };
        Err(refused(format!(
            "it would be read with the server's own credentials, and it is outside {zone} \
             and every prefix the operator allows in {PREFIXES_VAR}. Omit `base_path` on an \
             uploadable source to read the derived zone, or ask an operator to allow the prefix."
        )))
    }
}

#[cfg(test)]
#[path = "ambient_read_tests.rs"]
mod tests;
