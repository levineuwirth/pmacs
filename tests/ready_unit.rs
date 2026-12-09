//! Unit tests for `tests/common/ready.rs`.
//!
//! Kept in their own integration-test target rather than inside
//! `tests/common/ready.rs` so they compile and run once per sweep instead
//! of once for every integration-test binary that pulls in `mod common;`
//! or `#[path = "common/ready.rs"]`.

mod common;

use common::ready::{Probe, expect, wait, wait_for_daemon};
use std::time::Duration;

#[test]
fn a_condition_that_already_holds_is_probed_once() {
    // The subject is "no sleep", and the probe count says it
    // exactly: the first probe runs before any sleep, so a second
    // one can only mean the wait slept first. Elapsed time measured
    // it indirectly, and a wall-clock assertion belongs under `--perf`
    // (D12), not the default run.
    let mut probes = 0u32;
    let value = expect("immediate", Duration::from_secs(5), || {
        probes += 1;
        Probe::Ready(7)
    });
    assert_eq!(value, 7);
    assert_eq!(
        probes, 1,
        "a condition true at the first probe must return on it"
    );
}

#[test]
fn a_condition_that_becomes_true_is_returned_not_timed_out() {
    let mut n = 0;
    let value = wait("third poll", Duration::from_secs(5), || {
        n += 1;
        if n >= 3 {
            Probe::Ready(n)
        } else {
            Probe::Pending(format!("n={n}"))
        }
    })
    .expect("becomes ready");
    assert_eq!(value, 3);
}

#[test]
fn a_timeout_reports_elapsed_polls_and_the_last_state() {
    let err = wait("never", Duration::from_millis(60), || {
        Probe::<()>::Pending("still nothing".to_owned())
    })
    .expect_err("must time out");
    assert_eq!(err.what, "never");
    assert!(err.elapsed >= Duration::from_millis(60), "{err}");
    // `>= 1` and not `>= 2`, deliberately. The count is asserted for
    // its *reporting* and not for its *rate*: a `wait` that timed out
    // without ever probing is the only regression this line can be
    // about, and `>= 1` still falsifies it, because `polls` is
    // incremented before every probe. `>= 2` asserted instead that a
    // 60 ms wall-clock window contains a second loop iteration, which
    // is 60 ms against a 20 ms `POLL` with no margin for the loop's
    // own overhead --- and nothing in the code guarantees it. It has
    // failed twice on that margin (#266): 279.8 ms locally under a
    // full sweep, and 67.0 ms with `1 polls` in CI, where the
    // deadline had passed at the first check, before the first sleep,
    // in an iteration that runs a no-op step and one allocation. D12
    // puts wall-clock numbers under `--perf`; this module's own
    // budget-free assertions belong in the default sweep, so the
    // assertion is the one that changed.
    assert!(err.polls >= 1, "{err}");
    assert_eq!(err.last, "still nothing");
    let text = err.to_string();
    assert!(
        text.contains("never did not become ready within 60ms"),
        "{text}"
    );
    assert!(text.contains("last observed: still nothing"), "{text}");
}

/// A daemon that dies before serving is reported on the probe that
/// sees its exit, not after the deadline. The child is already
/// reaped, so the first probe sees the exit; `polls == 1` is a count
/// and not a wall-clock claim.
#[test]
fn a_daemon_that_exits_before_serving_is_reported_at_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("never.sock");
    let mut child = std::process::Command::new("false")
        .spawn()
        .expect("spawn false");
    let _ = child.wait();
    let err = wait_for_daemon(&socket, &mut child, Duration::from_secs(10))
        .expect_err("no daemon serves");
    assert_eq!(err.polls, 1, "{err}");
    assert!(err.last.contains("exited with"), "{err}");
    assert!(err.last.contains("before serving"), "{err}");
}

/// Readiness is a served `Hello`, not a successful connect: a
/// listener that accepts and closes without a `Hello` is not ready,
/// and the wait returns on the first connection that is answered.
#[test]
fn readiness_is_a_served_hello_not_a_connect() {
    use std::io::Write as _;
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("late.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind");
    let accepted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = accepted.clone();
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = stop.clone();
    let server = std::thread::spawn(move || {
        // Two connections are accepted and dropped unanswered (a
        // bound socket whose daemon is still booting); each one from
        // the third on is answered with a Hello, as a daemon that has
        // begun serving answers every connection. Answering only the
        // third would close the listener behind it, so an answer later
        // than the wait's read would leave every later probe refused
        // (#374). The server ends when it is told to.
        for mut stream in listener.incoming().flatten() {
            if stopped.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let n = seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if n >= 3 {
                let hello = pmacs::protocol::Hello {
                    protocol_version: 1,
                    assigned_frontend_id: pmacs::protocol::FrontendId(2),
                    instance_identity: pmacs::protocol::InstanceIdentity {
                        pmacs_version: "test".to_owned(),
                        build_hash: None,
                        instance_name: None,
                        uptime_secs: 0,
                        working_directory: "/".to_owned(),
                    },
                    instance_capabilities: pmacs::protocol::InstanceCapabilities::default(),
                };
                // Not `expect`: under a wait that returned early
                // (on a bare connect, say) this third connection is
                // one of the unblocking connects below, already
                // dropped by its peer, and a `BrokenPipe` here would
                // surface as a panicked server thread at the join
                // instead of as the `probed` assertion's story.
                let _ = pmacs::transport::write_message(&mut stream, &hello);
                let _ = stream.flush();
            }
            drop(stream);
        }
    });
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn sleep");
    let result = wait_for_daemon(&socket, &mut child, Duration::from_secs(10));
    let _ = child.kill();
    let _ = child.wait();
    // Whatever the wait returned, the server is in `accept` or about to
    // be: tell it to stop, then unblock that `accept` with a connection
    // of our own, so the join cannot hang and a failed wait reports its
    // result. The count is read before that connection lands.
    let probed = accepted.load(std::sync::atomic::Ordering::SeqCst);
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = std::os::unix::net::UnixStream::connect(&socket);
    server.join().expect("server thread");
    assert!(result.is_ok(), "{result:?}");
    assert!(
        probed >= 3,
        "the wait must keep probing past the unanswered connections; it returned after {probed}"
    );
}
