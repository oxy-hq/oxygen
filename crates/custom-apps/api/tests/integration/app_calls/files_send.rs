//! Files that go with a send (`ctx.apps.send(app, fn, body, { files })`): copied
//! when it is sent, told to the callee when it is delivered.
//!
//! Between the two they are a list in the org's OLTP store, which the sending
//! app can write. So half of these forge a row the relay takes (its MAC is the
//! host's, as a host bug would leave it) and ask that the delivery refuses the
//! list: the function never runs on a file that is not this sender's to give.

use oxy_custom_apps_data::events::sent_files::{SentWith, seal};
use oxy_custom_apps_data::events::{event_id, qualified_type};
use oxy_server::custom_apps_data_door::app_events::relay::relay_once;
use oxy_shared::custom_app_environment::AppEnvironment;
use oxy_shared::custom_apps_planes::storage::Silo;
use oxy_shared::custom_apps_planes::storage::handoff::{HandedFile, Handoff};
use sea_orm::{ActiveModelTrait, ColumnTrait, EntityTrait, QueryFilter, Set};
use serde_json::{Value, json};
use uuid::Uuid;

use super::files::{
    Pair, bytes, close_to_the_guest, keys, keys_in, pair, put, put_in, takes_files,
};
use super::{answer, forge_with, function};
use crate::app_events_delivery::{Fx, publish_app, with_fx};
use crate::custom_app_functions_fixture::{FunctionSpec, invocations};

/// Sends to the pair its body names; answers the event id or the typed error.
const SEND_JS: &str = r#"
export default async (req, ctx) => {
  const { app, fn, body, opts } = JSON.parse(req.body);
  try {
    return Response.json(await ctx.apps.send(app, fn, body ?? null, opts));
  } catch (e) {
    return Response.json({ err: { kind: e.kind, message: e.message } });
  }
};
"#;

/// Reports what it was handed, keyed by attempt, and fails the first one.
const TAKE_JS: &str = r#"
export default async (req, ctx) => {
  const files = ctx.caller.files ?? null;
  const texts = [];
  for (const file of files ?? []) texts.push((await ctx.storage.get(file.key))?.body ?? null);
  const seen = { files, texts, named: "files" in ctx.caller, body: JSON.parse(req.body) };
  await ctx.events.publish("report", seen, { key: `seen-${ctx.delivery.attempt}` });
  return new Response("{}", { status: ctx.delivery.attempt === 1 ? 500 : 200 });
};
"#;

fn taker() -> FunctionSpec {
    let mut manifest = takes_files();
    manifest["events"] = json!({ "publish": ["report"] });
    function("take", manifest, TAKE_JS)
}

/// Give the published function `name` of `app` the `access` publish does not
/// take yet, as a build from a later server would hold it.
async fn gate(fx: &Fx, app: Uuid, name: &str) {
    use entity::app_functions::{ActiveModel, Column, Entity};
    let row = Entity::find()
        .filter(Column::AppId.eq(app))
        .filter(Column::Name.eq(name))
        .one(&fx.t.db)
        .await
        .unwrap()
        .expect("the function");
    let mut manifest = row.manifest_json.clone().expect("its entry");
    manifest["access"] = json!("admin");
    let mut row: ActiveModel = row.into();
    row.manifest_json = Set(Some(manifest));
    row.update(&fx.t.db).await.expect("gate it");
}

/// A pair whose callee has `take`, which reports what it saw.
async fn senders(fx: &Fx, more: Vec<FunctionSpec>) -> Pair {
    let functions: Vec<_> = std::iter::once(taker()).chain(more).collect();
    let extra = json!({ "events": { "report": { "schema": { "type": "object" } } } });
    pair(fx, &functions, extra, SEND_JS).await
}

/// What `from` was answered for a send to `f` with `opts`.
async fn send(fx: &Fx, p: &Pair, (from, f): (&str, &str), opts: Value) -> Value {
    let body = json!({ "app": p.callee, "fn": f, "body": { "n": 2 }, "opts": opts });
    answer(&fx.t.org_slug, &p.caller, from, body).await
}

fn sent(answer: &Value) -> Uuid {
    let id = answer["eventId"].as_str();
    id.unwrap_or_else(|| panic!("not sent: {answer}"))
        .parse()
        .unwrap()
}

