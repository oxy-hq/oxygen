//! Which hosts a pipeline's source may make the **server** dial.
//!
//! A pipeline is workspace-authored YAML, and most source kinds name the host
//! the worker connects to: a `rest_api` base URL, an `http_file` URL, a
//! Postgres DSN, a ClickHouse host, an `sftp://` base path. The worker sits
//! inside our network, so without a check any workspace editor could point it
//! at the cloud metadata service (`169.254.169.254`), the EKS Pod Identity
//! agent (`169.254.170.23`), a cluster service (`*.svc`), loopback, or an
//! in-VPC database, and read the answer back through their own warehouse.
//!
//! So before any connector is built, every host the source config names
//! ([`crate::source_factory::egress_targets`], one decision per wired kind) is
//! admitted only when:
//!
//! - it is listed **by name** in [`ALLOW_HOSTS_VAR`] (server configuration,
//!   installed at boot by `oxy-server` through [`install_allowed_hosts`];
//!   never pipeline configuration), as `host` or `host:port`; or
//! - it is not a plainly internal name (`localhost`, `*.svc`,
//!   `*.cluster.local`, `*.internal`, … — [`oxy_http::public_only::is_internal_name`]),
//!   is not listed by name only for other ports, and it is, or **resolves**
//!   to, only addresses on the public internet
//!   ([`oxy_http::public_only::is_public_ip`], which folds v4-mapped IPv6), or
//!   inside a range the operator lists in the same setting. An IP literal may
//!   match an address entry with a port (`10.0.0.5:5432`); an address a name
//!   resolves to matches only an entry without one, as in the engine.
//!
//! Unlike `ctx.fetch`'s `is_safe_outbound`, HTTPS is not required: database
//! and SFTP hosts are not HTTP. A name that cannot be resolved is refused, as
//! is a Postgres Unix socket. Nothing listed admits nothing private.
//!
//! # The engine enforces the same list at connect time
//!
//! This check resolves at admission; the engine resolves again when it
//! connects, and follows HTTP redirects with its own clients. So a name that
//! answers a public address now and a private one a second later (DNS
//! rebinding), a `302` to an internal address, and a URL taken from a response
//! (a pagination `next` link, a parent record's value in a child path) are
//! invisible here. The engine closes them: `crate::deployment_config`
//! installs airway's deployment egress policy (`airway::egress`,
//! `GlobalConfig::egress`) in every process that runs a pipeline, public-only,
//! with **this same list** converted entry by entry ([`engine_allow_hosts`]).
//! With it on, the engine:
//!
//! - resolves every client it builds (`ApiClient`, `client_builder`,
//!   `egress::client()`) through a resolver that drops non-public addresses,
//!   so a rebinding name fails at connect;
//! - checks every redirect hop, and every config-derived URL before it sends
//!   (base URLs, pagination next-URLs, the OAuth `token_url`);
//! - pins a Postgres host (`sql_database`, `postgres_cdc`) to one vetted
//!   address with `hostaddr`, and connects SFTP to a vetted address;
//! - downloads an `http_file` through its own client (at most 2 GiB) instead
//!   of DuckDB's `httpfs`, and refuses an `overture` `base_url` that is not
//!   `s3://`, since `httpfs` resolves and redirects on its own.
//!
//! A refusal there is an `airway::AirwayError::Config`, never retried.
//!
//! The two grammars are not the same code, so the conversion is checked: an
//! entry the engine would read differently refuses the boot here, and
//! [`EgressScope::admit`] never admits what the engine would then refuse at
//! connect (a name listed only as `host:port` on another port; a name whose
//! address only a port-qualified address entry covers).
//!
//! # What neither closes
//!
//! - **`sp_api` and `amazon_ads`**: fixed vendor hosts, and presigned report
//!   URLs the vendor hands back, get the engine's resolver and redirect check
//!   but no initial-URL check.
//! - **`filesystem` over `s3://` / `gs://` / `az://`**: `object_store` builds
//!   its own clients, and its endpoint comes from the process environment,
//!   not from source config. (The ambient-read scope governs the path.)
//! - **Behind `HTTPS_PROXY` / `HTTP_PROXY`**: the proxy resolves a proxied
//!   request's target, so the engine's resolver sees only the proxy's name;
//!   the initial-URL and redirect checks still apply. A deployment that
//!   egresses through a proxy relies on the proxy for rebinding.
//! - A name with some public and some private addresses: refused here, but
//!   the engine keeps the public ones and connects, so only admission stops
//!   it.
//!
//! # Where it is checked
//!
//! [`crate::build_source_connector`] takes a [`crate::SourceAccess`], whose
//! [`EgressScope`] admits the config before anything that could connect
//! exists, beside the ambient-read check. The worker builds it in
//! `run_source`, after the executor resolved every `*_var` secret into the
//! config, so the host checked is the host dialled. The offline builds skip
//! it for the same reason they skip ambient reads: an
//! [`crate::placeholder::OfflineSource`] has no `extract`.

