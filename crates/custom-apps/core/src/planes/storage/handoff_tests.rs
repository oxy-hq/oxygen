//! Handing files from one app's silo to another's, on the filesystem backend.
//! Each test points `OXY_STATE_DIR` at its own scratch directory; nextest runs
//! every test in its own process.

use oxy_shared::custom_app_environment::AppEnvironment;
use uuid::Uuid;

use super::super::{PutOptions, RetentionPolicy, copy, delete, get, list, put};
use super::*;

/// The sender's silo and the handoff to the callee, both in one environment.
struct Pair {
    sender: Silo,
    to: Handoff,
    // Removed with the test.
    _state: StateDir,
}

struct StateDir(std::path::PathBuf);

impl Drop for StateDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pair(environment: &AppEnvironment) -> Pair {
    let tmp = std::env::temp_dir().join(format!("oxy-handoff-{}", Uuid::new_v4()));
    // SAFETY: nextest runs each test in its own process.
    unsafe {
        std::env::remove_var("OXY_CUSTOMER_APPS_STORAGE_S3_BUCKET");
        std::env::set_var("OXY_STATE_DIR", &tmp);
    }
    Pair {
        sender: Silo::for_environment(Uuid::new_v4(), environment),
        to: Handoff::new(Uuid::new_v4(), environment, "inbox", Uuid::new_v4()),
        _state: StateDir(tmp),
    }
}

async fn write(silo: &Silo, pathname: &str, body: &[u8]) -> String {
    let none = RetentionPolicy::default();
    put(silo, pathname, body.to_vec(), PutOptions::default(), &none)
        .await
        .expect("put")
        .key
}

async fn read(silo: &Silo, key: &str) -> Option<Vec<u8>> {
    get(silo, key).await.expect("get").map(|(bytes, _)| bytes)
}

async fn hand(
    pair: &Pair,
    keys: &[String],
    repeats: bool,
) -> Result<Vec<HandedFile>, StorageError> {
    let plan = plan(&pair.sender, keys, &pair.to, repeats).await?;
    carry_out(&plan, &pair.to, &RetentionPolicy::default()).await
}

async fn callee_keys(pair: &Pair) -> Vec<String> {
    let page = list(pair.to.silo(), None, None, None).await.expect("list");
    page.objects.into_iter().map(|o| o.key).collect()
}

#[tokio::test]
async fn copies_land_in_the_callees_silo_and_outlive_the_source() {
    let pair = pair(&AppEnvironment::Production);
    let keys = [
        write(&pair.sender, "mail/m_1/1-a.pdf", b"one").await,
        write(&pair.sender, "mail/m_2/1-a.pdf", b"second").await,
    ];
    let files = hand(&pair, &keys, false).await.expect("handed");

    assert_eq!(files.len(), 2);
    assert_eq!((files[0].name.as_str(), files[0].size), ("1-a.pdf", 3));
    assert_eq!(files[0].content_type, "application/pdf");
    assert_ne!(
        files[0].key, files[1].key,
        "two files of one name stay apart"
    );
    delete(&pair.sender, &keys).await.expect("the source goes");
    assert_eq!(read(pair.to.silo(), &files[0].key).await.unwrap(), b"one");
    assert_eq!(
        read(pair.to.silo(), &files[1].key).await.unwrap(),
        b"second"
    );
}

async fn write_named(silo: &Silo, pathname: &str, name: Option<&str>) -> String {
    let opts = PutOptions {
        allow_overwrite: true,
        name: name.map(str::to_string),
        ..Default::default()
    };
    let none = RetentionPolicy::default();
    let made = put(silo, pathname, b"x".to_vec(), opts, &none).await;
    made.expect("put").key
}

fn names(files: &[HandedFile]) -> Vec<&str> {
    files.iter().map(|f| f.name.as_str()).collect()
}

/// A file arrives under the name kept with it, not its key's: the one it was put
/// with, else the pathname as written where the key could not say it.
#[tokio::test]
async fn a_file_keeps_its_own_name() {
    let pair = pair(&AppEnvironment::Production);
    let sender = &pair.sender;
    let keys = [
        write_named(sender, "mail/m_1/1-x", Some("statement december.pdf")).await,
        write_named(sender, "mail/m_1/2-x", Some("hóa đơn №5.pdf")).await,
        write_named(sender, "reports/a b.pdf", None).await,
    ];
    let expected = ["statement december.pdf", "hóa đơn №5.pdf", "a b.pdf"];
    let files = hand(&pair, &keys, true).await.expect("handed");
    assert_eq!(names(&files), expected);
    assert!(
        files[2].key.ends_with("/3-a_b.pdf"),
        "the key stays safe: {}",
        files[2].key
    );

    delete(sender, &keys).await.expect("the sources go");
    let again = hand(&pair, &keys, true).await.expect("again");
    assert_eq!(names(&again), expected, "the copies hold the names");

    // Handed on by the callee to a third app.
    let third = Handoff::new(
        Uuid::new_v4(),
        &AppEnvironment::Production,
        "books",
        Uuid::new_v4(),
    );
    let callee_keys: Vec<String> = files.into_iter().map(|f| f.key).collect();
    let onward = plan(pair.to.silo(), &callee_keys, &third, false)
        .await
        .expect("onward");
    let onward = carry_out(&onward, &third, &RetentionPolicy::default())
        .await
        .expect("handed on");
    assert_eq!(names(&onward), expected);
}