/// Relay the org's production outbox; the deliveries of event `id`.
async fn relay(fx: &Fx, id: Uuid) -> Vec<entity::app_event_deliveries::Model> {
    let db = &fx.t.db;
    relay_once(db, crate::QUEUE, fx.t.org_id, "production")
        .await
        .expect("relay");
    entity::app_event_deliveries::Entity::find()
        .filter(entity::app_event_deliveries::Column::EventId.eq(id))
        .all(db)
        .await
        .unwrap()
}

/// Delete `keys` from `app`'s production storage, as its own function could.
async fn remove(app: Uuid, keys: &[String]) {
    let silo = Silo::for_environment(app, &AppEnvironment::Production);
    let removed = oxy_api_custom_apps::custom_apps_storage::delete(&silo, keys).await;
    removed.expect("delete");
}

async fn relay_error(fx: &Fx, id: Uuid) -> Option<String> {
    let event = entity::app_events::Entity::find_by_id(id)
        .one(&fx.t.db)
        .await;
    event.unwrap().expect("the event is stored").relay_error
}

/// The files wait with the send, not with the sender: the source is gone
/// before the delivery, the first attempt fails, and the second is told of the
/// same files.
#[tokio::test]
async fn a_sends_files_outlive_their_source_and_a_retry() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let source = put(p.caller_id, "mail/1/bill.pdf", b"the bill").await;
        let opts = json!({ "files": [source] });
        let id = sent(&send(&fx, &p, ("go", "take"), opts).await);
        let copies = keys(p.callee_id).await;
        let place = Handoff::new(p.callee_id, &AppEnvironment::Production, &p.caller, id);
        assert_eq!(
            copies,
            vec![place.key(1, "bill.pdf")],
            "copied when it is sent"
        );
        remove(p.caller_id, &[source]).await;

        let delivery = relay(&fx, id).await.remove(0);
        crate::app_events_delivery::failed(fx.run(&delivery).await);
        crate::app_events_delivery::completed(fx.run(&delivery).await);
        let reported = fx.reported().await;
        let seen = &reported["seen-1"];
        assert_eq!(
            seen["body"],
            json!({ "n": 2 }),
            "the sent body, no wrapper: {seen}"
        );
        assert_eq!(seen["texts"], json!(["the bill"]), "{seen}");
        let file = json!({
            "key": copies[0], "name": "bill.pdf", "contentType": "application/pdf", "size": 8,
        });
        assert_eq!(seen["files"], json!([file]), "{seen}");
        assert_eq!(seen, &reported["seen-2"], "a retry sees the same files");
        assert_eq!(keys(p.callee_id).await, copies);
    })
    .await;
}

/// The name a file was written with waits with its copy and is told at delivery,
/// the source gone by then.
#[tokio::test]
async fn a_delivered_send_sees_the_files_own_name() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let source = put(p.caller_id, "mail/1/statement december.pdf", b"pdf").await;
        let opts = json!({ "files": [source] });
        let id = sent(&send(&fx, &p, ("go", "take"), opts).await);
        remove(p.caller_id, &[source]).await;
        let delivery = relay(&fx, id).await.remove(0);
        // The first attempt fails by design; what it saw is what is read.
        fx.run(&delivery).await;
        let seen = &fx.reported().await["seen-1"];
        assert_eq!(seen["files"][0]["name"], "statement december.pdf", "{seen}");
    })
    .await;
}

/// A send without files is stored as it was before files existed, to the byte:
/// its name and its body.
#[tokio::test]
async fn a_send_without_files_is_the_send_it_was() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let (plain, empty) = (json!({ "key": "a" }), json!({ "key": "b", "files": [] }));
        // `blind` may read no storage, and is not asked to.
        let first = sent(&send(&fx, &p, ("blind", "take"), plain).await);
        let second = sent(&send(&fx, &p, ("blind", "take"), empty).await);
        let bodies = fx.reported().await;
        assert_eq!(
            (&bodies["a"], &bodies["b"]),
            (&json!({ "n": 2 }), &json!({ "n": 2 }))
        );
        let name = oxy_custom_apps::calls::send_name(&p.callee, "take", "blind");
        for (id, key) in [(first, "a"), (second, "b")] {
            let type_ = qualified_type(&p.caller, &name);
            assert_eq!(id, event_id(fx.t.org_id, "production", &type_, key));
        }
        let delivery = relay(&fx, second).await.remove(0);
        fx.run(&delivery).await;
        assert_eq!(fx.reported().await["seen-1"]["named"], false);
        assert_eq!(keys(p.callee_id).await, Vec::<String>::new());
    })
    .await;
}

