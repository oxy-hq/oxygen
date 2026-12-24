//! Files that go with a call (`ctx.apps.call(app, fn, body, { files })`): each
//! is copied from the caller's storage into the callee's, under a prefix naming
//! the caller, and the callee finds them in `ctx.caller.files`.
//!
//! The rule most of these hold to is what a refused call leaves: nothing. So
//! each refusal is asked with a file that could have been copied, and the
//! callee's storage is listed after it. [`super::files_send`] does the same for
//! a send.
//!
//! Storage is whatever the run has: the filesystem store, or the object store
//! where CI sets a bucket. So it is only read through the storage functions.

use oxy_api_custom_apps::custom_apps_storage::{self as storage, PutOptions, RetentionPolicy};
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::custom_apps_planes::storage::Silo;
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter};
use serde_json::{Value, json};
use uuid::Uuid;

use super::{CALLER_JS, answer, function, writer_for};
use crate::app_events_delivery::{Fx, publish_app, with_fx};
use crate::custom_app_functions_fixture::{FunctionSpec, invocations};
use crate::staging_functions::{data, make_guest_staff, staging_host};

/// Reads every file it was handed through its own `ctx.storage`.
const TAKE_JS: &str = r#"
export default async (req, ctx) => {
  const files = ctx.caller.files ?? null;
  const texts = [];
  for (const file of files ?? []) texts.push((await ctx.storage.get(file.key))?.body ?? null);
  return Response.json({ files, texts, named: "files" in ctx.caller, body: JSON.parse(req.body) });
};
"#;

/// Reads one key of its own storage.
const READ_JS: &str = r#"
export default async (req, ctx) => {
  try {
    return Response.json({ got: (await ctx.storage.get(JSON.parse(req.body).key))?.body ?? null });
  } catch (e) {
    return Response.json({ err: e.message });
  }
};
"#;

/// What the callee's functions declare: callable, and able to read storage.
pub(super) fn takes_files() -> Value {
    json!({ "callable": true, "timeoutSeconds": 20, "storage": { "read": true } })
}

fn reads() -> Value {
    json!({ "timeoutSeconds": 30, "storage": { "read": true } })
}

/// A callee and the caller that declares every function of it, published in one
/// org.
pub(super) struct Pair {
    pub callee: String,
    pub callee_id: Uuid,
    pub caller: String,
    pub caller_id: Uuid,
}

/// `callee`'s functions and its manifest's other keys, and what the caller's
/// two functions run: `go`, which may read its storage, and `blind`, which may
/// not. The callee's `unlisted` is one the caller does not declare.
pub(super) async fn pair(
    fx: &Fx,
    functions: &[FunctionSpec],
    extra: Value,
    caller_js: &'static str,
) -> Pair {
    let (callee, caller) = (format!("callee-{}", fx.tag), format!("caller-{}", fx.tag));
    for slug in [&callee, &caller] {
        writer_for(fx, slug).await;
    }
    let callee_id = publish_app(&fx.t, &callee, fx.workspace, "1", functions, extra).await;
    let mut calls: Vec<&str> = functions.iter().map(|f| f.name).collect();
    calls.retain(|name| *name != "unlisted");
    calls.push("missing");
    let caller_id = publish_app(
        &fx.t,
        &caller,
        fx.workspace,
        "1",
        &[
            function("go", reads(), caller_js),
            function("blind", json!({}), caller_js),
            function("read", reads(), READ_JS),
        ],
        json!({ "calls": { callee.clone(): calls, caller.clone(): ["go"] } }),
    )
    .await;
    Pair {
        callee,
        callee_id,
        caller,
        caller_id,
    }
}

/// Put `body` at `pathname` in `app`'s storage of `environment`; its key.
pub(super) async fn put_in(
    app: Uuid,
    environment: &AppEnvironment,
    pathname: &str,
    body: &[u8],
) -> String {
    let opts = PutOptions {
        allow_overwrite: true,
        ..Default::default()
    };
    let silo = Silo::for_environment(app, environment);
    storage::put(
        &silo,
        pathname,
        body.to_vec(),
        opts,
        &RetentionPolicy::default(),
    )
    .await
    .expect("put")
    .key
}

pub(super) async fn put(app: Uuid, pathname: &str, body: &[u8]) -> String {
    put_in(app, &AppEnvironment::Production, pathname, body).await
}

