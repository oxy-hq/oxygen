use std::time::Duration;

use super::ThreadCpu;

/// The clock is the thread's own, read from another thread: time the thread
/// spends running counts, time it sleeps does not. Each phase ends on what the
/// worker reports, never on a guess at how long the other side takes.
#[cfg(target_os = "linux")]
#[test]
fn another_thread_reads_what_the_thread_spent_running_not_waiting() {
    const SPUN: Duration = Duration::from_millis(150);
    let (tx, rx) = std::sync::mpsc::channel();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let worker = std::thread::spawn(move || {
        let cpu = ThreadCpu::current().expect("a Linux thread has a CPU clock");
        tx.send(Some(cpu)).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        tx.send(None).unwrap();
        go_rx.recv().unwrap();
        let mut n = 0u64;
        while cpu.used().is_some_and(|used| used < SPUN) {
            n = std::hint::black_box(n.wrapping_add(1));
        }
        tx.send(None).unwrap();
        go_rx.recv().unwrap();
    });
    let cpu = rx.recv().unwrap().expect("the clock comes first");

    rx.recv().unwrap();
    let slept = cpu.used().expect("readable while the thread lives");
    assert!(
        slept < Duration::from_millis(50),
        "200 ms asleep: {slept:?}"
    );

    go_tx.send(()).unwrap();
    rx.recv().unwrap();
    let spun = cpu.used().expect("readable while the thread lives");
    assert!(spun >= SPUN, "{spun:?}");
    go_tx.send(()).unwrap();
    worker.join().unwrap();
}

#[cfg(not(target_os = "linux"))]
#[test]
fn elsewhere_there_is_no_clock() {
    assert!(ThreadCpu::current().is_none());
}
