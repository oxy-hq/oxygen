//! Review I1 (rulings R35, B15): the detail route's candidate numbers are the stored
//! ordinals, best first for `optimize`, and only the baseline and the top k have detail. So a
//! caller the run reaches past gets the baseline's detail only, with the aggregates note, and
//! the detail status without its row count (review M1). A covering caller is unchanged.

use std::collections::BTreeMap;

use async_trait::async_trait;
use oxy_decision::DetailRow;
use uuid::Uuid;

use super::super::detail::{DetailFilter, DetailSink, DetailStatus};
use super::super::reach::{
    Coverage, EntityScope, NOTE_AGGREGATES_HIDDEN, NOTE_AGGREGATES_UNCONFIRMED,
};
use super::super::read::{DetailQuery, DetailView, read_detail};
use super::detail_reach::run;

/// Candidates 0 (the baseline), 1 and 2 for entity `A`, honouring the filter.
struct Ranked;

#[async_trait]
impl DetailSink for Ranked {
    async fn write(&self, _: Uuid, _: Uuid, _: &[DetailRow]) -> Result<DetailStatus, String> {
        unreachable!("read only")
    }

    async fn read(&self, _: Uuid, _: Uuid, f: DetailFilter) -> Result<Vec<DetailRow>, String> {
        Ok((0..3)
            .filter(|c| f.candidate.is_none_or(|want| want as usize == *c))
            .map(|candidate| DetailRow {
                candidate,
                entity: "A".into(),
                t: 0,
                field: "state.stock".into(),
                quantiles: BTreeMap::new(),
            })
            .collect())
    }
}

async fn detail(candidate: Option<u32>, coverage: Coverage) -> DetailView {
    let q = DetailQuery {
        candidate,
        ..Default::default()
    };
    let scope = EntityScope::Within(["A".to_string()].into());
    read_detail(&Ranked, &run(), q, &scope, coverage)
        .await
        .expect("read")
}

fn candidates(view: &DetailView) -> Vec<usize> {
    view.rows.iter().map(|r| r.candidate).collect()
}

#[tokio::test]
async fn decision_detail_rank_a_caller_the_run_reaches_past_gets_the_baseline_only() {
    for (coverage, note) in [
        (Coverage::Hidden, NOTE_AGGREGATES_HIDDEN),
        (Coverage::Unconfirmed, NOTE_AGGREGATES_UNCONFIRMED),
    ] {
        let all = detail(None, coverage).await;
        assert_eq!(candidates(&all), [0], "{coverage:?}");
        let reach = all.reach.clone().unwrap_or_default();
        assert!(reach.contains(note), "{coverage:?}: {reach}");
        assert_eq!(
            all.detail_status.as_deref(),
            Some("written"),
            "{coverage:?}"
        );

        let baseline = detail(Some(0), coverage).await;
        assert_eq!(candidates(&baseline), [0], "{coverage:?}");
        for asked in [1, 2, 7] {
            let other = detail(Some(asked), coverage).await;
            assert!(other.rows.is_empty(), "{coverage:?}: candidate {asked}");
            let reach = other.reach.unwrap_or_default();
            assert!(reach.contains(note), "{coverage:?}: {reach}");
        }
    }
}

#[tokio::test]
async fn decision_detail_rank_a_covering_caller_sees_every_candidate_unchanged() {
    let all = detail(None, Coverage::Shown).await;
    assert_eq!(candidates(&all), [0, 1, 2]);
    assert_eq!(all.detail_status.as_deref(), Some("written: 3 rows"));
    assert_eq!(candidates(&detail(Some(2), Coverage::Shown).await), [2]);
    let reach = all.reach.unwrap_or_default();
    assert!(!reach.contains(NOTE_AGGREGATES_HIDDEN), "{reach}");
}