use std::net::IpAddr;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use airway::egress::AllowHost;
use async_trait::async_trait;
use oxy_http::public_only::{is_internal_name, is_public_ip};

use crate::config::SourceConfig;
use crate::error::AirwayError;

/// The server setting listing the hosts and ranges a source may reach beyond
/// the public internet: comma-separated `host`, `host:port`, IP addresses and
/// CIDR ranges. Parsed by `oxy-surface-core`'s `BootConfig` and installed by
/// `oxy-server` at boot.
pub const ALLOW_HOSTS_VAR: &str = "OXY_AIRWAY_EGRESS_ALLOW_HOSTS";

/// How long admission waits for one name to resolve before refusing it.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(10);

/// Where a target connects, as the engine will see it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A DNS name, lowercased, without a trailing root dot.
    Name(String),
    /// An IP literal.
    Ip(IpAddr),
    /// A Postgres Unix-socket directory: a socket on the server itself.
    UnixSocket,
}

/// One place a source config makes the server connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The config field it came from, for the refusal (`base_url`,
    /// `endpoints[2].path`, `connection_string`). Never the value: a URL or
    /// DSN can carry a password.
    pub field: String,
    pub endpoint: Endpoint,
    /// The port it connects to, when the config or the scheme says.
    pub port: Option<u16>,
}

impl Target {
    /// A target from a host as a connector would hand it to a socket:
    /// brackets around an IPv6 literal are dropped, a name is lowercased.
    pub fn host(field: impl Into<String>, host: &str, port: Option<u16>) -> Self {
        let bare = host
            .strip_prefix('[')
            .and_then(|h| h.strip_suffix(']'))
            .unwrap_or(host);
        let endpoint = match bare.parse::<IpAddr>() {
            Ok(ip) => Endpoint::Ip(ip),
            Err(_) => Endpoint::Name(bare.trim_end_matches('.').to_ascii_lowercase()),
        };
        Self {
            field: field.into(),
            endpoint,
            port,
        }
    }

    /// The host of a URL, parsed as the engine parses it (`url::Url`, which
    /// also normalises `http://2130706433/` to `127.0.0.1`). A value that does
    /// not parse, or names no host, is an error that does not echo it.
    pub fn url(field: impl Into<String>, raw: &str) -> Result<Self, String> {
        let field = field.into();
        let unusable = || format!("`{field}` is not a URL naming a host, so it cannot be checked");
        let url = url::Url::parse(raw.trim()).map_err(|_| unusable())?;
        let port = url.port_or_known_default();
        match url.host().ok_or_else(unusable)? {
            url::Host::Domain(name) => Ok(Self::host(field, name, port)),
            url::Host::Ipv4(ip) => Ok(Self::ip(field, IpAddr::V4(ip), port)),
            url::Host::Ipv6(ip) => Ok(Self::ip(field, IpAddr::V6(ip), port)),
        }
    }

