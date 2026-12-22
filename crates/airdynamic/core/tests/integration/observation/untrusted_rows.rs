//! Rows L1 indexes by position are checked first: a module's `derive` output and a semantic
//! read are untrusted, so a short column or a repeated (entity, t) is an error, not a panic
//! or two rows for one key.

use super::*;
use oxy_airdynamic::error::KernelError;
use oxy_airdynamic::run_error::RunError;

/// A module whose `derive` returns `f(rows)`; every other export is [`FakeModule`]'s.
struct Deriving(fn(StageRows) -> StageRows);

#[async_trait::async_trait]
impl WorldModuleRunner for Deriving {
    async fn derive(&self, _: &ModuleCall<'_>, rows: StageRows) -> Result<StageRows, PortError> {
        Ok((self.0)(rows))
    }
    async fn observe(
        &self,
        c: &ModuleCall<'_>,
        rows: &StageRows,
        aux: Option<&StageRows>,
    ) -> Result<ObservedRows, PortError> {
        FakeModule.observe(c, rows, aux).await
    }
    async fn events(&self, c: &ModuleCall<'_>, rows: &StageRows) -> Result<EventBatch, PortError> {
        FakeModule.events(c, rows).await
    }
    async fn ingest(
        &self,
        c: &ModuleCall<'_>,
        producer: &str,
        rows: &StageRows,
    ) -> Result<ProducerRows, PortError> {
        FakeModule.ingest(c, producer, rows).await
    }
}

async fn try_observe(p: &Ports) -> Result<L1Out, RunError> {
    let (def, b) = (world(), build());
    let prior = Prior::default();
    let w = default_window();
    let c = L1Call {
        params: &Default::default(),
        workspace_id: WS,
        world: &def,
        build: &b,
        window: &w,
        prior: &prior,
        now_us: NOW,
    };
    observe(p, &c).await
}

fn two_days() -> Arc<FakeSemantic> {
    semantic_with(&[day("A", D, Some(1.0)), day("A", D + 1, Some(2.0))])
}

fn is_shape_error(r: Result<L1Out, RunError>) -> bool {
    matches!(
        r,
        Err(RunError::Kernel(
            KernelError::Shape { .. } | KernelError::InvalidRow { .. }
        ))
    )
}

#[tokio::test]
async fn derive_with_more_t_than_entity_is_an_error() {
    let module = Deriving(|mut r| {
        r.entity.pop();
        r
    });
    let p = ports(two_days(), Arc::new(module));
    assert!(is_shape_error(try_observe(&p).await));
}

#[tokio::test]
async fn derive_with_a_short_column_is_an_error() {
    let module = Deriving(|mut r| {
        if let Some(Column::F64(v)) = r.columns.get_mut("sales.units") {
            v.pop();
        }
        r
    });
    let p = ports(two_days(), Arc::new(module));
    assert!(is_shape_error(try_observe(&p).await));
}

#[tokio::test]
async fn derive_repeating_an_entity_and_t_is_an_error() {
    let module = Deriving(|mut r| {
        if r.t.len() < 2 {
            return r;
        }
        r.entity.push(r.entity[1].clone());
        r.t.push(r.t[1]);
        for c in r.columns.values_mut() {
            match c {
                Column::F64(v) => v.push(v[1]),
                Column::I64(v) => v.push(v[1]),
                Column::Str(v) => v.push(v[1].clone()),
            }
        }
        r
    });
    let p = ports(two_days(), Arc::new(module));
    assert!(is_shape_error(try_observe(&p).await));
}

#[tokio::test]
async fn semantic_read_repeating_an_entity_and_t_is_an_error() {
    let sem = semantic_with(&[day("A", D, Some(1.0)), day("A", D, Some(2.0))]);
    let p = ports(sem, fake());
    assert!(is_shape_error(try_observe(&p).await));
}