/// Every key `app` holds in `environment`.
pub(super) async fn keys_in(app: Uuid, environment: &AppEnvironment) -> Vec<String> {
    let silo = Silo::for_environment(app, environment);
    let page = storage::list(&silo, None, Some(1000), None).await;
    let page = page.expect("list");
    page.objects.into_iter().map(|o| o.key).collect()
}

pub(super) async fn keys(app: Uuid) -> Vec<String> {
    keys_in(app, &AppEnvironment::Production).await
}

pub(super) async fn bytes(app: Uuid, key: &str) -> Vec<u8> {
    let silo = Silo::for_environment(app, &AppEnvironment::Production);
    let found = storage::get(&silo, key).await.expect("get");
    found.unwrap_or_else(|| panic!("nothing at {key}")).0
}

/// Whether nobody may open `app` without being given it, and the guest is no
/// admin who could: `Action::AppCall` refuses them.
pub(super) async fn close_to_the_guest(fx: &Fx, app: Uuid) {
    let db = &fx.t.db;
    let mut row: entity::apps::ActiveModel = entity::apps::Entity::find_by_id(app)
        .one(db)
        .await
        .unwrap()
        .expect("the app")
        .into();
    row.visibility = Set("members".into());
    row.update(db).await.expect("restrict the app");
    let mut member: entity::org_members::ActiveModel = entity::org_members::Entity::find()
        .filter(entity::org_members::Column::OrgId.eq(fx.t.org_id))
        .filter(entity::org_members::Column::UserId.eq(fx.t.guest_id))
        .one(db)
        .await
        .unwrap()
        .expect("the guest is a member")
        .into();
    member.role = Set(entity::org_members::OrgRole::Member);
    member.update(db).await.expect("make the guest a member");
}

impl Pair {
    /// `go` calls the callee's `f` with `files`; the answer or the error.
    async fn call(&self, fx: &Fx, f: &str, files: Value) -> Value {
        self.call_from(fx, "go", f, files).await
    }

    async fn call_from(&self, fx: &Fx, from: &str, f: &str, files: Value) -> Value {
        let body =
            json!({ "app": self.callee, "fn": f, "body": { "n": 1 }, "opts": { "files": files } });
        answer(&fx.t.org_slug, &self.caller, from, body).await
    }

    /// The error's kind and message, after checking that the callee holds
    /// nothing and never ran.
    pub(super) async fn refused(&self, fx: &Fx, f: &str, got: &Value) -> (String, String) {
        assert_eq!(keys(self.callee_id).await, Vec::<String>::new(), "{got}");
        let ran = invocations(&fx.t.db, self.callee_id, f).await;
        assert!(ran.is_empty(), "{f} ran: {ran:?}");
        let text = |field: &str| {
            let text = got["err"][field].as_str();
            text.unwrap_or_else(|| panic!("no error: {got}"))
                .to_string()
        };
        (text("kind"), text("message"))
    }
}

/// The road the feature is for: two files of one mail, one of them binary, are
/// the callee's to read, by the names they had, and neither app gained the
/// other's storage.
#[tokio::test]
async fn a_calls_files_are_the_callees_to_read() {
    with_fx(|fx| async move {
        let p = pair(
            &fx,
            &[function("take", takes_files(), TAKE_JS)],
            json!({}),
            CALLER_JS,
        )
        .await;
        let text = put(p.caller_id, "mail/1/note.txt", "tổng: 12".as_bytes()).await;
        let binary: Vec<u8> = (0..=255).collect();
        let pdf = put(p.caller_id, "mail/2/a.pdf", &binary).await;
        let got = p.call(&fx, "take", json!([text, pdf])).await;
        let ok = &got["ok"];
        assert_eq!(ok["body"], json!({ "n": 1 }), "{got}");
        let files = ok["files"].as_array().expect("files");
        let prefix = format!("customer-app-storage/{}/from/{}/", p.callee_id, p.caller);
        let keys_told: Vec<&str> = files.iter().map(|f| f["key"].as_str().unwrap()).collect();
        assert!(keys_told.iter().all(|k| k.starts_with(&prefix)), "{got}");
        assert!(keys_told[0].ends_with("/1-note.txt"), "{got}");
        assert!(keys_told[1].ends_with("/2-a.pdf"), "{got}");
        assert_eq!(files[0]["name"], "note.txt");
        assert_eq!(files[1]["name"], "a.pdf");
        assert_eq!(files[1]["contentType"], "application/pdf");
        assert_eq!(
            (&files[0]["size"], &files[1]["size"]),
            (&json!(10), &json!(256))
        );
        assert_eq!(ok["texts"][0], "tổng: 12", "read by its own ctx.storage");
        assert_eq!(bytes(p.callee_id, keys_told[1]).await, binary);
        // The caller's own are still there, and still its own.
        assert_eq!(bytes(p.caller_id, &pdf).await, binary);
        assert_eq!(keys(p.caller_id).await.len(), 2);
        let peek = json!({ "key": keys_told[0] });
        let peek = answer(&fx.t.org_slug, &p.caller, "read", peek).await;
        assert!(
            peek["err"].is_string(),
            "the caller cannot read the copy: {peek}"
        );
        // A second call is a handoff of its own.
        p.call(&fx, "take", json!([text])).await;
        assert_eq!(keys(p.callee_id).await.len(), 3);
    })
    .await;
}