    pub fn ip(field: impl Into<String>, ip: IpAddr, port: Option<u16>) -> Self {
        Self {
            field: field.into(),
            endpoint: Endpoint::Ip(ip),
            port,
        }
    }

    fn shown(&self) -> String {
        let host = match &self.endpoint {
            Endpoint::Name(name) => name.clone(),
            Endpoint::Ip(IpAddr::V6(ip)) => format!("[{ip}]"),
            Endpoint::Ip(ip) => ip.to_string(),
            Endpoint::UnixSocket => return "a Unix socket".to_string(),
        };
        match self.port {
            Some(port) => format!("`{host}:{port}`"),
            None => format!("`{host}`"),
        }
    }
}

/// Resolves a name to the addresses a connector would dial. A trait so a test
/// controls resolution; production uses [`SystemResolver`], the same
/// `getaddrinfo` the engine's sockets use.
#[async_trait]
pub trait HostResolver: Send + Sync {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>>;
}

/// [`HostResolver`] over `tokio::net::lookup_host`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemResolver;

#[async_trait]
impl HostResolver for SystemResolver {
    async fn resolve(&self, host: &str, port: u16) -> std::io::Result<Vec<IpAddr>> {
        Ok(tokio::net::lookup_host((host, port))
            .await?
            .map(|addr| addr.ip())
            .collect())
    }
}

/// One entry of [`ALLOW_HOSTS_VAR`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum Allowed {
    /// An exact name, any port or one.
    Name { name: String, port: Option<u16> },
    /// An address range (a bare IP is its own /32 or /128), any port or one.
    Net {
        addr: IpAddr,
        prefix: u8,
        port: Option<u16>,
    },
}

fn port_ok(allowed: Option<u16>, target: Option<u16>) -> bool {
    allowed.is_none() || allowed == target
}

impl Allowed {
    fn names(&self, name: &str, port: Option<u16>) -> bool {
        matches!(self, Allowed::Name { name: n, port: p } if n == name && port_ok(*p, port))
    }

    /// Whether this entry names `name` on any port.
    fn names_any_port(&self, name: &str) -> bool {
        matches!(self, Allowed::Name { name: n, .. } if n == name)
    }

    /// Whether this entry admits `ip` as an address a name resolved to. Only
    /// a range (or bare address) with no port does: the engine's resolver does
    /// not know the port it resolves for, so it honours no other, and an entry
    /// admitted here but refused at connect would only move the failure.
    fn covers_resolved(&self, ip: IpAddr) -> bool {
        matches!(self, Allowed::Net { port: None, .. }) && self.covers(ip, None)
    }

    /// This entry in the Airway engine's own spelling (`airway::egress::AllowHost`
    /// reads `host`, `host:port`, an IP, `[v6]:port` and `net/prefix`).
    fn engine_spelling(&self) -> Result<String, String> {
        Ok(match self {
            Allowed::Name { name, port: None } => name.clone(),
            Allowed::Name {
                name,
                port: Some(port),
            } => format!("{name}:{port}"),
            Allowed::Net { addr, prefix, port } => {
                let full = if addr.is_ipv4() { 32 } else { 128 };
                match (port, addr) {
                    (None, _) if *prefix == full => addr.to_string(),
                    (None, _) => format!("{addr}/{prefix}"),
                    (Some(port), IpAddr::V6(v6)) if *prefix == full => format!("[{v6}]:{port}"),
                    (Some(port), _) if *prefix == full => format!("{addr}:{port}"),
                    (Some(_), _) => return Err("a range cannot carry a port".into()),
                }
            }
        })
    }

    /// This entry as the engine's deployment egress policy reads it. An entry
    /// the engine refuses, or reads back as anything but what this module
    /// meant, is an error: the two checks must hold the same list, or the
    /// engine would refuse at connect what admission let through.
    fn to_engine(&self) -> Result<AllowHost, String> {
        let spelled = self.engine_spelling()?;
        let engine = AllowHost::parse(&spelled)
            .map_err(|why| format!("the Airway engine cannot use it: it {why}"))?;
        let read = engine.to_string();
        if read != spelled {
            return Err(format!(
                "the Airway engine reads it as `{read}`, not `{spelled}`"
            ));
        }
        Ok(engine)
    }