#[tokio::test]
async fn an_overwrite_or_a_copy_without_a_name_drops_the_old_one() {
    let pair = pair(&AppEnvironment::Production);
    let sender = &pair.sender;
    let key = write_named(sender, "a.txt", Some("old name.txt")).await;
    let other = write_named(sender, "b.txt", Some("other name.txt")).await;
    write_named(sender, "a.txt", None).await;
    let files = hand(&pair, std::slice::from_ref(&key), false)
        .await
        .expect("handed");
    assert_eq!(names(&files), ["a.txt"]);
    copy(sender, &key, &other, true).await.expect("copy");
    let found = head(sender, &other).await.expect("head").expect("there");
    assert_eq!(found.name, None);
}

/// An app that copies a file under another name renamed it; one that moves it to
/// another folder did not.
#[tokio::test]
async fn a_copy_under_another_name_goes_by_that_name() {
    let pair = pair(&AppEnvironment::Production);
    let sender = &pair.sender;
    let key = write_named(sender, "mail/m_1/1-x.txt", Some("bill december.txt")).await;
    let moved = copy(sender, &key, "archive/1-x.txt", false).await;
    let renamed = copy(sender, &key, "archive/renamed.txt", false).await;
    let keys = [moved.expect("moved").key, renamed.expect("renamed").key];
    let files = hand(&pair, &keys, false).await.expect("handed");
    assert_eq!(names(&files), ["bill december.txt", "renamed.txt"]);
}

/// What a sender may name is what its own `ctx.storage.get` reads: nothing of
/// another app, another environment, or outside its storage. And a key that
/// holds nothing fails the whole handoff before anything is copied.
#[tokio::test]
async fn a_key_the_sender_could_not_read_hands_nothing() {
    let pair = pair(&AppEnvironment::Staging);
    let ours = write(&pair.sender, "a.txt", b"a").await;
    let other_app = write(&Silo::production(Uuid::new_v4()), "b.txt", b"b").await;
    let sandbox = AppEnvironment::Dev { handle: "x".into() };
    let other_env = Silo::for_environment(pair.sender.app_id(), &sandbox);
    let other_env = write(&other_env, "c.txt", b"c").await;
    for (bad, denied) in [
        (other_app, true),
        (other_env, true),
        (pair.sender.key("../b.txt"), true),
        ("a.txt".to_string(), true),
        (pair.sender.key("missing.txt"), false),
    ] {
        let refused = hand(&pair, &[ours.clone(), bad.clone()], false).await;
        match refused.expect_err(&bad) {
            StorageError::Denied(_) => assert!(denied, "{bad}"),
            StorageError::NotFound(_) => assert!(!denied, "{bad}"),
            other => panic!("{bad}: {other}"),
        }
        assert_eq!(callee_keys(&pair).await, Vec::<String>::new(), "{bad}");
    }
}

/// Outside production a sender reads production's file through its own silo,
/// as a copy does; the copy still lands in the environment's silo.
#[tokio::test]
async fn an_environment_hands_productions_file_into_its_own_silo() {
    let pair = pair(&AppEnvironment::Staging);
    let production = Silo::production(pair.sender.app_id());
    let key = write(&production, "a.txt", b"prod").await;
    let files = hand(&pair, std::slice::from_ref(&key), false)
        .await
        .expect("handed");
    assert!(
        files[0].key.starts_with(&pair.to.silo().prefix()),
        "{}",
        files[0].key
    );
    assert_eq!(read(pair.to.silo(), &files[0].key).await.unwrap(), b"prod");
    let callee_production = Silo::production(pair.to.silo().app_id());
    let page = list(&callee_production, None, None, None).await.unwrap();
    assert!(page.objects.is_empty(), "production's callee holds nothing");

    let alone = pair.sender.clone().without_fallback();
    assert!(
        matches!(
            plan(&alone, &[key], &pair.to, false).await,
            Err(StorageError::NotFound(_))
        ),
        "a silo with no fallback has no such file"
    );
}

