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
mod group;
mod lag1;
mod normal;
mod reference;
mod score;
mod support;
mod sweep;
