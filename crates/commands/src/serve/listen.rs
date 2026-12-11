//! `oxy serve`'s listeners: the main application (plain HTTP, or HTTPS with
//! HTTP/2), the internal API, the startup banner, and the graceful shutdown
//! that bounds the drain and waits for the shutdown hooks. Out of
//! `oxy-server`'s `commands/serve.rs` with domain G-root-a part 2 (audit B7).

use std::future::IntoFuture;
use std::net::SocketAddr;

use axum::Router;
use oxy_shared::errors::OxyError;
use oxy_shared::theme::StyledText;
use tokio::signal;
use tokio_util::sync::CancellationToken;

use super::{ListenHost, ServeOptions};
use crate::docker;

pub(super) async fn find_available_port(host: String, port: u16) -> Result<u16, OxyError> {
    let original_web_port = port;
    let mut chosen_port = port;
    let mut port_attempts = 0u16;
    const MAX_PORT_ATTEMPTS: u16 = 100;

    loop {
        let trial = format!("{host}:{chosen_port}");
        match trial.parse::<SocketAddr>() {
            Ok(addr) => {
                match tokio::net::TcpListener::bind(addr).await {
                    Ok(listener) => {
                        // Successfully bound to the port: close listener and use this port
                        drop(listener);
                        break;
                    }
                    Err(e) => {
                        if chosen_port <= 1024 && e.kind() == std::io::ErrorKind::PermissionDenied {
                            // Returned, not `exit(1)`-ed, so `main` still flushes the
                            // platform-telemetry exporters — see the `Serve` arm in `oxy-server`'s `commands/mod.rs`.
                            return Err(OxyError::RuntimeError(format!(
                                "Permission denied binding to port {chosen_port}. Try running with sudo or use a port above 1024."
                            )));
                        }
                        port_attempts += 1;
                        if port_attempts > MAX_PORT_ATTEMPTS {
                            return Err(OxyError::RuntimeError(format!(
                                "Failed to bind to any port after trying {port_attempts} ports starting from {original_web_port}. Error: {e}"
                            )));
                        }
                        println!("Port {chosen_port} is occupied. Trying next port...");
                        chosen_port += 1;
                    }
                }
            }
            Err(_) => {
                // If parse fails, fall back to binding to unspecified address
                break;
            }
        }
    }
    Ok(chosen_port)
}

// How long in-flight requests get after the shutdown signal, and why:
// `oxy_surface_core::shutdown::GRACEFUL_DRAIN_DEADLINE`. It lives there because the
// custom-app usage drain keeps flushing for the same window.
use oxy_surface_core::shutdown::GRACEFUL_DRAIN_DEADLINE;