#[tokio::test]
async fn too_many_files_and_too_many_bytes_name_the_limit() {
    let pair = pair(&AppEnvironment::Production);
    let key = write(&pair.sender, "a.txt", b"a").await;
    let most = vec![key.clone(); MAX_HANDED_FILES];
    assert_eq!(
        hand(&pair, &most, false).await.expect("20 files go").len(),
        20
    );

    let too_many = plan(
        &pair.sender,
        &vec![key; MAX_HANDED_FILES + 1],
        &pair.to,
        false,
    )
    .await;
    let text = too_many.expect_err("21 files").to_string();
    assert!(text.contains("21 files; at most 20 files"), "{text}");

    // Six files of 9 MiB: each is fine alone, together they are over 50 MiB.
    let mut large = Vec::new();
    for n in 0..6 {
        let part = write(&pair.sender, &format!("{n}.bin"), &vec![0; 5 * 1024 * 1024]).await;
        let whole = pair.sender.key(&format!("{n}-large.bin"));
        let path =
            |key: &str| std::path::Path::new(&std::env::var("OXY_STATE_DIR").unwrap()).join(key);
        let mut bytes = std::fs::read(path(&part)).unwrap();
        bytes.resize(9 * 1024 * 1024, 0);
        std::fs::write(path(&whole), bytes).unwrap();
        large.push(whole);
    }
    let fits = plan(&pair.sender, &large[..5], &pair.to, false)
        .await
        .expect("45 MiB");
    assert_eq!(fits.bytes_to_copy(), 45 * 1024 * 1024);
    let text = plan(&pair.sender, &large, &pair.to, false)
        .await
        .expect_err("54 MiB")
        .to_string();
    assert!(text.contains("at most 52428800 bytes (50 MiB)"), "{text}");
}

/// A send repeated with its `key` finds its copies: no second one, the same
/// bytes even when the source has changed, and no source needed at all.
#[tokio::test]
async fn a_repeat_uses_the_copies_that_are_there() {
    let pair = pair(&AppEnvironment::Production);
    let keys = [
        write(&pair.sender, "a.txt", b"first").await,
        write(&pair.sender, "b.txt", b"bee").await,
    ];
    let first = hand(&pair, &keys, true).await.expect("first");
    let before = callee_keys(&pair).await;

    delete(&pair.sender, &keys[..1]).await.unwrap();
    // A copy that is missing is made again; the one there is left alone.
    delete(pair.to.silo(), &[first[1].key.clone()])
        .await
        .unwrap();
    let again = plan(&pair.sender, &keys, &pair.to, true)
        .await
        .expect("again");
    assert_eq!(again.keys_to_write(), [first[1].key.clone()]);
    assert_eq!(again.bytes_to_copy(), 3);
    let second = hand(&pair, &keys, true).await.expect("second");
    assert_eq!(second, first);
    assert_eq!(callee_keys(&pair).await, before);

    let sender = pair.sender.clone();
    write(&sender, "a.txt", b"changed").await;
    hand(&pair, &keys, true).await.expect("third");
    assert_eq!(read(pair.to.silo(), &first[0].key).await.unwrap(), b"first");
}

/// One `key`, two lists of files: the second is refused rather than added to
/// the first or answered as if it had gone.
#[tokio::test]
async fn a_repeat_with_other_files_is_refused() {
    let pair = pair(&AppEnvironment::Production);
    let a = write(&pair.sender, "a.txt", b"a").await;
    let b = write(&pair.sender, "b.txt", b"b").await;
    hand(&pair, std::slice::from_ref(&a), true)
        .await
        .expect("first");
    let before = callee_keys(&pair).await;
    let refused = hand(&pair, &[b], true).await.expect_err("other files");
    assert!(
        refused
            .to_string()
            .contains("already used to send other files"),
        "{refused}"
    );
    assert_eq!(callee_keys(&pair).await, before);
}

#[tokio::test]
async fn discard_removes_only_what_the_handoff_wrote() {
    let pair = pair(&AppEnvironment::Production);
    let key = write(&pair.sender, "a.txt", b"a").await;
    let kept = write(pair.to.silo(), "mine.txt", b"mine").await;
    let made = plan(&pair.sender, std::slice::from_ref(&key), &pair.to, false)
        .await
        .unwrap();
    carry_out(&made, &pair.to, &RetentionPolicy::default())
        .await
        .unwrap();
    discard(&made.keys_to_write()).await.expect("discarded");
    assert_eq!(callee_keys(&pair).await, [kept]);
    assert!(read(&pair.sender, &key).await.is_some(), "the source stays");
}

/// The size the limits were held against is the size that was copied.
#[tokio::test]
async fn a_source_that_changes_between_the_steps_is_refused() {
    let pair = pair(&AppEnvironment::Production);
    let key = write(&pair.sender, "a.txt", b"a").await;
    let made = plan(&pair.sender, std::slice::from_ref(&key), &pair.to, false)
        .await
        .unwrap();
    let longer = write(&pair.sender, "b.txt", b"much longer").await;
    copy(&pair.sender, &longer, &key, true)
        .await
        .expect("overwritten");
    let refused = carry_out(&made, &pair.to, &RetentionPolicy::default()).await;
    assert!(refused.unwrap_err().to_string().contains("changed while"));
}