    fn covers(&self, ip: IpAddr, port: Option<u16>) -> bool {
        let Allowed::Net {
            addr,
            prefix,
            port: p,
        } = self
        else {
            return false;
        };
        port_ok(*p, port) && in_net(ip.to_canonical(), addr.to_canonical(), *prefix)
    }
}

fn in_net(ip: IpAddr, net: IpAddr, prefix: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(ip), IpAddr::V4(net)) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
            u32::from(ip) & mask == u32::from(net) & mask
        }
        (IpAddr::V6(ip), IpAddr::V6(net)) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
            u128::from(ip) & mask == u128::from(net) & mask
        }
        _ => false,
    }
}

fn parse_ip(raw: &str) -> Option<IpAddr> {
    raw.strip_prefix('[')
        .and_then(|r| r.strip_suffix(']'))
        .unwrap_or(raw)
        .parse()
        .ok()
}

/// An address entry, IPv4-mapped IPv6 (`::ffff:10.0.0.5`) folded to IPv4 as
/// the classifier and the engine fold it, so its prefix is the IPv4 one.
fn single_address(addr: IpAddr, port: Option<u16>) -> Allowed {
    let addr = addr.to_canonical();
    let prefix = if addr.is_ipv4() { 32 } else { 128 };
    Allowed::Net { addr, prefix, port }
}

fn parse_net(addr: &str, prefix: &str) -> Result<Allowed, String> {
    let addr = parse_ip(addr).ok_or("a range must start with an IP address")?;
    if addr.to_canonical() != addr {
        return Err("write a range of IPv4-mapped addresses as the IPv4 range".into());
    }
    let max = if addr.is_ipv4() { 32 } else { 128 };
    let prefix: u8 = prefix
        .parse()
        .ok()
        .filter(|p| *p <= max)
        .ok_or_else(|| format!("a range's prefix must be a number from 1 to {max}"))?;
    if prefix == 0 {
        return Err("a /0 range would allow every address".into());
    }
    Ok(Allowed::Net {
        addr,
        prefix,
        port: None,
    })
}

fn parse_allowed(raw: &str) -> Result<Allowed, String> {
    let raw = raw.trim();
    if let Some((addr, prefix)) = raw.split_once('/') {
        return parse_net(addr, prefix);
    }
    if let Some(addr) = parse_ip(raw) {
        return Ok(single_address(addr, None));
    }
    let (host, port) = match raw.rsplit_once(':') {
        Some((host, port)) => {
            let port = port
                .parse::<u16>()
                .ok()
                .filter(|p| *p != 0)
                .ok_or("a port must be a number from 1 to 65535")?;
            (host, Some(port))
        }
        None => (raw, None),
    };
    if let Some(addr) = parse_ip(host) {
        return Ok(single_address(addr, port));
    }
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    if name.contains('*') {
        return Err("wildcards are not supported: list each host".into());
    }
    let valid = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    if name.is_empty() || !name.chars().all(valid) {
        return Err("expected a host name, `host:port`, an IP address or a CIDR range".into());
    }
    Ok(Allowed::Name { name, port })
}

/// Parse the list, refusing an entry this module or the engine cannot use, so
/// a bad entry stops the boot rather than the first run.
fn parse_list(entries: &[String]) -> Result<Vec<Allowed>, String> {
    entries
        .iter()
        .filter(|e| !e.trim().is_empty())
        .map(|e| {
            parse_allowed(e)
                .and_then(|allowed| allowed.to_engine().map(|_| allowed))
                .map_err(|why| format!("{ALLOW_HOSTS_VAR} entry `{e}`: {why}"))
        })
        .collect()
}

