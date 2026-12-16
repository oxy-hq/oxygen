//! The children kept ready, and what a run does when none can be had.

use std::time::Duration;

use super::*;
use crate::runtime::sandbox::process::tests::ENTRY;

const WITHIN: Duration = Duration::from_secs(60);

fn refusal(reason: &'static str, capacity: bool, fail_closed: bool) -> Refusal {
    Refusal {
        reason,
        detail: "a detail".into(),
        capacity,
        fail_closed,
    }
}

#[test]
fn a_refused_child_falls_back_unless_the_sandbox_fails_closed() {
    assert!(refusal("spawn_failed", false, false).fallback().is_ok());
    assert!(refusal("spawn_failed", true, false).fallback().is_ok());
    // Failing closed: the node short of capacity sheds the run; anything else
    // fails it.
    assert!(matches!(
        refusal("spawn_failed", true, true).fallback(),
        Err(RuntimeError::Overloaded)
    ));
    let Err(RuntimeError::Internal(message)) = refusal("no_hello", false, true).fallback() else {
        panic!("a failed run");
    };
    assert!(message.contains("a detail"), "{message}");
}

#[test]
fn running_short_is_told_apart_from_other_errors() {
    for errno in [libc::EAGAIN, libc::ENOMEM, libc::EMFILE, libc::ENFILE] {
        assert!(
            is_capacity(&std::io::Error::from_raw_os_error(errno)),
            "{errno}"
        );
    }
    for errno in [libc::ENOENT, libc::EACCES, libc::EPERM] {
        assert!(
            !is_capacity(&std::io::Error::from_raw_os_error(errno)),
            "{errno}"
        );
    }
    assert!(!is_capacity(&std::io::Error::other("no errno")));
}

#[test]
fn landlock_abis_are_a_closed_set_of_labels() {
    assert_eq!(landlock_label(None), "none");
    assert_eq!(landlock_label(Some(4)), "4");
    assert_eq!(landlock_label(Some(9)), "6+");
}

fn pool_of(program: &str, args: &[&str], warm: usize) -> Arc<Sandboxes> {
    Sandboxes::new(
        Ok(ChildCommand {
            program: program.into(),
            args: args.iter().map(Into::into).collect(),
            same_binary: false,
        }),
        ChildLimits::default(),
        warm,
        true,
    )
}

/// A program that is not a sandbox child never says `Hello`, and one that
/// writes anything else first is refused: the first frame is as hostile as
/// every other.
#[tokio::test]
async fn a_child_that_does_not_say_hello_first_is_refused() {
    let silent = pool_of("/bin/sh", &["-c", "exit 0"], 0);
    let refused = silent.take().await.err().expect("refused");
    assert_eq!(refused.reason(), "no_hello");
    let garbage = pool_of("/bin/sh", &["-c", "printf 'not a frame at all' >&3"], 0);
    let refused = garbage.take().await.err().expect("refused");
    assert_eq!(refused.reason(), "protocol");
    let missing = pool_of("/nonexistent/oxy", &[], 0);
    let refused = missing.take().await.err().expect("refused");
    assert_eq!(refused.reason(), "spawn_failed");
}

#[test]
fn a_pool_with_no_command_refuses_every_child() {
    let pool = Sandboxes::new(Err("no binary".into()), ChildLimits::default(), 0, true);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let refused = runtime.block_on(pool.take()).err().expect("refused");
    assert_eq!(refused.reason(), "no_command");
}

/// Wait until `pool` holds `n` ready children.
async fn until_ready(pool: &Sandboxes, n: usize) {
    tokio::time::timeout(WITHIN, async {
        while pool.ready_count() < n {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{n} children ready; {} were", pool.ready_count()));
}

/// After the first take, `warm` children are kept ready, a run takes one,
/// and one that died while it waited is passed over.
#[cfg(target_os = "linux")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn children_are_kept_ready_and_a_dead_one_is_passed_over() {
    use super::super::super::launch::ChildEnd;
    let pool = Sandboxes::new(
        Ok(ChildCommand::this_test_binary(ENTRY)),
        ChildLimits::of_this_process(),
        2,
        true,
    );
    let first = pool.take().await.expect("a child");
    until_ready(&pool, 2).await;
    let (dead, waiting) = {
        let ready = pool.ready.lock().unwrap();
        (ready[0].process.clone(), ready[1].process.pid())
    };
    dead.kill();
    tokio::time::timeout(WITHIN, dead.exited()).await.unwrap();
    let next = pool.take().await.expect("a ready child");
    assert_eq!(next.process.pid(), waiting);
    assert_ne!(next.process.pid(), first.process.pid());
    // And the pool fills up again behind it.
    until_ready(&pool, 2).await;
}

/// A child whose first frame is `hello`, from a file the shell copies to fd 3.
async fn greeted_by(hello: Hello) -> Result<Child, Refusal> {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), Frame::Hello(hello).encode().unwrap()).unwrap();
    let script = format!("cat '{}' >&3; exec sleep 30", file.path().display());
    pool_of("/bin/sh", &["-c", &script], 0).take().await
}

fn hello(protocol: u32, seccomp: bool) -> Hello {
    Hello {
        protocol,
        pid: 1,
        sandbox: wire::SandboxReport {
            seccomp,
            landlock_abi: None,
            uid: None,
        },
    }
}

/// A well-formed `Hello` is still refused when it speaks another protocol,
/// or, on Linux, reports no seccomp filter: tenant code never runs in a
/// child that could not confine itself.
#[tokio::test]
async fn a_child_that_cannot_confine_itself_or_speaks_another_protocol_is_refused() {
    let refused = greeted_by(hello(PROTOCOL_VERSION + 1, true))
        .await
        .err()
        .expect("refused");
    assert_eq!(refused.reason(), "protocol");
    if cfg!(target_os = "linux") {
        let refused = greeted_by(hello(PROTOCOL_VERSION, false))
            .await
            .err()
            .expect("refused");
        assert_eq!(refused.reason(), "unsandboxed");
    }
    let child = greeted_by(hello(PROTOCOL_VERSION, true))
        .await
        .expect("taken");
    assert!(child.hello.sandbox.seccomp);
}