pub(super) async fn serve_application(
    host: &dyn ListenHost,
    app: Router,
    internal_app: Option<Router>,
    args: ServeOptions,
    shutdown_token: CancellationToken,
) -> Result<(), OxyError> {
    // Both serve branches below consume `shutdown_token`; keep a handle so the
    // shutdown-hook wait can tell a signalled shutdown from an error unwind.
    let shutdown_observer = shutdown_token.clone();

    // ── Resolve the runtime limits at boot ───────────────────────────────────
    //
    // Each of these is a `OnceLock` that also PUBLISHES a gauge as a side
    // effect of being resolved. Left to be resolved by first use, each gauge
    // reads 0 until then — and 0 is also what "this limit is disabled" looks
    // like, so over the whole boot-to-first-request window the two are
    // indistinguishable and the saturation ratios divide by zero.
    //
    // ⚠️ THE CALLS MUST BE `let` BINDINGS, NOT FIELD EXPRESSIONS.
    // `tracing` evaluates a field's value expression only when the callsite is
    // enabled — the macro wraps the value set in `if enabled { … }`. The
    // default `OXY_LOG_LEVEL` is `warn` (see `logging.rs`), the OTel layer
    // takes events only at <= WARN, and the OTLP log bridge is opt-in — so on
    // a default serve an `info!` is disabled everywhere and anything called
    // inside its field list NEVER RUNS. Written as
    // `budget_bytes = resolve_budget()` this block silently did nothing and the
    // gauges stayed lazy, which is the exact defect it was added to prevent.
    // Prod happened to be covered only because it runs at `info`. The host
    // resolves the custom-app bundle cache budget this way and logs it.
    host.resolve_runtime_limits();

    // The function concurrency ceilings are resolved at boot the same way, by the
    // `custom_app_function_limits` background job the composition root hands in
    // (`SurfaceSeams::background`), because they live with the runtime.

    // `/metrics` on its own port, off unless OXY_METRICS_PORT says otherwise.
    // A bind failure is logged and stepped over rather than propagated: losing
    // observability is a degradation, and taking the serve fleet down over it
    // would make the monitoring a source of outages instead of a witness to
    // them.
    host.start_metrics_server(shutdown_token.clone()).await;

    let socket_addr = format!("{}:{}", args.host, args.port)
        .parse()
        .or_else(|_| Ok(SocketAddr::from(([0, 0, 0, 0], args.port))))
        .map_err(|e: std::net::AddrParseError| {
            OxyError::RuntimeError(format!("Invalid address: {}", e))
        })?;

    let display_host = if args.host == "0.0.0.0" {
        "localhost"
    } else {
        &args.host
    };

    // HTTPS with HTTP/2 only when `--http2-only` AND a cert/key pair is in hand
    // (provided, or generated with mkcert); otherwise plain HTTP, as it is
    // whenever no cert is configured.
    let tls_config = if args.http2_only {
        load_or_generate_tls(&args.tls_cert, &args.tls_key).await?
    } else {
        None
    };

    let protocol = if tls_config.is_some() {
        "https"
    } else {
        "http"
    };
    let protocol_info = if tls_config.is_some() {
        " (HTTP/2 only)"
    } else {
        " (HTTP/1.1+HTTP/2)"
    };
    println!(
        "{} {}{}",
        "Web app running at".text(),
        format!("{}://{}:{}", protocol, display_host, args.port).secondary(),
        protocol_info
    );

    // Auth bypass is opt-in and loud: if someone set it on a box that isn't
    // theirs alone, the startup banner is where they find out. Print the API
    // endpoint, not the SPA page — the page is served by the Vite dev server on
    // its own port under `pnpm run dev`, and isn't mounted at all in local
    // mode, so this URL is the one that's always right. DEVELOPMENT.md owns
    // the browser flow.
    if let Some(dev_login) = host.dev_login() {
        // Name the variable that actually enabled it: on a debug build with no
        // explicit opt-in that is OXY_GLOBAL_ADMINS, and someone reading
        // "OXY_DEV_LOGIN_EMAILS" would go looking for a var they never set.
        let source = dev_login.source;
        // "anyone who can reach this server" is only true for an explicit
        // allow-list; an inferred one is refused off-box, and saying otherwise
        // would train readers to ignore the louder message.
        let reach = if dev_login.loopback_only {
            "this machine only (loopback) — set OXY_DEV_LOGIN_EMAILS to serve other hosts"
        } else {
            "anyone who can reach this server"
        };
        println!(
            "{} {}",
            format!("Dev sign-in ENABLED ({source}) — {reach}, via").warning(),
            format!(
                "{}://{}:{}/api/auth/dev-login",
                protocol, display_host, args.port
            )
            .secondary(),
        );
    }

    // Start internal server if enabled
    if let Some(internal_app) = internal_app {
        let internal_addr: SocketAddr = format!("{}:{}", args.internal_host, args.internal_port)
            .parse()
            .map_err(|e: std::net::AddrParseError| {
                OxyError::RuntimeError(format!("Invalid internal address: {}", e))
            })?;

        let internal_display_host = if args.internal_host == "0.0.0.0" {
            "localhost"
        } else {
            &args.internal_host
        };
        println!(
            "{} {}",
            "Internal API running at".text(),
            format!("http://{}:{}", internal_display_host, args.internal_port).secondary(),
        );

        let internal_listener =
            tokio::net::TcpListener::bind(internal_addr)
                .await
                .map_err(|e| {
                    OxyError::RuntimeError(format!(
                        "Failed to bind internal server to {}: {}",
                        internal_addr, e
                    ))
                })?;

        tokio::spawn(async move {
            // Connect-info, like both main-port branches: this router merges
            // `build_public_routes`, so it serves `/auth/dev-login`, whose
            // loopback check needs a peer address to be meaningful here.
            if let Err(e) = axum::serve(
                internal_listener,
                internal_app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            {
                tracing::error!("Internal server error: {}", e);
            }
        });
    }

    let result = if let Some(config) = tls_config {
        // Create handle for graceful shutdown with axum_server
        let handle = axum_server::Handle::new();

        // Spawn shutdown signal handler
        let shutdown_handle = handle.clone();
        let token = shutdown_token;
        tokio::spawn(async move {
            create_shutdown_signal().await;
            tracing::info!("Shutdown signal received, stopping server...");
            // Set the shutdown flag at signal time — before any background
            // loop does one more blocking DB poll — so `is_shutting_down()`
            // gates catch immediately and in-flight polls race the shutdown
            // signal. The shutdown hook also calls this (idempotent); doing it
            // here is what makes the gates prompt. Mirrors `oxy worker`.
            oxy_airconductor::transport::begin_shutdown();
            token.cancel();
            // `axum_server`'s `handle.shutdown()` is immediate (it stops
            // accepting and drops in-flight connections at once), so the TLS
            // path needs no separate drain deadline — unlike the plain-HTTP
            // `with_graceful_shutdown` path below.
            shutdown_handle.shutdown();
        });

        // ConnectInfo<SocketAddr> for downstream extractors (e.g. the
        // camera-fleet auth middleware uses it as the last-resort
        // peer-IP source when behind no XFF-setting proxy, i.e. a
        // Tailscale-native deploy where the edge dials Oxy directly).
        axum_server::bind_rustls(socket_addr, config)
            .handle(handle)
            .serve(app.into_make_service_with_connect_info::<std::net::SocketAddr>())
            .await
            .map_err(|e| OxyError::RuntimeError(format!("Server error: {}", e)))
    } else {
        let listener = tokio::net::TcpListener::bind(socket_addr)
            .await
            .map_err(|e| OxyError::RuntimeError(format!("Failed to bind to address: {}", e)))?;

        // A clone of the same token the shutdown future cancels below — the
        // drain deadline arm watches it so the clock starts at signal time,
        // not at server start.
        let drain_observer = shutdown_observer.clone();
        let shutdown = async move {
            create_shutdown_signal().await;
            // Set the shutdown flag at signal time (see the TLS branch note):
            // gates catch immediately, in-flight polls race the signal.
            oxy_airconductor::transport::begin_shutdown();
            shutdown_token.cancel();
        };

        // See the matching note above the TLS branch — same
        // `ConnectInfo<SocketAddr>` plumbing for the plain HTTP path.
        let serve_fut = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .with_graceful_shutdown(shutdown)
        .into_future();
        tokio::pin!(serve_fut);

        // Bound the in-flight-request drain: once the shutdown signal fires,
        // give handlers at most `GRACEFUL_DRAIN_DEADLINE`, then drop the serve
        // future and proceed to the (separately bounded) shutdown hooks. A
        // clean drain that finishes first still wins the select.
        tokio::select! {
            r = &mut serve_fut => {
                r.map_err(|e| OxyError::RuntimeError(format!("Server error: {}", e)))
            }
            _ = async {
                drain_observer.cancelled().await;
                tokio::time::sleep(GRACEFUL_DRAIN_DEADLINE).await;
            } => {
                tracing::warn!(
                    drain_secs = GRACEFUL_DRAIN_DEADLINE.as_secs(),
                    "graceful drain deadline reached; abandoning in-flight requests \
                     so shutdown stays inside the grace period"
                );
                Ok(())
            }
        }
    };

    // Both branches above return only after the listener has drained, which
    // is also after `shutdown_token` was cancelled — so the shutdown hooks
    // are already running. Wait for them (bounded) rather than letting
    // process exit race the claim release they perform.
    crate::drivers::recovery::await_shutdown_hooks(&shutdown_observer).await;

    result
}

/// The TLS config for `--http2-only`: the cert/key pair at the given paths, or
/// one generated there with `mkcert` when it is missing. `Ok(None)` when there
/// is no pair and none can be made, which serves plain HTTP (the same as no
/// cert being configured). A pair that exists but does not load is an error.
///
/// No cert is bundled into the binary: the old default pair was a tracked
/// private key. The defaults point under the git-ignored `.oxy-dev/`.
async fn load_or_generate_tls(
    cert: &str,
    key: &str,
) -> Result<Option<axum_server::tls_rustls::RustlsConfig>, OxyError> {
    let cert_path = std::path::Path::new(cert);
    let key_path = std::path::Path::new(key);
    match (cert_path.exists(), key_path.exists()) {
        (true, true) => {}
        // Never let mkcert overwrite one half of a pair someone supplied.
        (true, false) | (false, true) => {
            return Err(OxyError::RuntimeError(format!(
                "TLS cert/key: only one of {cert} / {key} exists"
            )));
        }
        (false, false) => {
            if !generate_with_mkcert(cert_path, key_path) {
                tracing::warn!(
                    "No TLS cert/key at {cert} / {key} and mkcert is not available; \
                     serving plain HTTP. Install mkcert \
                     (https://github.com/FiloSottile/mkcert) or pass --tls-cert/--tls-key."
                );
                return Ok(None);
            }
        }
    }
    tracing::info!("Using TLS cert/key files for HTTPS (TLS) and HTTP/2");
    // Returned, not `exit(1)`-ed, so `main` still flushes the platform-telemetry
    // exporters — see the `Serve` arm in `oxy-server`'s `commands/mod.rs`.
    axum_server::tls_rustls::RustlsConfig::from_pem_file(cert, key)
        .await
        .map(Some)
        .map_err(|e| OxyError::RuntimeError(format!("Failed to load TLS cert/key: {e}")))
}

/// `mkcert -cert-file <cert> -key-file <key> localhost 127.0.0.1 ::1`, creating
/// the parent directories. False when mkcert is missing or fails.
fn generate_with_mkcert(cert: &std::path::Path, key: &std::path::Path) -> bool {
    for path in [cert, key] {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
            && std::fs::create_dir_all(dir).is_err()
        {
            return false;
        }
    }
    let made = std::process::Command::new("mkcert")
        .arg("-cert-file")
        .arg(cert)
        .arg("-key-file")
        .arg(key)
        .args(["localhost", "127.0.0.1", "::1"])
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if made {
        tracing::info!(
            "Generated a local TLS cert/key with mkcert at {}",
            cert.display()
        );
    }
    made
}

async fn create_shutdown_signal() {
    let ctrl_c = async {
        signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        signal::unix::signal(signal::unix::SignalKind::terminate())
            .expect("failed to install signal handler")
            .recv()
            .await;
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            tracing::info!("Received shutdown signal, cleaning up...");
        },
        _ = terminate => {
            tracing::info!("Received termination signal, cleaning up...");
        },
    }

    // If the user presses Ctrl+C again while graceful shutdown is in progress,
    // force-exit immediately instead of showing ^C and hanging.
    tokio::spawn(async {
        signal::ctrl_c()
            .await
            .expect("failed to install second Ctrl+C handler");
        tracing::warn!("Received second shutdown signal, forcing exit");
        std::process::exit(1);
    });

    // Remove the database containers THIS process created through `oxy start`.
    // A plain `oxy serve` created none, so this returns `NotOwned` without ever
    // reaching Docker: the container names are fixed, and a by-name removal here
    // once took down another server's Postgres and ClickHouse.
    let cleanup = docker::cleanup_owned_containers().await;
    tracing::debug!(?cleanup, "shutdown container cleanup");
}