/// No files, an empty list and a call from before files existed are one thing:
/// the callee is told of none, and nothing is written.
#[tokio::test]
async fn a_call_without_files_is_the_call_it_was() {
    with_fx(|fx| async move {
        // A callee that could not take files, and a caller that has none to
        // read: neither is asked.
        let functions = [function(
            "take",
            json!({ "callable": true, "timeoutSeconds": 5 }),
            TAKE_JS,
        )];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        for files in [json!(null), json!([])] {
            let got = p.call_from(&fx, "blind", "take", files).await;
            assert_eq!(got["ok"]["named"], false, "no `files` key at all: {got}");
            assert_eq!(got["ok"]["body"], json!({ "n": 1 }), "{got}");
        }
        assert_eq!(keys(p.callee_id).await, Vec::<String>::new());
    })
    .await;
}

/// Odd names arrive: the key is safe, the name is the one the file had, and
/// two files of one name are two files.
#[tokio::test]
async fn odd_names_arrive_and_never_collide() {
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let long = format!("{}.pdf", "x".repeat(110));
        let (mut named, mut given) = (Vec::new(), Vec::new());
        for (path, body) in [
            ("a/bill.pdf", "one"),
            ("b/bill.pdf", "two"),
            ("c/hóa đơn №5 (final).pdf", "three"),
            ("d/..bill..pdf", "four"),
            (long.as_str(), "five"),
        ] {
            named.push(put(p.caller_id, path, body.as_bytes()).await);
            given.push(path.rsplit('/').next().unwrap().to_string());
        }
        let got = p.call(&fx, "take", json!(named)).await;
        assert_eq!(
            got["ok"]["texts"],
            json!(["one", "two", "three", "four", "five"]),
            "{got}"
        );
        for (file, name) in got["ok"]["files"].as_array().unwrap().iter().zip(&given) {
            assert_eq!(file["name"], json!(name), "{file}");
        }
        assert_eq!(keys(p.callee_id).await.len(), 5);
        // The same key named twice is two copies too.
        let got = p.call(&fx, "take", json!([named[0], named[0]])).await;
        assert_eq!(got["ok"]["texts"], json!(["one", "one"]), "{got}");
    })
    .await;
}

/// A file the caller's storage holds under a safe key still arrives by the name
/// it was written with.
#[tokio::test]
async fn a_called_function_sees_the_files_own_name() {
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let key = put(p.caller_id, "mail/1/statement december.pdf", b"pdf").await;
        assert!(key.ends_with("/statement_december.pdf"), "{key}");
        // A copy in another folder keeps it; one under another name is renamed.
        let silo = Silo::for_environment(p.caller_id, &AppEnvironment::Production);
        let mut named = vec![key];
        for to in ["old/statement_december.pdf", "old/renamed.pdf"] {
            let copy = storage::copy(&silo, &named[0], to, false).await;
            named.push(copy.expect("copied").key);
        }
        let got = p.call(&fx, "take", json!(named)).await;
        let files = got["ok"]["files"].as_array().expect("files");
        let names: Vec<&Value> = files.iter().map(|f| &f["name"]).collect();
        let own = "statement december.pdf";
        assert_eq!(names, [own, own, "renamed.pdf"], "{got}");
        assert!(files.iter().all(|f| f["contentType"] == "application/pdf"));
    })
    .await;
}

