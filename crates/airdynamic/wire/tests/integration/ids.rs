use oxy_airdynamic_wire::codes::{CensorKind, WorldKind};
use oxy_airdynamic_wire::hash::{seed_for, unit_uniform};
use oxy_airdynamic_wire::ids::{PredictionKey, obs_version, prediction_id};

fn hex(b: [u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn key() -> PredictionKey<'static> {
    PredictionKey {
        world: "store_sales",
        world_kind: WorldKind::Real,
        target: "net_sales",
        series_key: "store_sales|net_sales|S01",
        producer: "mstl_monitor",
        model_version: "v3",
        config_hash: "cfg1",
        issued_at_us: 1_765_324_800_000_000,
        target_step: 20_431,
    }
}

#[test]
fn id_and_seed_goldens() {
    let k = key();
    assert_eq!(hex(prediction_id(&k)), "64a730e7b6edaa394fb73cf4609bc182");
    let ov = obs_version(120.0, f64::INFINITY, CensorKind::Right);
    assert_eq!(hex(ov), "dbaaddcf45fa2f3ec0954caff8db198b");
    assert_eq!(seed_for(&prediction_id(&k), &ov), 0xb73f22e13a48228a);
    assert_eq!(unit_uniform(0xb73f22e13a48228a), 0.7158071327087616);
}

#[test]
fn negative_zero_hashes_as_zero() {
    assert_eq!(
        obs_version(-0.0, 1.0, CensorKind::Exact),
        obs_version(0.0, 1.0, CensorKind::Exact)
    );
}