/// The list [`install_allowed_hosts`] stored for this process: the entries as
/// the operator wrote them, and parsed.
static INSTALLED: OnceLock<Installed> = OnceLock::new();

#[derive(Default)]
struct Installed {
    /// The non-blank entries, as written: what an `oxy airway-runner` is sent
    /// ([`installed_allow_hosts`]), so it parses exactly what this process did.
    raw: Vec<String>,
    parsed: Vec<Allowed>,
}

/// Install the operator's [`ALLOW_HOSTS_VAR`] for this process. Called once at
/// boot by `oxy-server`, on every role, before any run; a process that never
/// calls it allows nothing private. The first call wins, and the return says
/// whether this was it. An entry that cannot be used is an error naming it, so
/// the boot refuses rather than silently allowing less (or more).
pub fn install_allowed_hosts(entries: &[String]) -> Result<bool, String> {
    let parsed = parse_list(entries)?;
    let raw = entries
        .iter()
        .filter(|e| !e.trim().is_empty())
        .cloned()
        .collect();
    Ok(INSTALLED.set(Installed { raw, parsed }).is_ok())
}

/// The installed list as the operator wrote it, for the `RunSettings` an
/// `oxy airway-runner` is started with (`crate::runner`): the runner has no
/// environment, so the parent hands it the entries it installed. Reading it
/// seals the list, as [`engine_allow_hosts`] does, so what a runner is sent
/// is what this process enforces.
pub fn installed_allow_hosts() -> Vec<String> {
    INSTALLED.get_or_init(Installed::default).raw.clone()
}

/// The installed list in the Airway engine's form, for the deployment egress
/// policy `crate::deployment_config` installs (`EgressPolicy::public_only`).
///
/// **Reading it seals the list.** A process that never called
/// [`install_allowed_hosts`] gets the empty list here, and a later install
/// keeps it (returning `false`), so admission ([`EgressScope::for_server`])
/// and the engine can never hold different lists. Every entry was converted
/// once already when it was installed, so an error here means the two grammars
/// diverged after boot; it is raised, never dropped.
pub fn engine_allow_hosts() -> Result<Vec<AllowHost>, String> {
    INSTALLED
        .get_or_init(Installed::default)
        .parsed
        .iter()
        .map(|allowed| {
            allowed
                .to_engine()
                .map_err(|why| format!("{ALLOW_HOSTS_VAR}: {why}"))
        })
        .collect()
}

/// Why a target was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refusal {
    LiteralNotPublic,
    InternalName,
    ListedForOtherPorts,
    ResolvesNotPublic,
    Unresolved,
    UnixSocket,
}

impl Refusal {
    fn why(self) -> &'static str {
        match self {
            Refusal::LiteralNotPublic => "it is an IP address outside the public internet",
            Refusal::InternalName => {
                "it is an internal name (loopback, cluster or cloud-internal DNS)"
            }
            Refusal::ListedForOtherPorts => "the host is allowed only on other ports",
            Refusal::ResolvesNotPublic => "it resolves to an address outside the public internet",
            Refusal::Unresolved => "it does not resolve, so where it leads cannot be checked",
            Refusal::UnixSocket => "a Unix socket reaches the server itself",
        }
    }
}

/// What one run may make the server connect to. [`Default`] allows only the
/// public internet, through the system resolver.
#[derive(Clone)]
pub struct EgressScope {
    allowed: Vec<Allowed>,
    resolver: Arc<dyn HostResolver>,
}

impl std::fmt::Debug for EgressScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EgressScope")
            .field("allowed", &self.allowed)
            .finish_non_exhaustive()
    }
}

impl Default for EgressScope {
    fn default() -> Self {
        Self {
            allowed: Vec::new(),
            resolver: Arc::new(SystemResolver),
        }
    }
}

impl EgressScope {
    /// This process's scope: the operator's installed list, resolved by the
    /// system resolver.
    pub fn for_server() -> Self {
        Self {
            allowed: INSTALLED
                .get()
                .map(|installed| installed.parsed.clone())
                .unwrap_or_default(),
            resolver: Arc::new(SystemResolver),
        }
    }

