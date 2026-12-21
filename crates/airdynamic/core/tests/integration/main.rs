#[test]
fn kernel_version_is_set() {
    assert!(!oxy_airdynamic::KERNEL_VERSION.is_empty());
}

mod attribute;
mod batch;
mod checks;
mod cusum;
mod dist;
mod error;
mod fakes;
mod grain;
mod group;
mod lag1;
mod migration;
mod normal;
mod observation;
mod ports;
mod prediction;
mod reference;
mod route;
mod run;
mod score;
mod scoring;
mod support;
mod sweep;
mod world_run;