/// One `key` is one send, with one set of copies: repeated while it waits (its
/// source gone meanwhile), after it was relayed, and after the callee deleted
/// what it was given.
#[tokio::test]
async fn a_repeated_send_makes_no_second_copy() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let source = put(p.caller_id, "a.txt", b"a").await;
        let opts = json!({ "key": "k", "files": [source] });
        let again = || send(&fx, &p, ("go", "take"), opts.clone());
        let id = sent(&again().await);
        let copies = keys(p.callee_id).await;
        assert_eq!(copies.len(), 1);
        remove(p.caller_id, &[source.clone()]).await;
        assert_eq!(sent(&again().await), id);
        // The file it was sent with, not the one that is there now.
        put(p.caller_id, "a.txt", b"changed").await;
        assert_eq!(sent(&again().await), id);
        assert_eq!(keys(p.callee_id).await, copies);
        assert_eq!(bytes(p.callee_id, &copies[0]).await, b"a");

        let deliveries = relay(&fx, id).await;
        assert_eq!(deliveries.len(), 1);
        fx.run(&deliveries[0]).await;
        assert_eq!(fx.reported().await["seen-1"]["texts"], json!(["a"]));
        remove(p.callee_id, &copies).await;
        assert_eq!(sent(&again().await), id, "still the one send");
        assert_eq!(
            keys(p.callee_id).await,
            Vec::<String>::new(),
            "nothing copied again"
        );
        assert_eq!(relay(&fx, id).await.len(), 1);
    })
    .await;
}

/// A `key` that sent other files is not this send: it is refused, rather than
/// answered with an event that will deliver the others.
#[tokio::test]
async fn a_key_that_sent_other_files_is_refused() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let a = put(p.caller_id, "a.txt", b"a").await;
        let b = put(p.caller_id, "b.txt", b"b").await;
        let with = |file: &String| json!({ "key": "k", "files": [file] });
        sent(&send(&fx, &p, ("go", "take"), with(&a)).await);
        let copies = keys(p.callee_id).await;
        let other = send(&fx, &p, ("go", "take"), with(&b)).await;
        assert_eq!(other["err"]["kind"], "refused", "{other}");
        let text = other["err"]["message"].as_str().unwrap();
        assert!(text.contains("already used to send other files"), "{text}");
        assert_eq!(keys(p.callee_id).await, copies);
    })
    .await;
}

/// A send that is refused leaves no copy and no event, whatever refused it.
#[tokio::test]
async fn a_refused_send_copies_nothing() {
    with_fx(|fx| async move {
        let more = vec![
            function("deaf", json!({ "callable": true }), TAKE_JS),
            function("private", json!({ "storage": { "read": true } }), TAKE_JS),
            function("unlisted", takes_files(), TAKE_JS),
            function("gated", takes_files(), TAKE_JS),
        ];
        let p = senders(&fx, more).await;
        gate(&fx, p.callee_id, "gated").await;
        let a = put(p.caller_id, "a.txt", b"a").await;
        let files = json!({ "files": [a] });
        for (who, kind, words) in [
            (
                ("go", "deaf"),
                json!("refused"),
                "does not declare `storage.read`",
            ),
            (("go", "private"), json!("not_callable"), "callable"),
            (("go", "missing"), json!("not_found"), "no such function"),
            (("go", "gated"), json!("refused"), "declares `access`"),
            (
                ("go", "unlisted"),
                json!("refused"),
                "does not declare a call",
            ),
            (("blind", "take"), Value::Null, "StorageCapabilityMissing"),
        ] {
            let got = send(&fx, &p, who, files.clone()).await;
            let text = got["err"]["message"].as_str().unwrap_or_default();
            assert!(text.contains(words), "{who:?}: {got}");
            assert_eq!(got["err"]["kind"], kind, "{who:?}: {got}");
        }
        for (opts, words) in [
            (
                json!({ "files": [a], "delaySeconds": 90_000 }),
                "delaySeconds",
            ),
            (json!({ "files": [a], "key": "" }), "key"),
            (json!({ "files": vec![&a; 21] }), "at most 20 files"),
            (
                json!({ "files": [a, format!("{a}x")] }),
                "not in this app's storage",
            ),
        ] {
            let got = send(&fx, &p, ("go", "take"), opts).await;
            let text = got["err"]["message"].as_str().unwrap_or_default();
            assert!(text.contains(words), "{got}");
        }
        // A body that fits an event alone, and not with the list beside it.
        let body =
            json!({ "app": p.callee, "fn": "take", "body": "x".repeat(65_400), "opts": files });
        let got = answer(&fx.t.org_slug, &p.caller, "go", body).await;
        assert!(
            got["err"]["message"]
                .as_str()
                .unwrap()
                .contains("list of its files"),
            "{got}"
        );

        close_to_the_guest(&fx, p.callee_id).await;
        let got = send(&fx, &p, ("go", "take"), files).await;
        assert!(
            got["err"]["message"]
                .as_str()
                .unwrap()
                .contains("may not open"),
            "{got}"
        );

        assert_eq!(keys(p.callee_id).await, Vec::<String>::new());
        assert!(fx.reported().await.is_empty(), "no event was written");
    })
    .await;
}