    /// A scope from explicit parts, for tests and a host that has them in
    /// hand. `allowed` is validated as [`install_allowed_hosts`] does.
    pub fn from_parts(allowed: &[String], resolver: Arc<dyn HostResolver>) -> Result<Self, String> {
        Ok(Self {
            allowed: parse_list(allowed)?,
            resolver,
        })
    }

    /// Refuse `source` if any host its config names is not admitted. A kind
    /// this module has made no decision about is refused too, so a kind wired
    /// into the factory without one cannot run.
    pub async fn admit(&self, source: &SourceConfig) -> Result<(), AirwayError> {
        let kind = source.kind.as_str();
        let targets = crate::source_factory::egress_targets::source_targets(source)
            .map_err(|why| AirwayError::Other(format!("`{kind}` source refused: {why}")))?;
        for target in &targets {
            self.admit_target(kind, target).await?;
        }
        Ok(())
    }

    /// [`Self::admit`] for one URL a caller is about to fetch on a source's
    /// behalf (`google_sheets`' service-account `token_uri`).
    pub async fn admit_url(&self, kind: &str, field: &str, url: &str) -> Result<(), AirwayError> {
        let target = Target::url(field, url)
            .map_err(|why| AirwayError::Other(format!("`{kind}` source refused: {why}")))?;
        self.admit_target(kind, &target).await
    }

    async fn admit_target(&self, kind: &str, target: &Target) -> Result<(), AirwayError> {
        match self.judge(target).await {
            None => Ok(()),
            Some(refusal) => Err(AirwayError::Other(format!(
                "`{kind}` source host {} (from `{}`) refused: {}. A source may reach \
                 only the public internet; an operator can allow a private host (a peered \
                 database, a local fixture) in {ALLOW_HOSTS_VAR}.",
                target.shown(),
                target.field,
                refusal.why()
            ))),
        }
    }

    fn net_allows(&self, ip: IpAddr, port: Option<u16>) -> bool {
        is_public_ip(&ip) || self.allowed.iter().any(|a| a.covers(ip, port))
    }

    async fn judge(&self, target: &Target) -> Option<Refusal> {
        let port = target.port;
        let name = match &target.endpoint {
            Endpoint::UnixSocket => return Some(Refusal::UnixSocket),
            Endpoint::Ip(ip) => {
                return (!self.net_allows(*ip, port)).then_some(Refusal::LiteralNotPublic);
            }
            Endpoint::Name(name) => name,
        };
        if self.allowed.iter().any(|a| a.names(name, port)) {
            return None;
        }
        if is_internal_name(name) {
            return Some(Refusal::InternalName);
        }
        // The engine refuses a name listed only for other ports, even a public
        // one, so admitting it here would only move the refusal to connect.
        if self.allowed.iter().any(|a| a.names_any_port(name)) {
            return Some(Refusal::ListedForOtherPorts);
        }
        let lookup = self.resolver.resolve(name, port.unwrap_or(0));
        let addrs = match tokio::time::timeout(RESOLVE_TIMEOUT, lookup).await {
            Ok(Ok(addrs)) if !addrs.is_empty() => addrs,
            _ => return Some(Refusal::Unresolved),
        };
        let inward: Vec<&IpAddr> = addrs
            .iter()
            .filter(|ip| !is_public_ip(ip) && !self.allowed.iter().any(|a| a.covers_resolved(**ip)))
            .collect();
        if inward.is_empty() {
            return None;
        }
        // The addresses go to the operator's log, not the refusal: the
        // pipeline author should not learn the cluster's address plan.
        tracing::warn!(host = %name, addrs = ?inward, field = %target.field,
                       "airway egress: a source host resolves to a non-public address");
        Some(Refusal::ResolvesNotPublic)
    }
}

#[cfg(test)]
#[path = "egress_tests.rs"]
mod tests;
