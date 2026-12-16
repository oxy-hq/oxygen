//! The semantic model: one `StageRows` per measure set, cut to the query's `[from, to]`.

use oxy_airdynamic::ports::PortError;
use oxy_airdynamic::ports::semantic::{Column, RowQuery, SemanticReader, StageRows};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type MeasureSet = BTreeSet<String>;

/// Serves the rows set for a query's measure set (order-insensitive), keeping those with
/// `t ∈ [from, to]`; an unknown set gets no rows. [`FakeSemantic::set`] may change the rows
/// between runs (a restatement).
#[derive(Default)]
pub(crate) struct FakeSemantic {
    rows: Mutex<BTreeMap<MeasureSet, StageRows>>,
    queries: AtomicUsize,
}

impl FakeSemantic {
    pub(crate) fn set(&self, measures: &[&str], rows: StageRows) {
        let key = measures.iter().map(|m| m.to_string()).collect();
        self.rows.lock().unwrap().insert(key, rows);
    }
    pub(crate) fn queries(&self) -> usize {
        self.queries.load(Ordering::SeqCst)
    }
}

fn take(c: &Column, keep: &[usize]) -> Column {
    match c {
        Column::F64(v) => Column::F64(keep.iter().map(|&i| v[i]).collect()),
        Column::I64(v) => Column::I64(keep.iter().map(|&i| v[i]).collect()),
        Column::Str(v) => Column::Str(keep.iter().map(|&i| v[i].clone()).collect()),
    }
}

#[async_trait::async_trait]
impl SemanticReader for FakeSemantic {
    async fn rows(&self, q: &RowQuery) -> Result<StageRows, PortError> {
        self.queries.fetch_add(1, Ordering::SeqCst);
        let key: MeasureSet = q.measures.iter().cloned().collect();
        let all = self.rows.lock().unwrap().get(&key).cloned();
        let Some(all) = all else {
            return Ok(StageRows::default());
        };
        let keep: Vec<usize> = (0..all.t.len())
            .filter(|&i| all.t[i] >= q.from && all.t[i] <= q.to)
            .collect();
        Ok(StageRows {
            entity: keep.iter().map(|&i| all.entity[i].clone()).collect(),
            t: keep.iter().map(|&i| all.t[i]).collect(),
            columns: all
                .columns
                .iter()
                .map(|(name, c)| (name.clone(), take(c, &keep)))
                .collect(),
        })
    }
}