/// Everything that refuses a call without files refuses it with them, and what
/// a handoff asks besides is asked before the first copy.
#[tokio::test]
async fn a_refused_call_copies_nothing() {
    with_fx(|fx| async move {
        let deaf = json!({ "callable": true, "storage": { "write": true } });
        let private = json!({ "storage": { "read": true } });
        let functions = [
            function("take", takes_files(), TAKE_JS),
            function("deaf", deaf, TAKE_JS),
            function("private", private, TAKE_JS),
            function("unlisted", takes_files(), TAKE_JS),
        ];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let good = put(p.caller_id, "a.txt", b"a").await;
        let ask = |f: &'static str| p.call(&fx, f, json!([good]));

        let blind = p.call_from(&fx, "blind", "take", json!([good])).await;
        assert_eq!(keys(p.callee_id).await, Vec::<String>::new(), "{blind}");
        assert!(
            blind["err"]["message"]
                .as_str()
                .unwrap()
                .contains("StorageCapabilityMissing"),
            "{blind}"
        );

        let (kind, text) = p.refused(&fx, "deaf", &ask("deaf").await).await;
        assert_eq!(kind, "refused", "{text}");
        assert!(text.contains("does not declare `storage.read`"), "{text}");
        let (kind, text) = p.refused(&fx, "private", &ask("private").await).await;
        assert_eq!(kind, "not_callable", "{text}");
        let (kind, text) = p.refused(&fx, "missing", &ask("missing").await).await;
        assert_eq!(kind, "not_found", "{text}");
        let (kind, text) = p.refused(&fx, "unlisted", &ask("unlisted").await).await;
        assert_eq!(kind, "refused", "{text}");
        assert!(text.contains("does not declare a call"), "{text}");

        // A cycle: `go` calling itself.
        let myself = json!({ "app": p.caller, "fn": "go", "opts": { "files": [good] } });
        let cycle = answer(&fx.t.org_slug, &p.caller, "go", myself).await;
        assert_eq!(cycle["err"]["kind"], "cycle", "{cycle}");
        assert_eq!(keys(p.caller_id).await, vec![good.clone()]);

        // Last: the control, then the same call by a person who may not open
        // the app.
        let control = p.call(&fx, "take", json!([good])).await;
        assert_eq!(control["ok"]["texts"], json!(["a"]), "{control}");
        assert_eq!(keys(p.callee_id).await.len(), 1);
    })
    .await;
}

/// `Action::AppCall` is asked of the person first, so a call they may not make
/// writes nothing into the app they may not open.
#[tokio::test]
async fn a_person_who_may_not_open_the_callee_copies_nothing_into_it() {
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let good = put(p.caller_id, "a.txt", b"a").await;
        close_to_the_guest(&fx, p.callee_id).await;
        let got = p.call(&fx, "take", json!([good])).await;
        let (kind, text) = p.refused(&fx, "take", &got).await;
        assert_eq!(kind, "refused", "{text}");
        assert!(text.contains("may not open"), "{text}");
    })
    .await;
}

/// A key is resolved as `ctx.storage.get` resolves it: this app's, in this
/// environment, and there. One that is not refuses the whole call, the files
/// beside it included.
#[tokio::test]
async fn a_key_that_is_not_the_callers_copies_nothing() {
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let good = put(p.caller_id, "a.txt", b"a").await;
        let other = publish_app(
            &fx.t,
            &format!("other-{}", fx.tag),
            fx.workspace,
            "1",
            &[],
            json!({}),
        )
        .await;
        let theirs = put(other, "secret.txt", b"secret").await;
        let staged = put_in(p.caller_id, &AppEnvironment::Staging, "b.txt", b"b").await;
        let silo = format!("customer-app-storage/{}", p.caller_id);
        for (bad, why) in [
            (theirs.clone(), "another app's"),
            (staged, "another environment's"),
            (format!("{silo}/../{other}/secret.txt"), "`..`"),
            (format!("{silo}/nothing.txt"), "a missing one"),
            ("a.txt".to_string(), "a pathname, not a key"),
        ] {
            let got = p.call(&fx, "take", json!([good, bad])).await;
            let (kind, text) = p.refused(&fx, "take", &got).await;
            assert_eq!(kind, "refused", "{why}: {text}");
            assert!(text.contains("the files were not sent"), "{why}: {text}");
        }
        for bad in [json!("a.txt"), json!([1]), json!([good, ""]), json!({})] {
            let got = p.call(&fx, "take", bad).await;
            let (kind, text) = p.refused(&fx, "take", &got).await;
            assert_eq!(kind, "refused");
            assert!(text.contains("list of storage keys"), "{text}");
        }
    })
    .await;
}

