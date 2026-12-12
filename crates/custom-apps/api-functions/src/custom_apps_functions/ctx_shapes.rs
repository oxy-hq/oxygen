//! The surface's values in the shapes the function ABI hands the isolate:
//! `ctx.user.reach` and `ctx.delivery`. The ABI (`oxy_custom_apps_runtime::
//! function_ctx`) keeps its own copies of both, because it cannot name the
//! surface core or the app-data crate; these are the one place they convert,
//! field for field.

use oxy_custom_apps_data::event_store::deliveries::DeliveryInfo;
use oxy_custom_apps_runtime::function_ctx::{CtxDelivery, CtxReach};
use oxy_surface_core::operating_graph::reach::Reach;

/// `ctx.user.reach` from the operating graph's [`Reach`].
pub(crate) fn ctx_reach(reach: Reach) -> CtxReach {
    let Reach {
        everywhere,
        via,
        locations,
    } = reach;
    CtxReach {
        everywhere,
        via,
        locations,
    }
}

/// `ctx.delivery` from the event store's [`DeliveryInfo`].
pub(crate) fn ctx_delivery(delivery: DeliveryInfo) -> CtxDelivery {
    let DeliveryInfo {
        attempt,
        max_attempts,
        listener,
    } = delivery;
    CtxDelivery {
        attempt,
        max_attempts,
        listener,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    /// The isolate sees exactly what it saw when the ctx held a `Reach`.
    #[test]
    fn ctx_reach_serializes_as_reach() {
        for reach in [
            Reach::nowhere(),
            Reach::everywhere("app-admin", vec![Uuid::from_u128(1)]),
            Reach {
                everywhere: false,
                via: None,
                locations: vec![Uuid::from_u128(2), Uuid::from_u128(3)],
            },
        ] {
            let want = serde_json::to_string(&reach).unwrap();
            assert_eq!(serde_json::to_string(&ctx_reach(reach)).unwrap(), want);
        }
    }

    /// The isolate sees exactly what it saw when the ctx held a `DeliveryInfo`.
    #[test]
    fn ctx_delivery_serializes_as_delivery_info() {
        let info = DeliveryInfo {
            attempt: 2,
            max_attempts: 5,
            listener: "shop/on_order".to_string(),
        };
        let want = serde_json::to_string(&info).unwrap();
        assert_eq!(serde_json::to_string(&ctx_delivery(info)).unwrap(), want);
    }
}
