use oxy_custom_apps::storage::mail_senders;
use oxy_custom_apps_runtime::mail_intake::Verdicts;

use super::*;

/// The object store on a scratch directory, no bucket.
fn use_a_scratch_object_store() {
    let dir = std::env::temp_dir().join(format!("oxy-mail-senders-{}", Uuid::new_v4()));
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
        std::env::set_var("OXY_STATE_DIR", dir);
    }
}

async fn judge(app: Uuid, from: &str, manifest: &[String]) -> Decision {
    let environment = AppEnvironment::Staging;
    let allowed = allowed_senders((app, &environment), Some(from), manifest)
        .await
        .expect("the store answers");
    let sender = Sender {
        from: Some(from),
        ambiguous: false,
        is_member: false,
    };
    policy::decide(&Verdicts::default(), sender, &allowed)
}

#[tokio::test]
async fn an_added_sender_is_delivered_until_it_is_removed() {
    use_a_scratch_object_store();
    let app = Uuid::new_v4();
    let env = AppEnvironment::Staging;
    let manifest = vec!["*@costco.com".to_string()];
    let held = Decision::Hold(HoldReason::SenderNotAllowed);

    assert_eq!(
        judge(app, "pat@costco.com", &manifest).await,
        Decision::Deliver
    );
    assert_eq!(judge(app, "ap@vendor.com", &manifest).await, held);

    mail_senders::add(app, &env, "ap@vendor.com", Uuid::new_v4())
        .await
        .unwrap();
    mail_senders::add(app, &env, "*@food.example", Uuid::new_v4())
        .await
        .unwrap();
    assert_eq!(
        judge(app, "AP@Vendor.com", &manifest).await,
        Decision::Deliver
    );
    assert_eq!(
        judge(app, "any@Food.example", &manifest).await,
        Decision::Deliver
    );
    assert_eq!(judge(app, "other@vendor.com", &manifest).await, held);

    mail_senders::remove(app, &env, mail_senders::sender_id("ap@vendor.com"))
        .await
        .unwrap();
    assert_eq!(judge(app, "ap@vendor.com", &manifest).await, held);
}