/// The copies are the last thing before the row: a send that passed every check
/// on its target and cannot be queued (its app has no outbox writer) made none.
#[tokio::test]
async fn a_send_that_cannot_be_queued_copies_nothing() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let mute = format!("mute-{}", fx.tag);
        let go = function("go", json!({ "storage": { "read": true } }), SEND_JS);
        let calls = json!({ "calls": { p.callee.clone(): ["take"] } });
        let mute_id = publish_app(&fx.t, &mute, fx.workspace, "1", &[go], calls).await;
        let a = put(mute_id, "a.txt", b"a").await;
        let body = json!({ "app": p.callee, "fn": "take", "opts": { "files": [a] } });
        let got = answer(&fx.t.org_slug, &mute, "go", body).await;
        let text = got["err"]["message"].as_str().unwrap_or_default();
        assert!(text.contains("writer"), "{got}");
        assert_eq!(keys(p.callee_id).await, Vec::<String>::new());
    })
    .await;
}

/// The relay asks again what the send asked: a row to a function that could
/// not read the files is stored with its reason and delivered to nobody.
#[tokio::test]
async fn the_relay_refuses_files_for_a_function_that_reads_no_storage() {
    with_fx(|fx| async move {
        let deaf = function("deaf", json!({ "callable": true }), TAKE_JS);
        let p = senders(&fx, vec![deaf]).await;
        let name = |f: &str| oxy_custom_apps::calls::send_files_name(&p.callee, f, "go");
        let id = forge_with(
            &fx,
            (&p.caller, &name("deaf"), "k"),
            json!({}),
            (None, None),
        )
        .await;
        assert!(relay(&fx, id).await.is_empty());
        let error = relay_error(&fx, id).await.expect("a relay error");
        assert!(error.contains("does not declare `storage.read`"), "{error}");
        let id = forge_with(
            &fx,
            (&p.caller, &name("take"), "k"),
            json!({}),
            (None, None),
        )
        .await;
        assert_eq!(
            relay(&fx, id).await.len(),
            1,
            "the control: {:?}",
            relay_error(&fx, id).await
        );
    })
    .await;
}

/// The stored body a host would write for event `key` of the pair, holding
/// `files`, signed for `environment`.
fn sealed(fx: &Fx, p: &Pair, (key, environment): (&str, &str), files: Vec<HandedFile>) -> Value {
    let name = oxy_custom_apps::calls::send_files_name(&p.callee, "take", "go");
    let event_type = qualified_type(&p.caller, &name);
    let with = SentWith {
        org_id: fx.t.org_id,
        event_id: event_id(fx.t.org_id, "production", &event_type, key),
        environment,
        event_type: &event_type,
    };
    let master = oxy_platform::secrets::get_encryption_key();
    seal(&master, &with, json!({ "n": 3 }), files)
}

fn file(key: &str) -> HandedFile {
    HandedFile {
        key: key.into(),
        name: "a.txt".into(),
        content_type: "text/plain".into(),
        size: 1,
    }
}

/// Relay and deliver a forged row holding `body`; why the delivery was killed,
/// `None` when the function ran.
async fn deliver_forged(fx: &Fx, p: &Pair, key: &str, body: Value) -> Option<String> {
    let name = oxy_custom_apps::calls::send_files_name(&p.callee, "take", "go");
    let before = invocations(&fx.t.db, p.callee_id, "take").await.len();
    let id = forge_with(fx, (&p.caller, &name, key), body, (None, None)).await;
    let deliveries = relay(fx, id).await;
    assert_eq!(deliveries.len(), 1, "the relay reads no body");
    fx.run(&deliveries[0]).await;
    let after = fx.reload(&deliveries[0]).await;
    let ran = invocations(&fx.t.db, p.callee_id, "take").await.len() > before;
    if ran {
        return None;
    }
    assert_eq!(
        after.status, "dead",
        "killed at once, not retried: {after:?}"
    );
    Some(after.last_error.expect("a reason"))
}

