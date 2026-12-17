//! Every host a source config makes the server connect to, per kind: the
//! extraction half of [`crate::egress`].
//!
//! A child of `source_factory` so each arm reads the config through the same
//! `Params` struct the factory builds from: the host checked is the host the
//! connector is built with. One arm per kind the factory wires, and a kind
//! with no customer-chosen host says so with an empty list, explicitly. A kind
//! with no arm here is refused at admission, and `every_factory_kind_has_an_
//! egress_decision` fails when the factory gains one this file does not name.
//!
//! What is *not* a target: a vendor host compiled into the engine (Amazon's,
//! Intuit's token endpoint, Google's Sheets API), an object-store bucket (the
//! endpoint is the provider's; whether the server may read it with its own
//! credentials is [`crate::ambient_read`]'s question), and a local path.

use airway::connector::auth::AuthConfig;
use airway::connector::sftp::SftpLocation;
use airway::connector::sources::besttime::BestTimeConfig;
use airway::connector::sources::http_file::HttpFileConfig;
use airway::connector::sources::netsuite;
use airway::connector::sources::overpass::OverpassConfig;
use airway::connector::sources::overture::OvertureConfig;
use airway::connector::sources::rest_api::RestApiConfig;
use airway::connector::sources::weather::WeatherConfig;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{
    ClickHouseParams, FilesystemParams, GoogleSheetsParams, NetSuiteParams, PostgresCdcParams,
    QuickBooksParams, SqlBackendLabel, SqlDatabaseParams, ToastParams, clickhouse_conn,
};
use crate::config::SourceConfig;
use crate::egress::{Endpoint, Target};

/// Every kind this file has decided, in the order the factory dispatches them.
#[cfg(test)]
pub(crate) const DECIDED_KINDS: &[&str] = &[
    "quickbooks",
    "rest_api",
    "filesystem",
    "sql_database",
    "clickhouse",
    "postgres_cdc",
    "toast",
    "weather",
    "besttime",
    "overture",
    "http_file",
    "google_sheets",
    "overpass",
    "netsuite",
    "sp_api",
    "amazon_ads",
    "ubereats",
];

type Targets = Result<Vec<Target>, String>;

/// The hosts `source` names. An error refuses the source: a config the
/// factory would refuse anyway, a URL that cannot be read for its host, or a
/// kind with no decision here.
pub(crate) fn source_targets(source: &SourceConfig) -> Targets {
    let raw = &source.config;
    let kind = source.kind.as_str();
    let mut targets = match base_url_override(kind, raw) {
        Some(base_url) => optional_url("base_url", base_url?),
        None => connection_targets(kind, raw),
    }?;
    targets.dedup_by(|a, b| a.endpoint == b.endpoint && a.port == b.port);
    Ok(targets)
}

/// The kinds whose only customer-chosen host is an optional `base_url` over a
/// vendor default; `None` for every other kind.
fn base_url_override(kind: &str, raw: &Value) -> Option<Result<Option<String>, String>> {
    Some(match kind {
        "toast" => params::<ToastParams>(kind, raw).map(|p| p.base_url),
        "quickbooks" => params::<QuickBooksParams>(kind, raw).map(|p| p.base_url),
        "besttime" => params::<BestTimeConfig>(kind, raw).map(|p| p.base_url),
        "overpass" => params::<OverpassConfig>(kind, raw).map(|p| p.base_url),
        _ => return None,
    })
}

fn connection_targets(kind: &str, raw: &Value) -> Targets {
    match kind {
        "rest_api" => rest_api(raw),
        "http_file" => {
            params::<HttpFileConfig>(kind, raw).and_then(|c| Ok(vec![Target::url("url", &c.url)?]))
        }
        "weather" => weather(raw),
        "overture" => overture(raw),
        "netsuite" => netsuite_hosts(raw),
        "google_sheets" => google_sheets(raw),
        "clickhouse" => clickhouse(raw),
        "sql_database" => sql_database(raw),
        "postgres_cdc" => postgres_dsn(&params::<PostgresCdcParams>(kind, raw)?.connection_string),
        "filesystem" => filesystem(raw),
        // Fixed vendor hosts: SP-API's North America endpoint, Amazon Ads'
        // (the factory refuses every region but NA), and the report downloads
        // the engine pins to Amazon's S3 hosts.
        "sp_api" | "amazon_ads" => Ok(Vec::new()),
        // A landing zone or report path: read, not dialled (`ambient_read`).
        "ubereats" => Ok(Vec::new()),
        other => Err(format!(
            "no egress decision for source kind `{other}`: name the hosts it connects to in \
             agentic_airway::source_factory::egress_targets before it can run"
        )),
    }
}

