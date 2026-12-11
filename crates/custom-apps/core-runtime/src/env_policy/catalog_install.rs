//! The one op a catalog install's run is refused that no manifest key names.

use crate::env_policy::HostOp;
use crate::host_error::HostError;

/// The broker's refusal of an op a catalog install's run cannot make and no
/// manifest key names: `ctx.airway.run`, which would start production ELT in
/// the installing org that no admin there approved. An environment refusal,
/// classified and never paged, before the host or the queue sees the call.
/// What a function declares an install cannot use is refused before it runs
/// (the functions surface's `pipeline::install_gate`).
pub fn refuse_op(catalog_install: bool, op: HostOp) -> Result<(), HostError> {
    if !catalog_install || op != HostOp::AirwayRun {
        return Ok(());
    }
    Err(HostError::refused(
        "EnvironmentRefused: ctx.airway.run is not available to an installed catalog app: \
         it would start an Airway run in the installing org, which no admin there has approved",
    ))
}