/// Every key must be under this sender's prefix for this event, in this app's
/// storage of this environment, though the host signed the list: neither
/// another of the callee's files, nor one another app gave it, nor one of
/// another event of the same sender.
#[tokio::test]
async fn a_forged_row_never_points_the_callee_at_another_file() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let name = oxy_custom_apps::calls::send_files_name(&p.callee, "take", "go");
        let of = |key: &str| {
            event_id(
                fx.t.org_id,
                "production",
                &qualified_type(&p.caller, &name),
                key,
            )
        };
        let production = AppEnvironment::Production;
        let place = |sender: &str, id: Uuid| Handoff::new(p.callee_id, &production, sender, id);
        let prefix = |key: &str| place(&p.caller, of(key)).prefix();
        let own = put(p.callee_id, "books/ledger.txt", b"private").await;
        let from_other = place("payroll", of("f2")).key(1, "a.txt");
        let staged = put_in(p.callee_id, &AppEnvironment::Staging, "b.txt", b"b").await;
        let theirs = publish_app(
            &fx.t,
            &format!("other-{}", fx.tag),
            fx.workspace,
            "1",
            &[],
            json!({}),
        )
        .await;
        let elsewhere = Handoff::new(theirs, &production, &p.caller, of("f5")).key(1, "a.txt");
        for (key, bad) in [
            ("f1", own),
            ("f2", from_other),
            ("f3", place(&p.caller, of("f9")).key(1, "a.txt")),
            ("f4", staged),
            ("f5", elsewhere),
            ("f6", format!("{}../../../books/ledger.txt", prefix("f6"))),
            ("f7", prefix("f7")),
        ] {
            let good = place(&p.caller, of(key)).key(1, "a.txt");
            let body = sealed(&fx, &p, (key, "production"), vec![file(&good), file(&bad)]);
            let why = deliver_forged(&fx, &p, key, body).await;
            let why = why.unwrap_or_else(|| panic!("ran on {bad}"));
            assert!(
                why.contains("not under this sender's prefix"),
                "{bad}: {why}"
            );
        }
        // The control: the same row with its own key alone runs.
        let good = place(&p.caller, of("ok")).key(1, "a.txt");
        let body = sealed(&fx, &p, ("ok", "production"), vec![file(&good)]);
        assert_eq!(deliver_forged(&fx, &p, "ok", body).await, None);
    })
    .await;
}

/// A list the host did not sign for this event never runs, though its keys are
/// under the right prefix: the app that owns the store cannot add a file, drop
/// one or describe one otherwise.
#[tokio::test]
async fn a_list_the_host_did_not_sign_never_runs() {
    with_fx(|fx| async move {
        let p = senders(&fx, vec![]).await;
        let name = oxy_custom_apps::calls::send_files_name(&p.callee, "take", "go");
        let good = |key: &str| {
            let id = event_id(
                fx.t.org_id,
                "production",
                &qualified_type(&p.caller, &name),
                key,
            );
            let to = Handoff::new(p.callee_id, &AppEnvironment::Production, &p.caller, id);
            vec![file(&to.key(1, "a.txt"))]
        };
        let mut renamed = sealed(&fx, &p, ("g1", "production"), good("g1"));
        renamed["files"][0]["name"] = json!("invoice.pdf");
        let mut unsigned = sealed(&fx, &p, ("g2", "production"), good("g2"));
        unsigned["filesMac"] = json!("");
        for (key, body, words) in [
            ("g1", renamed, "not the one the platform wrote"),
            ("g2", unsigned, "not the one the platform wrote"),
            (
                "g3",
                sealed(&fx, &p, ("g3", "staging"), good("g3")),
                "not the one",
            ),
            (
                "g4",
                sealed(&fx, &p, ("g4", "production"), vec![]),
                "not the one",
            ),
            ("g5", json!({ "n": 1 }), "does not hold a list of files"),
        ] {
            let why = deliver_forged(&fx, &p, key, body).await;
            let why = why.unwrap_or_else(|| panic!("{key} ran"));
            assert!(why.contains(words), "{key}: {why}");
        }
        assert_eq!(
            keys_in(p.callee_id, &AppEnvironment::Staging).await,
            Vec::<String>::new()
        );
    })
    .await;
}
