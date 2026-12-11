// tests/e10_editor_drop_ends_workers_acceptance.rs --- an editor that is
// dropped ends the parse workers of its buffers.

//! The parse units' host is one per process (`src/parse_isolation.rs`),
//! and until the test fold it released a buffer's worker only when the
//! buffer was killed or the daemon stopped. One editor a process never
//! showed it. A process that builds editors and drops them did: the
//! folded suite's first run ended with 524 `pmacs-parse-unit` children
//! under one test process, 1,677 descriptors and 1,265 threads, each
//! worker having outlived the editor that started it. `EditorState`'s
//! drop now forgets its buffers' units.

#![cfg(unix)]

use std::time::{Duration, Instant};

use pmacs::editor::EditorState;

#[path = "common/iso.rs"]
mod iso;

/// Whether a process with this id exists, a zombie included: `kill(pid,
/// 0)` answers for one until its parent reaps it, so "gone" here means
/// killed and reaped.
fn exists(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

/// An in-process editor parses a file in a worker, and is dropped with
/// the buffer still open. The worker is gone, reaped, within the bound.
///
/// Fails without the drop's `forget` for the stated reason: the worker
/// still answers `kill(pid, 0)` at the bound, held by the process's host.
#[test]
fn a_dropped_editor_ends_the_parse_workers_of_its_buffers() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("a.rs");
    std::fs::write(&path, "fn a() {\n    let x = 1;\n}\n").expect("a.rs");
    let mut state = EditorState::new_with_roots(&iso::roots());
    state
        .lua_host
        .lua()
        .load(format!(
            "pmacs.lsp.config = {{}}\n\
             pmacs.config.set('syntax.isolation', 'process')\n\
             pmacs.buffer.find_or_open({:?})",
            path.display().to_string()
        ))
        .exec()
        .expect("open a.rs in process mode");
    // The premise: the buffer has a unit, idle, with a tree from it.
    let unit = "(function() local b = pmacs.window.buffer() \
                local r = pmacs.parse._unit_report(b) \
                if r ~= nil and not r.busy and r.unit ~= '' and pmacs.parse.tree(b) ~= nil \
                then return r.unit end return '' end)()";
    let deadline = Instant::now() + Duration::from_mins(1);
    let named = loop {
        state.tick_processes();
        state.tick_async();
        let named: String = state
            .lua_host
            .lua()
            .load(format!("return {unit}"))
            .eval()
            .unwrap_or_default();
        if !named.is_empty() {
            break named;
        }
        assert!(
            Instant::now() < deadline,
            "the parse never settled from its unit"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let pid: i32 = named
        .strip_prefix("pid ")
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("the unit names its worker's pid: {named:?}"));
    assert!(exists(pid), "the worker runs while its editor lives");

    drop(state);

    let dropped = Instant::now();
    while exists(pid) {
        assert!(
            dropped.elapsed() < Duration::from_secs(10),
            "worker {pid} outlived its editor by {:?}: the process's parse \
             host still holds the buffer's unit",
            dropped.elapsed()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