/// The two limits of one call, each named by its refusal.
#[tokio::test]
async fn too_many_files_or_bytes_copy_nothing() {
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let small = put(p.caller_id, "a.txt", b"a").await;
        let got = p.call(&fx, "take", json!(vec![&small; 21])).await;
        let (kind, text) = p.refused(&fx, "take", &got).await;
        assert_eq!(kind, "refused");
        assert!(text.contains("at most 20 files"), "{text}");
        let six = put(p.caller_id, "big.bin", &vec![7; 6 * 1024 * 1024]).await;
        let got = p.call(&fx, "take", json!(vec![&six; 9])).await;
        let (kind, text) = p.refused(&fx, "take", &got).await;
        assert_eq!(kind, "refused");
        assert!(text.contains("50 MiB"), "{text}");
        let got = p.call(&fx, "take", json!(vec![&small; 20])).await;
        assert_eq!(
            got["ok"]["files"].as_array().map(Vec::len),
            Some(20),
            "{got}"
        );
    })
    .await;
}

/// Files count toward the org's storage quota as the callee's own writes do.
#[tokio::test]
async fn an_org_over_its_quota_is_handed_nothing() {
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("OXY_CUSTOMER_APPS_STORAGE_SOFT_LIMIT_BYTES", "1000");
        std::env::set_var("OXY_CUSTOMER_APPS_STORAGE_HARD_LIMIT_BYTES", "2000");
    }
    with_fx(|fx| async move {
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let good = put(p.caller_id, "a.txt", b"a").await;
        let usage = |bytes: i64| entity::app_storage_usage::ActiveModel {
            app_id: Set(p.caller_id),
            org_id: Set(fx.t.org_id),
            bytes: Set(bytes),
            object_count: Set(1),
            untagged_bytes: Set(0),
            untagged_object_count: Set(0),
            prefix_breakdown: Set(Some(json!({ "mail/": { "bytes": bytes, "objects": 1 } }))),
            measured_at: Set(chrono::Utc::now().into()),
            measure_status: Set("ok".into()),
            measure_detail: Set(None),
        };
        usage(50_000).insert(&fx.t.db).await.expect("a usage row");
        let got = p.call(&fx, "take", json!([good])).await;
        let (kind, text) = p.refused(&fx, "take", &got).await;
        assert_eq!(kind, "refused", "{text}");
        assert!(text.contains("storage quota exceeded"), "{text}");
        usage(10).update(&fx.t.db).await.expect("room again");
        let got = p.call(&fx, "take", json!([good])).await;
        assert_eq!(got["ok"]["texts"], json!(["a"]), "{got}");
    })
    .await;
}