fn params<T: DeserializeOwned>(kind: &str, raw: &Value) -> Result<T, String> {
    serde_json::from_value(raw.clone()).map_err(|e| format!("invalid {kind} config: {e}"))
}

fn optional_url(field: &str, url: Option<String>) -> Targets {
    url.map(|u| Target::url(field, &u)).into_iter().collect()
}

/// The engine joins a path onto `base_url` unless the path is itself an
/// absolute `http(s)://` URL (`ApiClient::url`), in which case the path wins.
fn absolute(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}

fn rest_api(raw: &Value) -> Targets {
    let config: RestApiConfig = params("rest_api", raw)?;
    let mut targets = Vec::new();
    // Empty only when every endpoint is absolute; a relative one would then
    // fail to parse in the engine before it connects.
    if !config.base_url.trim().is_empty() {
        targets.push(Target::url("base_url", &config.base_url)?);
    }
    for (i, endpoint) in config.endpoints.iter().enumerate() {
        if absolute(&endpoint.path) {
            targets.push(Target::url(format!("endpoints[{i}].path"), &endpoint.path)?);
        }
    }
    if let AuthConfig::OAuth2ClientCredentials { token_url, .. } = &config.auth {
        targets.push(Target::url("auth.token_url", token_url)?);
    }
    Ok(targets)
}

fn weather(raw: &Value) -> Targets {
    let config: WeatherConfig = params("weather", raw)?;
    let mut targets = optional_url("base_url", config.base_url)?;
    targets.extend(optional_url("archive_url", config.archive_url)?);
    Ok(targets)
}

/// DuckDB reads `base_url` through `httpfs`; `s3://` is the provider's
/// endpoint. Under oxy's egress policy the engine reads only `s3://` (see
/// below), so that is all this admits, and it names no host.
///
/// Airway 0.1.72 formatted `base_url` and `release` into
/// `read_parquet('{base}/{release}/…')` unescaped, so a quote in either would
/// end the string and run SQL in the source's DuckDB. airway-internal#278
/// quotes the glob and validates both; the shapes are kept here too, so the
/// refusal names the field at admission: an Overture release
/// (`2026-05-21.0`), and an `s3://` URL with no `'`, `\` or control
/// character. That also keeps a local path, which DuckDB would read off the
/// pod, out of `base_url`.
fn overture(raw: &Value) -> Targets {
    let config: OvertureConfig = params("overture", raw)?;
    if !is_overture_release(&config.release) {
        return Err(
            "`release` must be an Overture release such as `2026-05-21.0`: the \
                    engine splices it into SQL"
                .into(),
        );
    }
    let Some(base) = config.base_url else {
        return Ok(Vec::new());
    };
    if base
        .chars()
        .any(|c| matches!(c, '\'' | '\\') || c.is_control())
    {
        return Err(
            "`base_url` may not contain `'`, `\\` or control characters: the \
                    engine splices it into SQL"
                .into(),
        );
    }
    if base.starts_with("s3://") {
        return Ok(Vec::new());
    }
    // The engine reads `https://` too, but not under the egress policy oxy
    // installs (`deployment_config::deployment_global`): DuckDB's `httpfs`
    // resolves and follows redirects where the policy cannot see, so the
    // engine refuses any other scheme at extract. Refused here, it fails at
    // admission with the field named rather than mid-run.
    Err(
        "`base_url` must be an `s3://` URL: an `https://` mirror is read through DuckDB's \
         httpfs, which the engine's egress policy cannot check"
            .into(),
    )
}

/// `YYYY-MM-DD.N`, the shape of every Overture release name.
fn is_overture_release(release: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some((date, n)) = release.split_once('.') else {
        return false;
    };
    let parts: Vec<&str> = date.split('-').collect();
    matches!(parts.as_slice(), [y, m, d] if y.len() == 4 && m.len() == 2 && d.len() == 2
        && digits(y) && digits(m) && digits(d))
        && digits(n)
}

