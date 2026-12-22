use oxy_airdynamic_wire::command::{
    At, CommandGrain, CommandRow, Dist, MAX_COMMAND_ROWS, PERIOD_FORMAT, RecordCommand, chunk,
    decision_producer, hex, record_digest,
};
use oxy_airdynamic_wire::world::Step;
use std::collections::BTreeMap;
use uuid::Uuid;

fn row(i: usize, at: At, dist: Dist) -> CommandRow {
    CommandRow {
        series: format!("s{i}"),
        dims: BTreeMap::from([("store".to_string(), "a".to_string())]),
        at,
        dist,
        issued_at_us: None,
    }
}

fn band(mean: f64) -> Dist {
    Dist::NormalBand {
        mean,
        lo: mean - 1.0,
        hi: mean + 1.0,
        level: 0.9,
    }
}

fn cmd(rows: Vec<CommandRow>) -> RecordCommand {
    RecordCommand {
        workspace_id: Uuid::from_u128(7),
        producer: "anomaly_monitor".into(),
        model_version: "v1".into(),
        config_hash: "abc".into(),
        issued_at_us: 1_700_000_000_000_000,
        grain: CommandGrain {
            step: Step::Day,
            timezone: Some("America/New_York".into()),
        },
        rows,
    }
}

#[test]
fn round_trips_json() {
    let mut r2 = row(
        2,
        At::Offset { k: 3 },
        Dist::Quantiles {
            levels: vec![0.1, 0.5, 0.9],
            q: vec![1.0, 2.0, 3.0],
        },
    );
    r2.issued_at_us = Some(5);
    let c = cmd(vec![
        row(
            1,
            At::PeriodStart {
                local: "2026-01-02T03:04:05".into(),
            },
            band(10.0),
        ),
        r2,
    ]);
    let back: RecordCommand = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back, c);
}

#[test]
/// A queued payload is written by one binary and read by whichever replica claims it, so an
/// older binary must ignore a field a newer producer added (mid-deploy, or after a revert).
fn tolerates_unknown_fields() {
    let c = cmd(vec![row(0, At::Offset { k: 1 }, band(1.0))]);
    let mut v = serde_json::to_value(&c).unwrap();
    v["extra"] = 1.into();
    v["rows"][0]["unit"] = "units".into();
    assert_eq!(serde_json::from_value::<RecordCommand>(v).unwrap(), c);
}

#[test]
fn chunk_keeps_order_and_size() {
    let rows: Vec<_> = (0..2_500)
        .map(|i| row(i, At::Offset { k: 1 }, band(1.0)))
        .collect();
    let chunks = chunk(cmd(rows.clone()));
    let sizes: Vec<_> = chunks.iter().map(|c| c.rows.len()).collect();
    assert_eq!(sizes, [MAX_COMMAND_ROWS, MAX_COMMAND_ROWS, 500]);
    assert_eq!(
        chunks
            .iter()
            .flat_map(|c| c.rows.clone())
            .collect::<Vec<_>>(),
        rows
    );
    for c in &chunks {
        assert_eq!(
            cmd(vec![]),
            RecordCommand {
                rows: vec![],
                ..c.clone()
            }
        );
    }
}

#[test]
fn decision_producer_is_prefixed() {
    assert_eq!(decision_producer("reorder"), "decision_reorder");
}

#[test]
fn digest_is_stable_and_content_addressed() {
    let a = cmd(vec![row(1, At::Offset { k: 1 }, band(10.0))]);
    let digest = record_digest(&a);
    assert_eq!(digest, record_digest(&a.clone()));
    assert_eq!(digest.len(), 32);
    assert!(digest.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    let b = cmd(vec![row(1, At::Offset { k: 1 }, band(11.0))]);
    assert_ne!(digest, record_digest(&b));
}

#[test]
fn quantile_rules() {
    assert!(Dist::levels_ok(&[0.05, 0.5, 0.95]));
    assert!(!Dist::levels_ok(&[]), "at least one level");
    assert!(!Dist::levels_ok(&[0.5, 0.05]), "strictly ascending");
    assert!(!Dist::levels_ok(&[0.5, 0.5]), "strictly ascending");
    assert!(!Dist::levels_ok(&[0.0, 0.5]), "inside (0, 1)");
    assert!(!Dist::levels_ok(&[0.5, 1.0]), "inside (0, 1)");

    let levels = [0.05, 0.5, 0.95];
    assert!(Dist::quantiles_ok(&levels, &[1.0, 2.0, 3.0]));
    assert!(!Dist::quantiles_ok(&levels, &[1.0, 2.0]), "one q per level");
    assert!(
        !Dist::quantiles_ok(&levels, &[1.0, f64::NAN, 3.0]),
        "finite"
    );
    assert!(
        Dist::quantiles_ok(&levels, &[3.0, 2.0, 1.0]),
        "the router does not ask q to be ordered"
    );

    assert!(Dist::q_ordered(&[1.0, 1.0, 2.0]), "non-decreasing");
    assert!(!Dist::q_ordered(&[2.0, 1.0]));
}

#[test]
fn hex_and_period_format() {
    assert_eq!(hex(&[0x00, 0x0f, 0xab, 0xff]), "000fabff");
    assert_eq!(hex(&[]), "");
    // Persisted in queued payloads: a change is a wire change, so it is spelled out here.
    assert_eq!(PERIOD_FORMAT, "%Y-%m-%dT%H:%M:%S");
}