/// Off production: the callee's copy lands in its storage of the same
/// environment, held to that environment's cap, and a key production holds is
/// read as `ctx.storage.copy` reads it there.
#[tokio::test]
async fn a_staging_call_hands_files_to_stagings_storage() {
    // SAFETY: nextest runs each test in its own process.
    unsafe { std::env::set_var("OXY_CUSTOMER_APPS_STORAGE_ENVIRONMENT_MAX_BYTES", "16") };
    with_fx(|fx| async move {
        make_guest_staff();
        let functions = [function("take", takes_files(), TAKE_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let prod = put(p.caller_id, "a.txt", b"from production").await;
        let host = staging_host(&fx.t, &p.caller);
        let ask = |files: Value| {
            let body = json!({ "app": p.callee, "fn": "take", "opts": { "files": files } });
            crate::staging_function_homes::call(&fx.t, &p.caller, "go", &host, body)
        };
        let got = ask(json!([prod])).await;
        let ok = &data(&got)["ok"];
        assert_eq!(ok["texts"], json!(["from production"]), "{}", got.raw);
        let staged = keys_in(p.callee_id, &AppEnvironment::Staging).await;
        assert_eq!(json!(staged), json!([ok["files"][0]["key"]]));
        assert!(staged[0].contains("~staging/from/"), "{staged:?}");
        assert_eq!(keys(p.callee_id).await, Vec::<String>::new());

        // 15 bytes are there: 15 more are past the 16 this environment may hold.
        let got = ask(json!([prod])).await;
        let message = data(&got)["err"]["message"].to_string();
        assert!(
            message.contains("environment's storage is full"),
            "{message}"
        );
        assert_eq!(keys_in(p.callee_id, &AppEnvironment::Staging).await, staged);
    })
    .await;
}

/// An object store that has every object it is asked for, three bytes long, and
/// takes every copy; what it was sent is read back from it.
async fn mock_store() -> wiremock::MockServer {
    use wiremock::matchers::method;
    use wiremock::{Mock, ResponseTemplate};
    let server = wiremock::MockServer::start().await;
    let copied = "<CopyObjectResult><ETag>\"e\"</ETag>\
                  <LastModified>2026-12-01T00:00:00.000Z</LastModified></CopyObjectResult>";
    for (verb, body, kind) in [
        ("HEAD", "abc", "application/pdf"),
        ("PUT", copied, "application/xml"),
    ] {
        let answer = ResponseTemplate::new(200).set_body_raw(body, kind);
        let mock = Mock::given(method(verb)).respond_with(answer);
        mock.mount(&server).await;
    }
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::set_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET", "assets");
        std::env::set_var("AWS_ENDPOINT_URL", server.uri());
        std::env::set_var("AWS_ACCESS_KEY_ID", "test");
        std::env::set_var("AWS_SECRET_ACCESS_KEY", "test");
        std::env::set_var("AWS_REGION", "us-east-1");
        std::env::set_var("AWS_CONFIG_FILE", "/nonexistent/oxy-files-test");
        std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", "/nonexistent/oxy-files-test");
    }
    server
}

/// The copies are kept by the callee's own `storage.retention`, never by the
/// tag the caller's object carried; and the store copies them itself, so no
/// byte is read here.
#[tokio::test]
async fn the_copies_take_the_callees_retention() {
    with_fx(|fx| async move {
        const OK_JS: &str = "export default async () => Response.json({});";
        let functions = [function("take", takes_files(), OK_JS)];
        let rules = json!([{ "prefix": "from/", "expireAfter": "30d" }]);
        let extra = json!({ "storage": { "retention": rules } });
        let kept = pair(&fx, &functions, extra, CALLER_JS).await;
        let store = mock_store().await;
        let source = format!("customer-app-storage/{}/mail/a.pdf", kept.caller_id);
        let got = kept.call(&fx, "take", json!([source])).await;
        assert_eq!(got["ok"], json!({}), "{got}");
        let sent = store.received_requests().await.unwrap_or_default();
        let copies: Vec<_> = sent.iter().filter(|r| r.method.as_str() == "PUT").collect();
        assert_eq!(copies.len(), 1, "{sent:?}");
        let header = |name: &str| {
            let value = copies[0].headers.get(name);
            value.map(|v| v.to_str().unwrap().to_string())
        };
        assert_eq!(
            header("x-amz-copy-source"),
            Some(format!("assets/{source}"))
        );
        assert_eq!(
            header("x-amz-tagging-directive").as_deref(),
            Some("REPLACE")
        );
        assert_eq!(header("x-amz-tagging").as_deref(), Some("oxy-ttl=30d"));
        assert!(!sent.iter().any(|r| r.method.as_str() == "GET"), "{sent:?}");
    })
    .await;
}

/// A callee that ran and failed keeps its files: it may have noted a key.
#[tokio::test]
async fn a_callee_that_ran_owns_its_files() {
    with_fx(|fx| async move {
        const THROWS_JS: &str = "export default async () => { throw new Error('no'); };";
        let functions = [function("take", takes_files(), THROWS_JS)];
        let p = pair(&fx, &functions, json!({}), CALLER_JS).await;
        let good = put(p.caller_id, "a.txt", b"a").await;
        let got = p.call(&fx, "take", json!([good])).await;
        assert_eq!(got["err"]["kind"], "failed", "{got}");
        assert_eq!(keys(p.callee_id).await.len(), 1);
    })
    .await;
}