/// The host is built from `account_id` (`<account>.suitetalk.api.netsuite.com`),
/// so an id carrying `/` or `#` could end the authority early: check the URLs
/// the engine builds, not the id.
fn netsuite_hosts(raw: &Value) -> Targets {
    let account = params::<NetSuiteParams>("netsuite", raw)?.account_id;
    [
        netsuite::token_url(&account),
        netsuite::suiteql_url(&account),
        netsuite::metadata_catalog_url(&account),
    ]
    .iter()
    .map(|url| Target::url("account_id", url))
    .collect()
}

/// The engine asks `ApiClient::url("<spreadsheet_id>/values/<range>")`, so an
/// id that is itself an absolute URL replaces Google's host.
fn google_sheets(raw: &Value) -> Targets {
    let id = params::<GoogleSheetsParams>("google_sheets", raw)?.spreadsheet_id;
    if absolute(&id) {
        return Ok(vec![Target::url(
            "spreadsheet_id",
            &format!("{id}/values/A1"),
        )?]);
    }
    Ok(Vec::new())
}

/// The engine dials `{scheme}://{host}:{port}`, so the host is read from that
/// URL: a `host` carrying `/` or `#` cannot hide where it leads.
fn clickhouse(raw: &Value) -> Targets {
    let conn = clickhouse_conn(&params::<ClickHouseParams>("clickhouse", raw)?);
    let scheme = if conn.secure { "https" } else { "http" };
    let url = format!("{scheme}://{}:{}", conn.host, conn.port);
    Ok(vec![Target::url("host", &url)?])
}

fn sql_database(raw: &Value) -> Targets {
    let params: SqlDatabaseParams = params("sql_database", raw)?;
    match params.backend {
        SqlBackendLabel::Postgres => postgres_dsn(&params.connection_string),
        // The pinned engine has no driver for these and fails before it
        // connects; checked anyway, so an engine bump that adds one is
        // covered. A DSN that is not a URL cannot be read for its host.
        SqlBackendLabel::Mysql | SqlBackendLabel::Mssql | SqlBackendLabel::Oracle => {
            Ok(vec![Target::url(
                "connection_string",
                &params.connection_string,
            )?])
        }
        // A file path, and `custom` connects nothing: the caller runs the SQL.
        SqlBackendLabel::Sqlite | SqlBackendLabel::Custom => Ok(Vec::new()),
    }
}

/// Every host and `hostaddr` a Postgres DSN names, read by `tokio-postgres`'s
/// own parser (the engine's), so the URL form, the `key=value` form, several
/// hosts, and `?host=` overrides all read as they connect.
fn postgres_dsn(dsn: &str) -> Targets {
    let field = "connection_string";
    let config: tokio_postgres::Config = dsn
        .parse()
        .map_err(|_| format!("`{field}` is not a Postgres connection string"))?;
    let ports = config.get_ports();
    let port_of = |i: usize| match ports {
        [] => Some(5432),
        [one] => Some(*one),
        many => many.get(i).copied(),
    };
    let mut targets = Vec::new();
    for (i, host) in config.get_hosts().iter().enumerate() {
        targets.push(match host {
            tokio_postgres::config::Host::Tcp(name) => Target::host(field, name, port_of(i)),
            #[cfg(unix)]
            tokio_postgres::config::Host::Unix(_) => Target {
                field: field.to_string(),
                endpoint: Endpoint::UnixSocket,
                port: None,
            },
        });
    }
    for (i, addr) in config.get_hostaddrs().iter().enumerate() {
        targets.push(Target::ip(field, *addr, port_of(i)));
    }
    Ok(targets)
}

/// Only `sftp://` connects; a local path or an object-store URL is a read
/// (`ambient_read`). Parsed by the engine's own `SftpLocation`.
fn filesystem(raw: &Value) -> Targets {
    let base_path = params::<FilesystemParams>("filesystem", raw)?.base_path;
    if !SftpLocation::is_sftp_url(&base_path) {
        return Ok(Vec::new());
    }
    let location = SftpLocation::parse(&base_path)
        .map_err(|_| "`base_path` is not an sftp:// URL naming a host".to_string())?;
    Ok(vec![Target::host(
        "base_path",
        &location.host,
        Some(location.port),
    )])
}

#[cfg(test)]
#[path = "source_factory_egress_tests.rs"]
mod tests;
