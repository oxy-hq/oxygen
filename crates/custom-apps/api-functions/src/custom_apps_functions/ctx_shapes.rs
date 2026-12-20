//! The surface's values in the shapes the function ABI hands the isolate:
//! `ctx.user.reach` and `ctx.delivery`. The ABI (`oxy_custom_apps_runtime::
//! function_ctx`) keeps its own copies of both, because it cannot name the
//! surface core or the app-data crate; these are the one place they convert,
//! field for field.

use oxy_custom_apps_data::event_store::deliveries::DeliveryInfo;
use oxy_custom_apps_runtime::function_ctx::{CtxDelivery, CtxPosition, CtxReach};
use oxy_surface_core::operating_graph::reach::{Position, Reach};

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

/// `ctx.user.positions` from the operating graph's [`Position`]s.
pub(crate) fn ctx_positions(positions: Vec<Position>) -> Vec<CtxPosition> {
    positions
        .into_iter()
        .map(|p| CtxPosition {
            id: p.id.to_string(),
            name: p.name,
            scope: p.scope,
            location_id: p.location_id.map(|l| l.to_string()),
        })
        .collect()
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

    /// The isolate sees the positions as the operating graph serializes them.
    #[test]
    fn ctx_positions_serialize_as_positions() {
        let positions = vec![
            Position {
                id: Uuid::from_u128(1),
                name: "Shift lead".into(),
                scope: "location".into(),
                location_id: Some(Uuid::from_u128(7)),
                org_wide: false,
            },
            Position {
                id: Uuid::from_u128(2),
                name: "Area Manager".into(),
                scope: "franchisor".into(),
                location_id: None,
                org_wide: true,
            },
        ];
        let want = serde_json::to_value(&positions).unwrap();
        assert_eq!(
            serde_json::to_value(ctx_positions(positions)).unwrap(),
            want
        );
        assert_eq!(want[0]["locationId"], Uuid::from_u128(7).to_string());
        assert_eq!(want[1]["locationId"], serde_json::Value::Null);
        assert!(want[0].get("org_wide").is_none());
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
