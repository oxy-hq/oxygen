//! In-memory port fakes (design §12.5): the executable statement of each port's contract.
//! `ports::contract` runs over them; Tasks 6–11 build their fake stacks from them.

mod clock;
mod control;
mod ledger;
mod module;
mod select;
mod semantic;
mod store;
mod store_read;

pub(crate) use clock::FakeClock;
pub(crate) use control::{FakeDefinitions, FakeEffects, FakeRegistry};
pub(crate) use ledger::FakeLedger;
pub(crate) use module::FakeModule;
pub(crate) use semantic::FakeSemantic;
pub(crate) use store::{Appended, FakeStore};
