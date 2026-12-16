//! `oxy reseal-secrets`: bind every stored secret to its row (review gap G16,
//! step three). The job is `oxy_platform::secrets::reseal`; this loads the
//! key the way `oxy migrate` does, runs it once, and prints the counts.
//!
//! Run only when asked: once it has written, an image older than the release
//! that first read bound values (G16 step one) cannot open them, so the image
//! must not be reverted past it (`internal-docs/backup-recovery.md`).

use oxy_platform::secrets::reseal::{self, DEFAULT_BATCH_SIZE, Options, Report};
use oxy_shared::errors::OxyError;

#[derive(clap::Args, Debug)]
pub struct ResealSecretsArgs {
    /// Rows read and re-sealed per page.
    #[arg(long, default_value_t = DEFAULT_BATCH_SIZE, value_parser = clap::value_parser!(u32).range(1..=10_000))]
    pub batch_size: u32,
    /// Count what would be re-sealed, and write nothing.
    #[arg(long)]
    pub dry_run: bool,
}

/// Open the key, connect, re-seal. Values that do not open are in the report,
/// not an error: a deployment can hold values sealed elsewhere
/// (`oxy_platform::secrets::key_check`), and they are left as they are.
pub async fn reseal_secrets(args: ResealSecretsArgs) -> Result<Report, OxyError> {
    // As in `oxy migrate`: never mint a key file here, which would seal under a
    // key no other process has; and open the KMS-sealed key when there is no
    // variable.
    oxy_platform::secrets::forbid_key_file_creation("oxy reseal-secrets");
    if std::env::var(oxy_platform::secrets::ENCRYPTION_KEY_VAR).is_err() {
        oxy_platform::secrets::master_key::open_master_key()
            .await
            .map_err(OxyError::RuntimeError)?;
    }
    let key = oxy_platform::secrets::get_encryption_key();
    let db = oxy_platform::db::establish_connection()
        .await
        .map_err(|e| OxyError::RuntimeError(format!("Failed to connect to database: {e}")))?;
    reseal::reseal(
        &db,
        &key,
        Options {
            batch_size: args.batch_size,
            dry_run: args.dry_run,
        },
    )
    .await
}
