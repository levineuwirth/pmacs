//! `scripts/gate` — the behaviour a shell script can be held to.
//!
//! Framing: the archived gate-script framing §4, and §2a for the
//! `TMPDIR` isolation these rows cover (revision 6).
//!
//! # Why these tests exist, and why they are shaped like this
//!
//! The script exists to make two things unforgettable: a per-worktree
//! `CARGO_TARGET_DIR` (because cargo locks it exclusively, so shared
//! target directories make parallel worktrees *slower* than serial),
//! and the fixed gate suite itself, which had been retyped by hand and
//! gotten wrong twice in one session.
//!
//! # The recursion constraint shapes what is testable
//!
//! A test that ran `scripts/gate` for real would run the whole gate
//! suite **inside** the gate suite. So every test here drives a path
//! that **runs no gates** — which is stricter than "non-mutating", and
//! is why `--init` exists: asserting the ownership marker is written
//! needs something that *writes* it, a pure printer cannot, and a real
//! gate run must not. `--init` shares the gate path's routine, so this
//! is not a second implementation being tested.
//!
//! # The real managed root is unreachable from here
//!
//! Every test sets `PMACS_GATE_TARGET_ROOT` to a `tempdir`. That
//! override exists for this file. Nothing here can touch
//! `~/build/pmacs-gate-targets`, which matters most for the prune
//! tests — a prune bug is unrecoverable.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The prune tests read the REAL repository's worktree list
/// (`git worktree list --porcelain` inside `--prune`), and one of them
/// registers and prunes a probe worktree in that same repository. libtest
/// runs the tests of one binary in parallel, so a `list` can observe a
/// registration mid-write and fail, at which point the gate refuses to
/// prune on stderr and the test reads an empty stdout. Seen inside the
/// sweep as "fixture is not discriminating — nothing was eligible" with
/// nothing after the colon, and before that as the registry's U13 in a
/// sibling row. Every test that touches the worktree list takes this
/// lock, so they run one at a time while everything else stays parallel.
static WORKTREE_LIST: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serialize_worktree_list() -> std::sync::MutexGuard<'static, ()> {
    WORKTREE_LIST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The SIGINT-deliverability helper the gate and the panel suite share
/// (the archived gpu-probe-sigint framing §7c).
fn sigint_helper() -> PathBuf {
    repo_root().join("scripts/check-sigint-deliverable")
}

/// Run `cmd` with `SIGINT` set to `SIG_IGN`, the way a shell that
/// backgrounds a job without job control does.
///
/// `trap "" INT` sets the ignore in the wrapper shell, and `SIG_IGN` is
/// inherited across `fork` **and survives `exec`** — which is the whole
/// mechanism under test, so simulating it this way exercises the real
/// thing rather than a stand-in.
fn under_ignored_sigint(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &[(&str, &str)],
) -> std::process::Output {
    // `exec "$@"` with the program and arguments passed POSITIONALLY.
    // Interpolating them into the script text would break on any path
    // containing a space or a shell metacharacter, and every path here
    // comes from a `tempdir` or `CARGO_MANIFEST_DIR` — neither of which
    // this test controls.
    let mut command = Command::new("sh");
    command
        .arg("-c")
        .arg("trap \"\" INT; exec \"$@\"")
        .arg("sh")
        .arg(program)
        .args(args)
        .current_dir(cwd);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("spawn shell with SIGINT ignored")
}

/// A minimal git worktree holding a copy of `scripts/gate` and a
/// **stub** `check-sigint-deliverable`, so the gate's handling of each
/// helper status can be driven on its real path without touching the
/// checked-in helper.
fn gate_with_stub_helper(stub_body: &str, executable: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let scripts = dir.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts dir");
    std::fs::copy(gate(), scripts.join("gate")).expect("copy gate");
    let helper = scripts.join("check-sigint-deliverable");
    std::fs::write(&helper, stub_body).expect("write stub helper");
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(&helper, std::os::unix::fs::PermissionsExt::from_mode(mode))
        .expect("chmod stub helper");
    std::fs::set_permissions(
        scripts.join("gate"),
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .expect("chmod gate copy");
    let ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .expect("git init");
    assert!(ok.success(), "the stub worktree must be a git worktree");
    dir
}

fn gate() -> PathBuf {
    repo_root().join("scripts/gate")
}

/// Run `scripts/gate` with an isolated managed root, from `cwd`.
/// A SHORT base for the roots these tests hand the gate, independent of
/// the ambient `TMPDIR`.
///
/// **Not `tempfile::tempdir()`'s default, and the reason is the socket
/// budget rather than taste.** When this suite runs inside a gate, the
/// ambient `TMPDIR` is already that gate's own (~47 bytes); rooting a
/// nested gate under it pushes the nested `TMPDIR` to ~70 bytes and
/// legitimately trips its own `SUN_LEN` guard. The suite would then
/// fail on a configuration it created rather than on the behaviour
/// under test — which is exactly how it failed once.
///
/// `/tmp` is named explicitly because it is short and this suite
/// already requires a Unix environment. These roots hold synthetic
/// plans and never fixtures, so `/tmp`'s contents are irrelevant to
/// them; the rows set `PMACS_GATE_ALLOW_ANCESTOR_MARKER` for that
/// reason.
fn short_root_base() -> PathBuf {
    PathBuf::from("/tmp")
}

fn run_in(cwd: &Path, root: &Path, args: &[&str]) -> (String, String, bool) {
    let out = Command::new(gate())
        .args(args)
        .current_dir(cwd)
        .env("PMACS_GATE_TARGET_ROOT", root)
        // Test-only, like PMACS_GATE_TARGET_ROOT itself. These roots are
        // `tempfile::tempdir()`s whose ancestors the suite does not
        // control — on a machine whose `/tmp` carries a marker, every
        // row here would otherwise be refused. The plans are synthetic,
        // so no markerless fixture exists for a marker to re-root. The
        // check is witnessed separately, by a row that does NOT set
        // this.
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .output()
        .expect("run scripts/gate");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

fn run(root: &Path, args: &[&str]) -> (String, String, bool) {
    run_in(&repo_root(), root, args)
}

/// [`run`], but reporting the exit **code** rather than only whether it
/// was zero.
///
/// A usage error is exit 2 and nothing else: a test that accepted any
/// non-zero status would pass on a script that crashed, or that ran the
/// gates and failed them, which is the opposite of refusing before
/// anything runs.
fn run_code(root: &Path, args: &[&str]) -> (String, String, Option<i32>) {
    let out = Command::new(gate())
        .args(args)
        .current_dir(repo_root())
        .env("PMACS_GATE_TARGET_ROOT", root)
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .output()
        .expect("run scripts/gate");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.code(),
    )
}

// --- The plan is the six named stages -----------------------------------
//
// The script is authoritative for the fixed gates; `--print-plan` and
// `--print-plan-named` exist to make them checkable without executing
// anything. tests/docs_consistency.rs pins CLAUDE.md's copy of the
// stages as a prefix of `--print-plan`, so the instruction file and the
// script cannot drift apart unnoticed either.

/// A6, gate consumer: a helper verdict of `error` (2) refuses the run
/// with the ERROR wording, and never claims `SIGINT` is ignored.
///
/// Driven through a stub worktree so the gate's real code path runs
/// against a controlled helper status; the helper's own classification
/// is covered by its own rows above.
#[test]
fn gate_refuses_on_helper_error_without_claiming_sigint_is_ignored() {
    let root = tempfile::tempdir().expect("tempdir");
    let repo = gate_with_stub_helper(
        "#!/bin/sh\necho 'pmacs: could not determine whether SIGINT is deliverable (probe status 42)' >&2\nexit 2\n",
        true,
    );
    let out = Command::new(repo.path().join("scripts/gate"))
        .arg("--self-test")
        .current_dir(repo.path())
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .output()
        .expect("run the stub-worktree gate");
    assert_eq!(
        out.status.code(),
        Some(2),
        "an error verdict exits 2, not 1"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    // This stub emits the error TEXT but no token, so under the pair
    // ABI it is a BOUNDARY error --- and its stderr is untrusted, hence
    // deliberately not surfaced.
    assert!(
        err.contains("SIGINT guard boundary error"),
        "an unvalidated pair is a boundary error: {err}"
    );
    assert!(
        !err.contains("could not determine"),
        "and the untrusted child stderr is NOT shown: {err}"
    );
    assert!(
        !err.contains("SIGINT is ignored"),
        "an undecidable probe must never be reported as ignored: {err}"
    );
    assert!(err.contains("no stage has run"), "and no stage ran: {err}");
}

/// A6, gate boundary: a helper that cannot be EXECUTED is an `error` at
/// the call boundary — mapped to 2 — never evidence that `SIGINT` is
/// ignored.
///
/// This is the case the original guard got wrong twice: under `set -e`
/// a bare invocation died before any mapping, and 126/127 would have
/// escaped raw.
#[test]
fn gate_maps_an_unexecutable_helper_to_error_not_ignored() {
    let root = tempfile::tempdir().expect("tempdir");
    let repo = gate_with_stub_helper("#!/bin/sh\nexit 0\n", false);
    let out = Command::new(repo.path().join("scripts/gate"))
        .arg("--self-test")
        .current_dir(repo.path())
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .output()
        .expect("run the stub-worktree gate");
    let err = String::from_utf8_lossy(&out.stderr);
    // The gate prints the raw probe status it saw. Carry it into every
    // assertion message: this row failed on macOS with exit 1 where 2
    // was expected, and the log could not say which status produced it
    // because the message discarded stderr.
    assert_eq!(
        out.status.code(),
        Some(2),
        "boundary failures map to 2; gate said:\n{err}"
    );
    assert!(
        err.contains("SIGINT guard boundary error"),
        "the boundary has its own wording: {err}"
    );
    assert!(
        err.contains("token=missing"),
        "and names the token state, not just the status: {err}"
    );
    assert!(
        !err.contains("SIGINT is ignored"),
        "an unrunnable guard is not evidence about the signal: {err}"
    );
}

/// A6/A6b/A6c, shell consumer: the shared vectors, asserting the exact
/// branch rather than only the exit code.
///
/// `ValidatedError` and `Boundary` both exit 2, so comparing codes
/// alone would let a validator that accepts every status 2 pass. The
/// branch-discriminating cases emit a sentinel on stderr; a validated
/// verdict surfaces it, while X3/X4 carry dedicated payloads and a
/// boundary failure must withhold untrusted stderr.
#[test]
fn gate_validates_the_whole_shared_conformance_set() {
    use common::sigint_conformance::{
        CANONICAL_IGNORED, Outcome, SENTINEL, shared_cases, stub_script,
    };

    let cases = shared_cases();
    assert_eq!(cases.len(), 45, "the shared set is 45 cases");

    for case in cases {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = gate_with_stub_helper(&stub_script(&case), true);
        let out = Command::new(repo.path().join("scripts/gate"))
            .arg("--self-test")
            .current_dir(repo.path())
            .env("PMACS_GATE_TARGET_ROOT", root.path())
            .env("TMPDIR", root.path())
            .output()
            .expect("run the stub-worktree gate");
        let err = String::from_utf8_lossy(&out.stderr);
        let name = &case.name;

        match case.expect {
            Outcome::Safe => assert!(
                !err.contains("REFUSING TO RUN"),
                "case {name}: a validated safe pair must continue: {err}"
            ),
            Outcome::ValidatedIgnored => {
                assert_eq!(out.status.code(), Some(1), "case {name}: {err}");
                assert!(
                    err.contains(SENTINEL),
                    "case {name}: a validated verdict surfaces the helper's \
                     stderr: {err}"
                );
                assert!(err.contains("token=valid"), "case {name}: {err}");
            }
            Outcome::ValidatedError => {
                assert_eq!(out.status.code(), Some(2), "case {name}: {err}");
                assert!(
                    err.contains(SENTINEL),
                    "case {name}: a validated error also speaks with the \
                     helper's voice: {err}"
                );
                assert!(err.contains("token=valid"), "case {name}: {err}");
            }
            Outcome::Boundary => {
                assert_eq!(out.status.code(), Some(2), "case {name}: {err}");
                assert!(
                    err.contains("SIGINT guard boundary error"),
                    "case {name}: {err}"
                );
                assert!(
                    !err.contains(SENTINEL),
                    "case {name}: a boundary failure must NOT surface the \
                     child's stderr --- this is what separates it from a \
                     validated error, which shares its exit code: {err}"
                );
                assert!(
                    !err.contains(CANONICAL_IGNORED),
                    "case {name}: and it must never repeat the canonical \
                     ignored wording --- X3 emits exactly that on stderr \
                     with no token: {err}"
                );
            }
        }

        // A8: no capture directory survives, on any path. `root` is RAII
        // --- it is dropped at the end of this iteration.
        let residue: Vec<_> = std::fs::read_dir(root.path())
            .expect("read tmpdir")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("pmacs-sigint."))
            .collect();
        assert!(residue.is_empty(), "case {name}: capture residue survived");
    }
}

/// A8: the guard cannot create its capture directory.
///
/// Bounded --- it never reaches a stage. `TMPDIR` points at a path that
/// does not exist, so `mktemp -d` fails and the guard must refuse
/// before running the helper at all.
#[test]
fn gate_refuses_when_the_capture_directory_cannot_be_created() {
    let root = tempfile::tempdir().expect("tempdir");
    let repo = gate_with_stub_helper("#!/bin/sh\nprintf 'pmacs-sigint-v1:safe'\nexit 0\n", true);
    let out = Command::new(repo.path().join("scripts/gate"))
        .arg("--self-test")
        .current_dir(repo.path())
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .env("TMPDIR", root.path().join("absent-directory"))
        .output()
        .expect("run the stub-worktree gate");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "boundary error: {err}");
    assert!(
        err.contains("capture directory"),
        "the failure names what could not be created: {err}"
    );
    assert!(err.contains("no stage has run"), "and no stage ran: {err}");
    assert!(
        !String::from_utf8_lossy(&out.stdout).contains("[01]"),
        "no stage may run"
    );
    // A8 on this path too: the temporary root is inspected BEFORE its
    // RAII drop, and must contain nothing the guard left behind.
    let residue: Vec<_> = std::fs::read_dir(root.path())
        .expect("read tmpdir")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        residue.is_empty(),
        "a guard that could not create its capture directory must leave \
         nothing behind: {residue:?}"
    );
}

/// Each helper arm emits its exact token on stdout.
#[test]
fn sigint_helper_emits_the_exact_token_for_each_arm() {
    use common::sigint_conformance::{TOKEN_ERROR, TOKEN_IGNORED, TOKEN_SAFE};

    let safe = Command::new(sigint_helper()).output().expect("run helper");
    assert_eq!(safe.status.code(), Some(0));
    assert_eq!(
        safe.stdout,
        [TOKEN_SAFE, b"\n"].concat(),
        "the safe arm emits exactly its token plus one LF"
    );

    let erroring = Command::new(sigint_helper())
        .env("PATH", "")
        .output()
        .expect("run helper");
    assert_eq!(erroring.status.code(), Some(2));
    assert_eq!(erroring.stdout, [TOKEN_ERROR, b"\n"].concat());

    // The ignored arm needs a shell that ignores SIGINT; assert its
    // STDOUT, not merely its status and stderr.
    let ignored = under_ignored_sigint(&sigint_helper(), &[], &repo_root(), &[]);
    assert_eq!(ignored.status.code(), Some(1));
    assert_eq!(
        ignored.stdout,
        [TOKEN_IGNORED, b"\n"].concat(),
        "the ignored arm emits exactly its token plus one LF"
    );
}

/// §7c: the helper answers `safe` when `SIGINT` is deliverable.
#[test]
fn sigint_helper_reports_safe_when_the_signal_is_deliverable() {
    let out = Command::new(sigint_helper())
        .output()
        .expect("run the sigint helper");
    assert_eq!(out.status.code(), Some(0), "safe is exit 0");
    assert!(
        out.stderr.is_empty(),
        "the safe path is silent, so a clean run says nothing: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// §7c: the helper answers `ignored` — exit 1, canonical wording — when
/// `SIGINT` is inherited as `SIG_IGN`.
#[test]
fn sigint_helper_reports_ignored_when_the_signal_is_inherited_ignored() {
    let out = under_ignored_sigint(&sigint_helper(), &[], &repo_root(), &[]);
    assert_eq!(out.status.code(), Some(1), "ignored is exit 1");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("SIGINT is ignored"),
        "the canonical ignored diagnosis is the helper's to own: {err}"
    );
}

/// §7c: the helper answers `error` — exit 2, a DISTINCT diagnosis — when
/// the probe cannot decide.
///
/// The probe shells out, so an empty `PATH` makes its inner `sh`
/// unfindable. This is the case a naive `exit 0` would misreport as
/// `ignored`, failing the caller for the wrong reason.
#[test]
fn sigint_helper_reports_error_and_never_ignored_when_the_probe_cannot_run() {
    let out = Command::new(sigint_helper())
        .env("PATH", "")
        .output()
        .expect("run the sigint helper with no PATH");
    assert_eq!(out.status.code(), Some(2), "error is exit 2, never 1");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("could not determine"),
        "error has its own wording: {err}"
    );
    assert!(
        !err.contains("SIGINT is ignored"),
        "error must NOT be reported as ignored --- they are different \
         problems, and conflating them is the defect the helper exists \
         to avoid: {err}"
    );
}

/// R-b: the gate refuses under ignored `SIGINT`, **before any stage**.
///
/// This is the row whose absence let a real bug ship: the first
/// implementation ran the helper as a bare command under `set -e`, so
/// the shell died at the non-zero exit and the refusal never printed;
/// the second captured `$?` inside `if !`, which is the status of the
/// negated condition — always zero — so the gate printed the diagnosis
/// and then ran the whole suite anyway. Both passed every other test in
/// this file.
#[test]
fn gate_refuses_to_start_when_sigint_is_ignored() {
    let root = tempfile::tempdir().expect("tempdir");
    // `--self-test`, NOT the ordinary gate. If the guard ever regresses,
    // this row must not launch eight real gate stages inside the gate
    // suite — the recursion constraint this file opens with. Self-test
    // drives the same runner over a hardcoded synthetic plan, so the
    // negative path stays bounded whatever the guard does.
    let out = under_ignored_sigint(
        &gate(),
        &["--self-test"],
        &repo_root(),
        &[("PMACS_GATE_TARGET_ROOT", &root.path().display().to_string())],
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "the helper's verdict passes through"
    );
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("SIGINT is ignored"),
        "the gate surfaces the helper's stderr unchanged rather than \
         inventing its own wording: {err}"
    );
    assert!(
        err.contains("no stage has run"),
        "and says the run is not a test failure: {err}"
    );
    let combined = format!("{}{err}", String::from_utf8_lossy(&out.stdout));
    assert!(
        !combined.contains("[01]"),
        "NO stage may run --- the guard sits before stage 1: {combined}"
    );
}

/// **The new rendering must be the same plan, or the assertion above
/// pins a string only the test ever reads.**
///
/// `--print-plan-named` and `--print-plan` both call one emitter, and
/// the runner writes that same emitter to `PLAN_FILE` — so today they
/// cannot disagree. This pins that from outside, where a later edit
/// giving either mode its own plan text would be caught rather than
/// producing a witness that asserts a name the runner never uses.
///
/// It also pins the **shape** the runner depends on: the loop reads each
/// line with `IFS=<tab> read -r name cmd`, so a plan line without its
/// tab would silently run under an empty command.
#[test]
fn the_named_plan_is_the_printed_plan_with_its_names_removed() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");

    for flags in [vec![], vec!["--protocol"]] {
        let mut named_args = flags.clone();
        named_args.push("--print-plan-named");
        let mut plain_args = flags.clone();
        plain_args.push("--print-plan");

        let (named, err, ok_named) = run(root.path(), &named_args);
        assert!(ok_named, "{named_args:?} must succeed; stderr:\n{err}");
        let (plain, err, ok_plain) = run(root.path(), &plain_args);
        assert!(ok_plain, "{plain_args:?} must succeed; stderr:\n{err}");

        let mut stripped = String::new();
        for l in named.lines() {
            let (_name, cmd) = l.split_once('\t').unwrap_or_else(|| {
                panic!(
                    "every plan line must be `name<TAB>command` — the runner \
                     splits on that tab, so a line without one runs an empty \
                     command under the whole line's name. Line was:\n  {l:?}"
                )
            });
            stripped.push_str(cmd);
            stripped.push('\n');
        }

        assert_eq!(
            stripped, plain,
            "the two renderings must be one plan; with {flags:?} they diverged"
        );
    }
}

/// **The attribution and continuation criteria, made observable.**
///
/// Everything else in this file drives a no-gates path, so it can prove
/// a step's name and its order and **nothing** about what the runner
/// does when a step fails. `--self-test` closes that gap by handing the
/// *real* runner loop a hardcoded three-line plan — a passing step, a
/// failing one named `self-fail`, and a passing sentinel after it.
///
/// **Why `build` must be its own step** is exactly what this witnesses:
/// folded into the sweep as `cargo build … && cargo test …`, a *build*
/// failure would be reported under the name `sweep` — a wrong
/// attribution in the one place this script exists to be trustworthy
/// about.
///
/// **The sentinel assertion is the load-bearing one.** With the failure
/// last, a runner that aborts and one that continues produce identical
/// output, so a two-line witness would pass on a runner doing the
/// opposite of the stated `--no-fail-fast` policy. The sentinel's own
/// log existing is the only thing that separates them — delete that
/// assertion and this test stops testing continuation at all.
///
/// The plan is a literal inside the script on purpose. Making
/// `PLAN_FILE` injectable would let this test supply its own commands,
/// and would turn the runner's `eval` into a general command executor.
#[test]
fn self_test_names_the_failing_gate_and_the_suite_continues_past_it() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (out, err, ok) = run(root.path(), &["--self-test"]);

    assert!(
        !ok,
        "a plan containing a failing step must exit non-zero; stdout:\n{out}stderr:\n{err}"
    );
    assert!(
        out.contains("self-fail"),
        "the failing gate must be named as it runs; stdout:\n{out}"
    );
    assert!(
        err.contains("FAILED: self-fail"),
        "the failing gate must be listed under FAILED: by its OWN name; stderr:\n{err}"
    );

    // The runner claims a log path for the failure. Assert the file is
    // actually there: a tool that prints a path it did not write is
    // worse than one that prints nothing, because the absence is only
    // discovered while chasing a real failure.
    let claimed = err
        .lines()
        .find_map(|l| l.split_once("log: ").map(|(_, path)| path.trim()))
        .unwrap_or_else(|| panic!("the failing gate's log path must be printed; stderr:\n{err}"));
    assert!(
        claimed.ends_with("02-self-fail.log"),
        "the log must be numbered and named for the gate that failed; was {claimed}"
    );
    assert!(
        Path::new(claimed).is_file(),
        "the runner must WRITE the log it claims at {claimed}"
    );

    let logdir = Path::new(claimed)
        .parent()
        .expect("the log lives in a log directory");
    assert!(
        logdir.join("01-self-pass.log").is_file(),
        "the step before the failure must have its own log; dir was {}",
        logdir.display()
    );
    // THE ASSERTION THE WHOLE MODE EXISTS FOR.
    assert!(
        logdir.join("03-self-sentinel.log").is_file(),
        "the suite must CONTINUE past a failed gate — the sentinel after \
         self-fail wrote no log, so this runner ABORTED. Stdout:\n{out}"
    );
    assert!(
        out.contains("self-sentinel"),
        "the sentinel must be reported like any other gate; stdout:\n{out}"
    );
}

/// The isolated `TMPDIR` reaches a spawned CHILD, and is disk-backed
/// under the managed target root.
///
/// **The hazard is an ancestor marker, not a dirty temp directory.**
/// Project detection walks upward, so a stray `/tmp/.git` re-roots every
/// markerless `tempfile::tempdir()` fixture beneath it — which is how
/// two LSP file-watcher tests reddened a gate run on a lane whose whole
/// executable diff lived in a crate the failing binary does not link. A
/// fresh subdirectory *of* `/tmp` would inherit the same ancestors and
/// the same marker, so the directory has to live where the gate already
/// owns the path.
///
/// **Observed in a child process, deliberately.** The gate exporting a
/// variable proves only that the gate can export a variable; what the
/// suites need is that a process the runner spawns inherits it. The
/// self-test's first step reports its own `$TMPDIR`, so the assertion
/// reads a real child's environment out of a real gate log.
#[test]
fn the_isolated_tmpdir_reaches_a_spawned_child_under_the_managed_root() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (out, err, _ok) = run(root.path(), &["--self-test"]);

    let announced = out
        .lines()
        .find_map(|l| {
            l.split_once("gate: tmpdir")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("the gate must announce its TMPDIR; stdout:\n{out}"));

    // The contract is **under the managed gate root**, which is what
    // makes it disk-backed in production: the gate root sits beside the
    // build artifacts, not in `/tmp`.
    //
    // **Placement does NOT make it marker-free** — that is the false
    // inference the ancestor check exists to correct, and an earlier
    // version of this comment made it. A `.git` in `$HOME` or above
    // `$HOME/build` re-roots fixtures just as `/tmp/.git` did.
    // Marker-freeness is a separate, verified precondition; see
    // `the_ancestor_check_honours_marker_types`.
    //
    // Deliberately NOT asserting `!starts_with("/tmp/")` here. This
    // test's own root is a `tempfile::tempdir()`, so on a normal
    // machine it IS under `/tmp` and the gate's directory inherits
    // that — such an assertion would be testing where the fixture put
    // its root, not what the gate does, and would fail on correct code.
    let expected_prefix = root.path().join("").display().to_string();
    assert!(
        announced.starts_with(&expected_prefix),
        "the gate TMPDIR must live under the managed target root, which \
         the gate owns and prunes; expected a child of {expected_prefix}, \
         was {announced}"
    );
    // Its own named area under the root, so `prune` and a human can
    // both tell it from the ambient root and the logs. Asserted as the
    // exact parent rather than a substring: the directory is called
    // `tmp`, and a `contains("/tmp/")` check would also pass for a path
    // that merely happened to sit under a `/tmp` somewhere.
    assert_eq!(
        Path::new(&announced).parent().expect("tmpdir parent"),
        root.path().join("tmp"),
        "the per-run TMPDIR must sit directly under <root>/tmp; was {announced}"
    );

    // The child's own view, read out of the log the runner wrote.
    let log = Path::new(
        err.lines()
            .find_map(|l| l.split_once("log: ").map(|(_, p)| p.trim()))
            .unwrap_or_else(|| panic!("expected a log path; stderr:\n{err}")),
    )
    .parent()
    .expect("log directory")
    .join("01-self-pass.log");
    let seen =
        std::fs::read_to_string(&log).unwrap_or_else(|e| panic!("read {}: {e}", log.display()));
    let reported = seen
        .lines()
        .find_map(|l| l.strip_prefix("gate-child-tmpdir="))
        .unwrap_or_else(|| panic!("the self-pass child must report its TMPDIR; log:\n{seen}"));
    assert_eq!(
        reported, announced,
        "a spawned child must inherit exactly the announced TMPDIR"
    );
}

/// `XDG_RUNTIME_DIR` is isolated too, under the run's own `TMPDIR`.
///
/// **The variable that addresses sockets, not stored state.** A daemon
/// started by NAME rather than by path resolves through
/// `src/socket_path.rs` to `$XDG_RUNTIME_DIR/pmacs/<name>.sock`. Left
/// ambient, such a fixture binds under the developer's real
/// `/run/user/<uid>/pmacs`: outside the run's isolation. No fixture does
/// that today, so this row pins a property rather than fixing a red ---
/// and the property is what makes the next such fixture harmless.
///
/// **Isolation alone was once half the story.** While the
/// surviving-daemon step matched a daemon by this run's TMPDIR appearing
/// in its *argv*, this row put a named daemon inside the run and left it
/// invisible to that check. What the step matches on now is the
/// environment, and
/// `a_daemon_this_run_spawned_fails_it_whether_its_socket_was_named_or_pathed`
/// is where that is held to real daemons.
///
/// Read from a real child's environment, for the same reason the row
/// above is: the gate exporting a variable proves only that the gate
/// can export a variable.
#[test]
fn the_isolated_runtime_dir_reaches_a_spawned_child_under_the_run_tmpdir() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (out, err, _ok) = run(root.path(), &["--self-test"]);

    let tmpdir = out
        .lines()
        .find_map(|l| {
            l.split_once("gate: tmpdir")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("the gate must announce its TMPDIR; stdout:\n{out}"));
    let announced = out
        .lines()
        .find_map(|l| {
            l.split_once("gate: runtime")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("the gate must announce its runtime dir; stdout:\n{out}"));

    assert_eq!(
        Path::new(&announced).parent().expect("runtime dir parent"),
        Path::new(&tmpdir),
        "the runtime dir must sit under the run's own TMPDIR, so the exit \
         trap reaps it and a daemon that binds there is still visible to \
         the survivor check; was {announced}"
    );

    let log = Path::new(
        err.lines()
            .find_map(|l| l.split_once("log: ").map(|(_, p)| p.trim()))
            .unwrap_or_else(|| panic!("expected a log path; stderr:\n{err}")),
    )
    .parent()
    .expect("log directory")
    .join("01-self-pass.log");
    let seen =
        std::fs::read_to_string(&log).unwrap_or_else(|e| panic!("read {}: {e}", log.display()));
    let reported = seen
        .lines()
        .find_map(|l| l.strip_prefix("gate-child-runtime="))
        .unwrap_or_else(|| {
            panic!("the self-pass child must report its XDG_RUNTIME_DIR; log:\n{seen}")
        });
    assert_eq!(
        reported, announced,
        "a spawned child must inherit exactly the announced runtime dir"
    );

    // The product refuses a runtime directory any wider than 0700
    // (`ensure_runtime_subdir`), so an isolation that handed the daemon
    // a group-readable directory would stop it starting at all. Read
    // from the child as well, because the directory is reaped with the
    // run and cannot be stat'd once this test regains control.
    let mode = seen
        .lines()
        .find_map(|l| l.strip_prefix("gate-child-runtime-mode="))
        .unwrap_or_else(|| panic!("the self-pass child must report the mode; log:\n{seen}"));
    assert_eq!(
        mode, "drwx------",
        "the runtime dir must be 0700, which is what \
         `ensure_runtime_subdir` requires of it before a daemon will bind \
         there"
    );
}

/// The `TMPDIR` is reaped when the run ends, like the ambient root.
///
/// Without this the gate would leak a directory per invocation into the
/// target root — the same accumulation `prune` exists to clean up, but
/// created by the tool itself and on every single run.
#[test]
fn the_isolated_tmpdir_is_reaped_when_the_run_ends() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (out, _err, _ok) = run(root.path(), &["--self-test"]);

    let announced = out
        .lines()
        .find_map(|l| {
            l.split_once("gate: tmpdir")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("the gate must announce its TMPDIR; stdout:\n{out}"));

    // The run above FAILED on purpose (the self-test's middle step), so
    // this also pins that the trap fires on the failure path — the path
    // a leak would actually happen on.
    assert!(
        !Path::new(&announced).exists(),
        "the exit trap must remove the TMPDIR even when a gate failed; \
         {announced} survived"
    );
    // The parent stays. It is SHARED between worktrees — it hangs off
    // the gate root, not the derived per-worktree target, for the
    // socket budget — and `--prune` never touches it, because prune
    // only considers directories carrying an ownership marker.
    assert!(
        Path::new(&announced)
            .parent()
            .expect("gate-tmp parent")
            .exists(),
        "only the per-run directory is reaped, not its parent"
    );
}

// --- The surviving-daemon step, against real daemons --------------------
//
// The recursion constraint at the top of this file still holds: the row
// below runs a real gate, but every stage of it is a `cargo` stand-in on
// PATH that exits 0, so no gate suite runs inside the gate suite. What
// the run really exercises is the step that comes after the stages — the
// one that decides whether a `pmacs --daemon` belongs to it.

/// The `cargo` a gate run finds on PATH in the surviving-daemon row.
///
/// On its FIRST call it leaks two real `pmacs --daemon` processes into
/// the run — one addressed by NAME, one by an absolute PATH — and waits
/// until both have bound, so the run reaches its daemon step with two
/// daemons that are really listening inside it. Every call then exits 0,
/// which leaves that step as the only thing able to fail the run: the
/// verdict under test is `gate: FAILED: daemons` and nothing else.
///
/// A stand-in rather than a stub daemon, because the *process* is what
/// the step reads. Both children are orphaned when this script exits,
/// which is exactly the shape of the leak the step exists to catch.
const CARGO_STANDIN: &str = r#"#!/bin/sh
set -eu
if [ -e "$PMACS_DAEMON_PROBE_DIR/spawned" ]; then
    exit 0
fi
: > "$PMACS_DAEMON_PROBE_DIR/spawned"

# Addressed by NAME. It resolves through $XDG_RUNTIME_DIR, which the
# gate isolates under this run's TMPDIR, and the run's paths never
# reach argv --- the case an argv matcher cannot see.
"$PMACS_DAEMON_PROBE_BIN" --daemon --socket "$PMACS_DAEMON_PROBE_NAME" \
    >"$PMACS_DAEMON_PROBE_DIR/named.log" 2>&1 &
echo "$!" > "$PMACS_DAEMON_PROBE_DIR/named.pid"

# Addressed by an absolute PATH under this run's TMPDIR --- the case an
# argv matcher could already see.
"$PMACS_DAEMON_PROBE_BIN" --daemon --socket "$TMPDIR/pathed.sock" \
    >"$PMACS_DAEMON_PROBE_DIR/pathed.log" 2>&1 &
echo "$!" > "$PMACS_DAEMON_PROBE_DIR/pathed.pid"

named="$XDG_RUNTIME_DIR/pmacs/$PMACS_DAEMON_PROBE_NAME.sock"
printf '%s\n' "$named" > "$PMACS_DAEMON_PROBE_DIR/named.socket"

# Bound, not merely spawned: a process that never reached bind(2) would
# make "the step found a daemon inside the run" a weaker claim than the
# one this row makes.
i=0
while [ "$i" -lt 300 ]; do
    if [ -S "$named" ] && [ -S "$TMPDIR/pathed.sock" ]; then
        : > "$PMACS_DAEMON_PROBE_DIR/bound"
        break
    fi
    i=$((i + 1))
    sleep 0.05
done
exit 0
"#;

/// A real git worktree carrying the real SIGINT helper and the `cargo`
/// stand-in, plus the probe directory the two exchange state through.
fn daemon_probe_worktree() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("gp-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let mode = |p: &Path, m: u32| {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(m))
            .unwrap_or_else(|e| panic!("chmod {}: {e}", p.display()));
    };
    let scripts = dir.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts dir");
    let helper = scripts.join("check-sigint-deliverable");
    std::fs::copy(sigint_helper(), &helper).expect("copy the real SIGINT helper");
    mode(&helper, 0o755);
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    let cargo = bin.join("cargo");
    std::fs::write(&cargo, CARGO_STANDIN).expect("write the cargo stand-in");
    mode(&cargo, 0o755);
    std::fs::create_dir_all(dir.path().join("probe")).expect("probe dir");
    let ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .expect("git init");
    assert!(ok.success(), "the probe worktree must be a git worktree");
    dir
}

/// Run a whole gate from the probe worktree, with the stand-in ahead of
/// the real `cargo` on PATH.
fn run_gate_with_daemon_probe(wt: &Path, root: &Path, socket_name: &str) -> (String, String, bool) {
    let path = format!(
        "{}:{}",
        wt.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(gate())
        .current_dir(wt)
        .env("PMACS_GATE_TARGET_ROOT", root)
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .env("PATH", path)
        .env("PMACS_DAEMON_PROBE_DIR", wt.join("probe"))
        .env("PMACS_DAEMON_PROBE_BIN", env!("CARGO_BIN_EXE_pmacs"))
        .env("PMACS_DAEMON_PROBE_NAME", socket_name)
        .output()
        .expect("run scripts/gate");
    (
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        out.status.success(),
    )
}

fn probe_pid(probe: &Path, file: &str) -> Option<u32> {
    std::fs::read_to_string(probe.join(file))
        .ok()
        .and_then(|s| s.trim().parse().ok())
}

/// `ps -o pid=,args=` prints the pid first, so an exact first-field
/// comparison names a process without the false positives a substring
/// search over a command line would collect.
fn survivor_line(stderr: &str, pid: u32) -> Option<&str> {
    let pid = pid.to_string();
    stderr
        .lines()
        .find(|l| l.split_whitespace().next() == Some(pid.as_str()))
}

/// Reap the probes by pid before anything can unwind past them. They
/// carry the *inner* run's TMPDIR, so an enclosing gate's own daemon
/// step cannot see them: a leak here would be silent.
struct ReapProbes(Vec<u32>);

impl Drop for ReapProbes {
    fn drop(&mut self) {
        for pid in &self.0 {
            common::reap::reap_pid(*pid);
        }
    }
}

/// A daemon this run spawned fails the run whether its socket was
/// addressed by NAME or by PATH, and a daemon outside the run is left
/// alone.
///
/// **The case the first version could not see.** That version required
/// this run's TMPDIR to occur in the process's argv, which is true only
/// of `--socket <path>`. `--socket <name>` resolves through
/// `$XDG_RUNTIME_DIR/pmacs/<name>.sock`, and once the gate moved that
/// variable under the run, such a daemon bound *inside* the run and
/// still matched nothing — the step printed `none survived` over a live
/// daemon holding a live socket in its own temporary directory. Reading
/// the environment instead catches both spellings, because TMPDIR is
/// what every child of the run inherits.
///
/// **Three real processes, because the claim is about processes.** The
/// two probes are real daemons that really bind, spawned from inside a
/// stage and orphaned when it exits — the leak shape the step exists
/// for. The third is a real daemon outside the run, and it must still be
/// alive afterwards: a check that fails a run for someone else's daemon,
/// or kills it, is worse than one that misses.
///
/// **Where `/proc` is absent** the step says so on its verdict line and
/// degrades to the old argv match. This row follows that verdict rather
/// than asserting a capability the platform does not have, so on such a
/// machine it pins the *stated* degradation: the pathed daemon found,
/// the named one not.
#[test]
fn a_daemon_this_run_spawned_fails_it_whether_its_socket_was_named_or_pathed() {
    // Spawned BEFORE the gate, so it carries this test process's
    // TMPDIR and not the run's: outside the run by construction.
    let mut unrelated = common::daemon::TestDaemon::spawn();
    let unrelated_pid = unrelated.pid();

    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let wt = daemon_probe_worktree();
    let probe = wt.path().join("probe");

    let (out, err, ok) = run_gate_with_daemon_probe(wt.path(), root.path(), "gate-probe");

    let named_pid = probe_pid(&probe, "named.pid");
    let pathed_pid = probe_pid(&probe, "pathed.pid");
    let _reaper = ReapProbes(named_pid.into_iter().chain(pathed_pid).collect());

    let named_pid = named_pid
        .unwrap_or_else(|| panic!("the stand-in must record the named daemon; stdout:\n{out}"));
    let pathed_pid = pathed_pid
        .unwrap_or_else(|| panic!("the stand-in must record the pathed daemon; stdout:\n{out}"));
    assert!(
        probe.join("bound").exists(),
        "both probe daemons must have bound before the run reached its \
         daemon step, or this row proves nothing about a daemon inside \
         the run; named log:\n{}\npathed log:\n{}",
        std::fs::read_to_string(probe.join("named.log")).unwrap_or_default(),
        std::fs::read_to_string(probe.join("pathed.log")).unwrap_or_default()
    );

    let runtime = out
        .lines()
        .find_map(|l| {
            l.split_once("gate: runtime")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| panic!("the gate must announce its runtime dir; stdout:\n{out}"));
    let named_socket = std::fs::read_to_string(probe.join("named.socket")).expect("named.socket");
    assert!(
        named_socket.trim().starts_with(&runtime),
        "the named daemon must have bound INSIDE the run, which is what \
         makes its invisibility a defect rather than a daemon of someone \
         else's; socket {} against runtime dir {runtime}",
        named_socket.trim()
    );

    let verdict = out
        .lines()
        .find(|l| l.contains("[--] daemons"))
        .unwrap_or_else(|| panic!("the run must report a daemon verdict; stdout:\n{out}"));
    assert!(
        verdict.contains("FAILED"),
        "a surviving daemon must FAIL the step; verdict was: {verdict}"
    );
    assert!(!ok, "and must fail the run; stdout:\n{out}stderr:\n{err}");
    assert!(
        err.contains("gate: FAILED: daemons"),
        "the run must fail on the daemon step alone — every stage was a \
         stand-in that exits 0; stderr:\n{err}"
    );

    assert!(
        survivor_line(&err, pathed_pid).is_some(),
        "the daemon addressed by PATH must be named; stderr:\n{err}"
    );

    if verdict.contains("argv only") {
        assert!(
            survivor_line(&err, named_pid).is_none(),
            "the verdict says this run identified daemons by argv, under \
             which a named socket is invisible; naming it would mean the \
             verdict line lies. Verdict: {verdict}\nstderr:\n{err}"
        );
    } else {
        let line = survivor_line(&err, named_pid).unwrap_or_else(|| {
            panic!(
                "the daemon addressed by NAME must be named too — this is \
                 the case argv matching missed. Verdict: {verdict}\nstderr:\n{err}"
            )
        });
        let tmpdir = out
            .lines()
            .find_map(|l| {
                l.split_once("gate: tmpdir")
                    .map(|(_, p)| p.trim().to_owned())
            })
            .expect("the gate announces its TMPDIR");
        assert!(
            !line.contains(&tmpdir),
            "and its command line must carry no path from this run — that \
             is precisely why matching on argv could not see it: {line}"
        );
    }

    assert!(
        survivor_line(&err, unrelated_pid).is_none(),
        "a daemon outside the run must not be named a survivor; stderr:\n{err}"
    );
    assert!(
        unrelated.is_alive(),
        "and must be left running: the step signals what it names, so a \
         wrong match kills a daemon it does not own"
    );
}

// --- The build directory follows the target (#570) ----------------------
//
// The shape of the row above: a real gate whose every `cargo` is a
// stand-in on PATH, so no gate suite runs inside the gate suite.

/// The `cargo` every stage of the build-directory row finds on PATH.
///
/// Each call appends its subcommand and the `CARGO_BUILD_BUILD_DIR` it
/// inherited to `calls`. The first call also asks the real cargo, in the
/// same environment, where it would build a crate of its own: `cargo
/// metadata`'s `build_directory`, which is cargo's own reading of the
/// machine's config and the environment together. Every call exits 0.
const BUILD_DIR_STANDIN: &str = r#"#!/bin/sh
set -eu
probe=$PMACS_BUILD_DIR_PROBE
printf '%s %s\n' "$1" "${CARGO_BUILD_BUILD_DIR-<unset>}" >> "$probe/calls"
if [ ! -e "$probe/metadata.json" ]; then
    "$PMACS_REAL_CARGO" metadata --format-version 1 --no-deps --offline \
        --manifest-path "$probe/crate/Cargo.toml" \
        > "$probe/metadata.json" 2> "$probe/metadata.err" || true
fi
exit 0
"#;

/// `cargo metadata`'s `build_directory` for the probe crate, read from
/// the JSON it printed.
fn build_directory(json: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value.get("build_directory")?.as_str().map(PathBuf::from)
}

/// A path as the filesystem resolves it, so `/tmp` and a symlinked
/// spelling of it (`/private/tmp` on macOS) compare equal; the path as
/// given when it does not exist.
fn resolved(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// A real git worktree carrying the real SIGINT helper, the cargo
/// stand-in under `bin/`, a probe crate under `probe/crate`, and a
/// `CARGO_HOME` under `cargo-home/` whose config sets
/// `build-dir = <worktree>/machine-build-dir`, as on a host whose
/// `$CARGO_HOME/config.toml` sets one.
fn build_dir_probe_worktree() -> tempfile::TempDir {
    let dir = tempfile::Builder::new()
        .prefix("gb-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let mode = |p: &Path, m: u32| {
        std::fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(m))
            .unwrap_or_else(|e| panic!("chmod {}: {e}", p.display()));
    };
    let scripts = dir.path().join("scripts");
    std::fs::create_dir_all(&scripts).expect("scripts dir");
    let helper = scripts.join("check-sigint-deliverable");
    std::fs::copy(sigint_helper(), &helper).expect("copy the real SIGINT helper");
    mode(&helper, 0o755);
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("bin dir");
    std::fs::write(bin.join("cargo"), BUILD_DIR_STANDIN).expect("write the cargo stand-in");
    mode(&bin.join("cargo"), 0o755);
    let krate = dir.path().join("probe/crate");
    std::fs::create_dir_all(krate.join("src")).expect("probe crate");
    std::fs::write(
        krate.join("Cargo.toml"),
        "[package]\nname = \"probe\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("probe manifest");
    std::fs::write(krate.join("src/lib.rs"), "").expect("probe lib");
    let cargo_home = dir.path().join("cargo-home");
    std::fs::create_dir_all(&cargo_home).expect("cargo home");
    let machine_dir = dir.path().join("machine-build-dir").display().to_string();
    std::fs::write(
        cargo_home.join("config.toml"),
        format!("[build]\nbuild-dir = {machine_dir:?}\n"),
    )
    .expect("the machine's config");
    let ok = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .expect("git init");
    assert!(ok.success(), "the probe worktree must be a git worktree");
    dir
}

/// Every cargo a stage starts builds in the gate's target, whatever
/// `build.build-dir` the machine's `$CARGO_HOME/config.toml` sets (#570).
///
/// **The defect.** Since cargo split its build directory from the target
/// directory, `CARGO_TARGET_DIR` moves only the target: a machine's
/// `build-dir` still takes `deps/`, `build/` and `incremental/`, so the
/// gate's test binaries ran from outside its target and the parse worker
/// was not beside them. A `--config` flag on each stage would not reach
/// the cargo `cargo clippy` starts again, nor a fixture's nested build;
/// the environment does.
///
/// **Read twice, from a real child.** The stand-in records the variable
/// each stage's cargo inherited, and the real cargo, asked from inside
/// the first stage, says where it would build. The premise is checked
/// first, outside the gate: with this `CARGO_HOME` and only
/// `CARGO_TARGET_DIR` set, cargo builds in the config's directory, so the
/// row cannot pass because the config was never read.
#[test]
fn every_stage_builds_in_the_gate_target_whatever_build_dir_the_machine_sets() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let wt = build_dir_probe_worktree();
    let bin = wt.path().join("bin");
    let probe = wt.path().join("probe");
    let machine_dir = wt.path().join("machine-build-dir");
    let cargo_home = wt.path().join("cargo-home");

    let premise = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(probe.join("crate/Cargo.toml"))
        .env("CARGO_HOME", &cargo_home)
        .env("CARGO_TARGET_DIR", wt.path().join("elsewhere"))
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .output()
        .expect("cargo metadata, outside the gate");
    let premise_json = String::from_utf8_lossy(&premise.stdout);
    assert_eq!(
        build_directory(&premise_json).map(|p| resolved(&p)),
        Some(resolved(&machine_dir)),
        "premise: with only CARGO_TARGET_DIR set, cargo builds in the machine \
         config's build-dir; stdout:\n{premise_json}\nstderr:\n{}",
        String::from_utf8_lossy(&premise.stderr)
    );

    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out = Command::new(gate())
        .current_dir(wt.path())
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .env("PATH", path)
        .env("CARGO_HOME", &cargo_home)
        // The machine's config is the only build-dir: an enclosing gate's
        // own value would otherwise reach the stand-in.
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .env("PMACS_BUILD_DIR_PROBE", &probe)
        .env("PMACS_REAL_CARGO", env!("CARGO"))
        .output()
        .expect("run scripts/gate");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let target = stdout
        .lines()
        .find_map(|l| {
            l.split_once("gate: target dir")
                .map(|(_, p)| PathBuf::from(p.trim()))
        })
        .unwrap_or_else(|| panic!("the gate must announce its target; stdout:\n{stdout}"));

    let calls = std::fs::read_to_string(probe.join("calls")).unwrap_or_else(|e| {
        panic!("the stages must have run the stand-in ({e}); stdout:\n{stdout}stderr:\n{stderr}")
    });
    let seen: Vec<(&str, &str)> = calls.lines().filter_map(|l| l.split_once(' ')).collect();
    let stages: Vec<&str> = seen.iter().map(|(stage, _)| *stage).collect();
    assert_eq!(
        stages,
        ["fmt", "clippy", "doc", "build", "test"],
        "every cargo stage of the default plan ran the stand-in once; calls:\n{calls}"
    );
    for (stage, dir) in &seen {
        assert_eq!(
            resolved(Path::new(dir)),
            resolved(&target),
            "`cargo {stage}` must inherit CARGO_BUILD_BUILD_DIR equal to the gate's \
             target, over the machine's build-dir {}; calls:\n{calls}",
            machine_dir.display()
        );
    }

    let json = std::fs::read_to_string(probe.join("metadata.json")).unwrap_or_default();
    assert_eq!(
        build_directory(&json).map(|p| resolved(&p)),
        Some(resolved(&target)),
        "cargo, asked from inside a stage, must build in the gate's target and not \
         in the machine's build-dir {}; metadata:\n{json}\nstderr:\n{}",
        machine_dir.display(),
        std::fs::read_to_string(probe.join("metadata.err")).unwrap_or_default()
    );
}

/// A project marker above the gate TMPDIR is REFUSED.
///
/// **Placement under a managed root is necessary, not sufficient.** A
/// `.git` in `$HOME`, any recognized marker above `$HOME/build`, or a
/// contaminated `PMACS_GATE_TARGET_ROOT` re-roots every markerless
/// fixture beneath it — which is the original defect, rebuilt one
/// directory up. Asserting only "the path sits under the configured
/// root" would prove placement and nothing about the hazard.
///
/// This row deliberately does **not** set
/// `PMACS_GATE_ALLOW_ANCESTOR_MARKER`, which is what every other row
/// here sets; it is the one place the check itself runs.
#[test]
fn a_project_marker_above_the_gate_tmpdir_is_refused() {
    // Built OUTSIDE the system temp dir on purpose: the point is to
    // control what sits above the root, and `/tmp` may already carry a
    // marker — which would make the row pass for the wrong reason.
    let base = tempfile::Builder::new()
        .prefix("gm-")
        .tempdir_in(short_root_base())
        .expect("base");
    let root = base.path().join("inner");
    std::fs::create_dir_all(&root).expect("root");
    std::fs::write(base.path().join("Cargo.toml"), "[package]\n").expect("marker");

    let out = std::process::Command::new(gate())
        .arg("--self-test")
        .current_dir(repo_root())
        .env("PMACS_GATE_TARGET_ROOT", &root)
        .env_remove("PMACS_GATE_ALLOW_ANCESTOR_MARKER")
        .env_remove("TMPDIR")
        .output()
        .expect("run gate");
    let err = String::from_utf8_lossy(&out.stderr);

    assert!(
        !out.status.success(),
        "a marker above the TMPDIR must refuse the run; stderr:\n{err}"
    );
    assert!(
        err.contains("a project marker sits above the gate TMPDIR"),
        "and must say so, naming the marker; stderr:\n{err}"
    );
    assert!(
        err.contains("Cargo.toml"),
        "the message must name the marker it found; stderr:\n{err}"
    );
}

/// A `.git` **FILE** above the root is accepted; a `.git` **DIRECTORY**
/// is refused.
///
/// **The types are the contract, not the names.** `match_marker`
/// (`src/project.rs`) requires `.git` to be a directory and the seven
/// language markers to be files, so an existence-only check would
/// reject ancestors project detection walks straight past. The case is
/// not exotic: **a git worktree has a `.git` FILE**, so every worktree
/// in this repository would have tripped an `[ -e ]` guard.
#[test]
fn the_ancestor_check_honours_marker_types() {
    // **Asserted on WHICH marker is named, not on whether a refusal
    // happened.** The ancestors of any base this test can create are
    // outside its control — `/tmp` may hold a real `.git` directory,
    // and the repo root holds a `Cargo.toml` — so "no refusal" is not
    // a claim it can make anywhere. "The refusal did not name MY file"
    // is, and it is the claim that actually distinguishes the two
    // types.
    let base = tempfile::Builder::new()
        .prefix("gt-")
        .tempdir_in(short_root_base())
        .expect("base");
    let root = base.path().join("inner");
    std::fs::create_dir_all(&root).expect("root");

    let run_it = || {
        std::process::Command::new(gate())
            .arg("--self-test")
            .current_dir(repo_root())
            .env("PMACS_GATE_TARGET_ROOT", &root)
            .env_remove("PMACS_GATE_ALLOW_ANCESTOR_MARKER")
            .env_remove("TMPDIR")
            .output()
            .expect("run gate")
    };

    // A `.git` FILE — a worktree — is not a project root to detection,
    // so it must not be one here either.
    let mine = base.path().join(".git");
    std::fs::write(&mine, "gitdir: /elsewhere\n").expect("git file");
    let err = String::from_utf8_lossy(&run_it().stderr).into_owned();
    assert!(
        !err.contains(&format!("{}", mine.display())),
        "a `.git` FILE must not be treated as a marker, but the gate \
         named it; stderr:\n{err}"
    );

    // The same name as a DIRECTORY is a real marker.
    // A LANGUAGE marker as a DIRECTORY: detection wants a file, so the
    // guard must ignore it. Without this row, reverting only the
    // language-marker arm to `[ -e ]` stays green — the `.git` halves
    // below constrain the directory-valued marker alone.
    std::fs::remove_file(&mine).expect("rm git file");
    let cargo_dir = base.path().join("Cargo.toml");
    std::fs::create_dir(&cargo_dir).expect("cargo dir");
    let err = String::from_utf8_lossy(&run_it().stderr).into_owned();
    assert!(
        !err.contains(&format!("{}", cargo_dir.display())),
        "a `Cargo.toml` DIRECTORY is not a marker to detection and must \
         not be one here; stderr:\n{err}"
    );
    std::fs::remove_dir(&cargo_dir).expect("rm cargo dir");

    std::fs::create_dir(&mine).expect("git dir");
    let out = run_it();
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        !out.status.success(),
        "a `.git` DIRECTORY must refuse the run"
    );
    assert!(
        err.contains(&format!("{}", mine.display())),
        "and must name it, not some other ancestor; stderr:\n{err}"
    );
}

/// The socket-path guard, **at the boundary**: 55 bytes accepted, 56
/// rejected, with the measured lengths asserted.
///
/// **Straddling the cutoff is not testing it.** An earlier version of
/// this row generated roughly 51- and 71-byte paths against a 55-byte
/// cutoff; raising `SUN_LEN_BUDGET` from 103 to 118 would have left
/// both green, so the row constrained the guard's existence and not its
/// value. These aim at 55 and 56 exactly and assert the byte lengths
/// they achieved, so a drifting budget fails here rather than in a
/// socket bind.
///
/// The budget is **103 usable bytes** — Darwin's `sun_path[104]` minus
/// its terminating NUL, the supported-platform floor — less the 48-byte
/// fixture reserve.
#[test]
fn the_socket_path_guard_holds_at_its_exact_boundary() {
    // The gate derives `<root>/tmp/XXXXXX`, i.e. root + 11 bytes.
    const DERIVED: usize = 11;
    const CUTOFF: usize = 103 - 48;

    let ok_root = root_of_len(CUTOFF - DERIVED);
    let out = run_guarded(ok_root.path());
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let announced = stdout
        .lines()
        .find_map(|l| {
            l.split_once("gate: tmpdir")
                .map(|(_, p)| p.trim().to_owned())
        })
        .unwrap_or_else(|| {
            panic!(
                "a root at the cutoff must be ACCEPTED and announce its \
                 TMPDIR; stdout:\n{stdout}stderr:\n{}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
    assert_eq!(
        announced.len(),
        CUTOFF,
        "the accepted fixture must sit exactly ON the cutoff, not below \
         it — otherwise a widened budget still passes. Path: {announced}"
    );

    let over_root = root_of_len(CUTOFF - DERIVED + 1);
    let out = run_guarded(over_root.path());
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        !out.status.success() && err.contains("too long for a unix socket path"),
        "one byte past the cutoff must be REJECTED; stderr:\n{err}"
    );
    // Keyed on the line that reports the measurement, not on the first
    // `gate:   ` line — that one is the path.
    let measured = err
        .lines()
        .find(|l| l.contains("bytes, but a fixture needs"))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse::<usize>().ok());
    assert_eq!(
        measured,
        Some(CUTOFF + 1),
        "and the refusal must report exactly one byte over; stderr:\n{err}"
    );

    // REJECTION MUST NOT LEAK, and **both** areas are checked. The
    // guard creates the ambient root and the TMPDIR before it can
    // measure anything, so a rejection that exits before the trap is
    // armed leaves both behind. Checking only `<root>/tmp` would pass
    // while `gate-ambient` leaked.
    let leaked = leaked_temp_areas(over_root.path());
    assert!(
        leaked.is_empty(),
        "a rejected run must reap BOTH created areas; found {leaked:?}"
    );
}

/// The guard counts BYTES, not characters — **under a UTF-8 locale**.
///
/// `${#var}` counts characters in a UTF-8 locale while `sun_path` is
/// byte-limited, so a multibyte path measures short and passes a check
/// it should fail. **The locale is set explicitly**: under an inherited
/// `LC_ALL=C`, `${#var}` already counts bytes and the character-counting
/// mutant would pass, making this row's verdict depend on the
/// environment rather than on the code.
#[test]
fn the_socket_path_guard_counts_bytes_not_characters() {
    // Each `é` is one character and two bytes, so this root is under
    // the cutoff by character count and over it by byte count — the
    // only shape that separates the two implementations.
    let root = tempfile::Builder::new()
        .prefix(&"é".repeat(22))
        .tempdir_in(short_root_base())
        .expect("multibyte root");
    let path = root.path().to_string_lossy().into_owned();
    let chars = path.chars().count();
    let bytes = path.len();
    assert!(
        chars + 11 <= 55 && bytes + 11 > 55,
        "fixture must straddle: {chars} chars (must pass) vs {bytes} \
         bytes (must fail), path {path}"
    );

    // **Chosen by BEHAVIOUR, not by name**, and the interpreter is part
    // of the choice: `${#x}` counting characters is a property of the
    // SHELL first and the locale second. `bash` counts characters under
    // a UTF-8 locale; `dash` counts bytes under every locale. Naming a
    // locale and running `/bin/sh` therefore proves nothing on its own —
    // where `/bin/sh` is `dash`, the character-counting mutant measures
    // bytes too, agrees with the fix, and this row passes vacuously.
    //
    // The gate is invoked THROUGH that shell rather than by its
    // shebang, because the configuration being pinned is a real one:
    // `#!/bin/sh` resolves to `bash` on Arch and on macOS, which is
    // exactly where a `${#VAR}` guard would miscount.
    let (shell, locale) = char_counting_shell();
    let out = std::process::Command::new(&shell)
        .arg(gate())
        .arg("--self-test")
        .current_dir(repo_root())
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .env("LC_ALL", &locale)
        .env("LANG", &locale)
        .env_remove("TMPDIR")
        .output()
        .expect("run gate");
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        !out.status.success() && err.contains("too long for a unix socket path"),
        "a root over the BYTE budget must be refused even though it is \
         under the CHARACTER budget ({chars} chars, {bytes} bytes); \
         stderr:\n{err}"
    );
}

/// A `(shell, locale)` pair under which **`${#x}` counts CHARACTERS** —
/// established by asking that very shell, never by trusting a name.
///
/// **Both axes matter, and the shell matters more.** `${#x}` on a
/// two-byte character answers `1` under `bash` with a UTF-8 locale and
/// `2` under `bash` with `C` — but `dash` answers `2` under *every*
/// locale, because it has no multibyte handling at all. So naming a
/// locale and invoking `/bin/sh` establishes nothing: where `/bin/sh`
/// is `dash` (Debian and Ubuntu, including CI) the character-counting
/// mutant measures bytes too, agrees with the fix, and the row this
/// serves passes while proving nothing.
///
/// `/bin/sh` is tried first, so the real interpreter is used wherever
/// it qualifies — as it does on Arch and macOS, which is precisely
/// where a `${#VAR}` guard would miscount.
///
/// Locale candidates are the two conventional `C.UTF-8` spellings,
/// which are commonly usable without appearing in `locale -a`,
/// followed by every UTF-8 entry `locale -a` does report. **Fails
/// loudly when no pair qualifies** — a skip here would be
/// indistinguishable from a pass.
fn char_counting_shell() -> (String, String) {
    let installed = std::process::Command::new("locale")
        .arg("-a")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();

    let mut locales: Vec<String> = ["C.UTF-8".to_owned(), "C.utf8".to_owned()]
        .into_iter()
        .chain(
            installed
                .lines()
                .filter(|l| l.to_ascii_lowercase().contains("utf"))
                .map(str::to_owned),
        )
        .collect();
    locales.dedup();

    let shells = ["/bin/sh", "/bin/bash", "bash"];
    for shell in shells {
        for locale in &locales {
            let probe = std::process::Command::new(shell)
                .arg("-c")
                .arg("x=é; echo ${#x}")
                .env("LC_ALL", locale)
                .env("LANG", locale)
                .output();
            if let Ok(out) = probe
                && String::from_utf8_lossy(&out.stdout).trim() == "1"
            {
                return (shell.to_owned(), locale.clone());
            }
        }
    }
    panic!(
        "no available shell counts characters under any installed \
         locale, so the byte-versus-character distinction this row \
         exists to test cannot be established here. Tried shells \
         {shells:?} against locales {locales:?}"
    );
}

/// A root whose full path is exactly `total` bytes.
fn root_of_len(total: usize) -> tempfile::TempDir {
    let base = short_root_base();
    let fixed = base.display().to_string().len() + 1 + 6; // `<base>/` + XXXXXX
    let dir = tempfile::Builder::new()
        .prefix(&"a".repeat(total.saturating_sub(fixed)))
        .tempdir_in(&base)
        .expect("sized root");
    assert_eq!(
        dir.path().to_string_lossy().len(),
        total,
        "fixture must be exactly {total} bytes"
    );
    dir
}

/// Run the gate with the ancestor escape set (so only the LENGTH guard
/// can speak) and no ambient `TMPDIR`.
fn run_guarded(root: &Path) -> std::process::Output {
    std::process::Command::new(gate())
        .arg("--self-test")
        .current_dir(repo_root())
        .env("PMACS_GATE_TARGET_ROOT", root)
        .env("PMACS_GATE_ALLOW_ANCESTOR_MARKER", "1")
        .env_remove("TMPDIR")
        .output()
        .expect("run gate")
}

/// Leftovers in **both** areas a run creates: `<root>/tmp/*` and the
/// derived target's `gate-ambient/*`.
fn leaked_temp_areas(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(root.join("tmp")) {
        out.extend(rd.filter_map(Result::ok).map(|e| e.path()));
    }
    // The ambient root DOES live under the derived per-worktree target
    // (unlike the tmp parent, which is shared), and its name is a hash
    // this test does not compute — so every `gate-ambient` beneath the
    // root is inspected.
    if let Ok(rd) = std::fs::read_dir(root) {
        for entry in rd.filter_map(Result::ok) {
            if let Ok(inner) = std::fs::read_dir(entry.path().join("gate-ambient")) {
                out.extend(inner.filter_map(Result::ok).map(|e| e.path()));
            }
        }
    }
    out
}

/// The ancestor walk is **canonical** and **does not word-split**.
///
/// Both properties were fixed without a witness, and reverting to the
/// obvious `for _anc in $(... dirname ...)` loop left every other row
/// green — so the suite constrained the check's existence and neither
/// of its two hard-won properties.
///
/// * **A space in the root** is torn into fragments by an unquoted
///   `$(...)` expansion, and the real ancestor is then never tested —
///   the guard passes on exactly the path it must reject.
/// * **A symlinked root** hides a marker under lexical `dirname` that
///   `detect_project` sees after canonicalization, so the gate and the
///   editor would disagree about the same tree.
#[test]
fn the_ancestor_walk_is_canonical_and_does_not_word_split() {
    // A space in the path, with a marker above it.
    let spaced = tempfile::Builder::new()
        .prefix("has space ")
        .tempdir_in(short_root_base())
        .expect("spaced base");
    assert!(
        spaced.path().to_string_lossy().contains(' '),
        "fixture must actually contain a space"
    );
    let marker = spaced.path().join(".git");
    std::fs::create_dir(&marker).expect("marker");
    let root = spaced.path().join("inner");
    std::fs::create_dir_all(&root).expect("root");

    let out = run_unescaped(&root);
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        err.contains(&format!("{}", marker.display())),
        "a marker above a root containing a SPACE must be found and \
         named; stderr:\n{err}"
    );

    // A symlinked root whose marker is only visible after resolving.
    let base = tempfile::Builder::new()
        .prefix("sym-")
        .tempdir_in(short_root_base())
        .expect("sym base");
    let real = base.path().join("real");
    std::fs::create_dir_all(real.join("inner")).expect("real tree");
    let hidden = real.join(".git");
    std::fs::create_dir(&hidden).expect("hidden marker");
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("symlink");

    let out = run_unescaped(&link.join("inner"));
    let err = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        !out.status.success(),
        "a marker reachable only after canonicalization must still \
         refuse; stderr:\n{err}"
    );
    assert!(
        err.contains(&format!("{}", hidden.display())),
        "and must name it at its RESOLVED path, which is what \
         `detect_project` would see; stderr:\n{err}"
    );
}

/// Run the gate with the ancestor check ACTIVE (no escape).
fn run_unescaped(root: &Path) -> std::process::Output {
    std::process::Command::new(gate())
        .arg("--self-test")
        .current_dir(repo_root())
        .env("PMACS_GATE_TARGET_ROOT", root)
        .env_remove("PMACS_GATE_ALLOW_ANCESTOR_MARKER")
        .env_remove("TMPDIR")
        .output()
        .expect("run gate")
}

/// The six named stages, each test once, in this order and no other.
///
/// Whole-plan equality against `--print-plan-named`: the name, the tab,
/// and the command with nothing appended, for every stage. A stage
/// under a different name misattributes its own failure; a stage with
/// different flags runs a different gate; an extra `cargo test` stage
/// runs some test twice, which is the defect this plan replaced.
#[test]
fn the_default_plan_is_the_six_named_stages_in_order() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (plan, err, ok) = run(root.path(), &["--print-plan-named"]);
    assert!(ok, "--print-plan-named must succeed; stderr:\n{err}");
    assert_eq!(
        plan,
        "fmt\tcargo fmt --check\n\
         clippy\tcargo clippy --workspace --all-targets -- -D warnings\n\
         doc\tRUSTDOCFLAGS=-Dwarnings cargo doc --workspace --no-deps\n\
         build\tcargo build --workspace\n\
         sweep\tPMACS_REQUIRE_GPU=1 cargo test --workspace --no-fail-fast -- --skip basedpyright\n\
         diff-check\tgit diff --check\n",
        "the plan must be exactly the six stages; plan was:\n{plan}"
    );
}

/// `--protocol` adds exactly two stages under `--no-default-features
/// --features luajit` --- a clippy immediately after `clippy` and the
/// same sweep immediately after `sweep` --- and changes nothing else.
///
/// **The lint half is the one this file could not have caught before.**
/// Until 2026-09-09 `--protocol` added the sweep alone, and no plan this
/// script prints denied warnings outside the default feature set:
/// `clippy` runs under default features and `sweep-luajit` passes no
/// `RUSTFLAGS`, so a warning reachable only without `crdt` was invisible
/// to every local plan. E2 shipped exactly that --- a helper at module
/// scope in `tests/gui_desktop_basics_acceptance.rs` whose only caller
/// was `#[cfg(feature = "crdt")]` --- and two `-D warnings` CI legs went
/// red on it while `cargo test --no-default-features --features luajit
/// --no-run` finished green. The stage is CI's `Lint (luajit)` second
/// step verbatim, so the two are one predicate.
#[test]
fn protocol_adds_the_luajit_clippy_and_the_luajit_sweep_and_nothing_else() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (default_plan, _, ok) = run(root.path(), &["--print-plan-named"]);
    assert!(ok);
    let (proto_plan, err, ok) = run(root.path(), &["--protocol", "--print-plan-named"]);
    assert!(
        ok,
        "--protocol --print-plan-named must succeed; stderr:\n{err}"
    );

    let default_lines: Vec<&str> = default_plan.lines().collect();
    let proto_lines: Vec<&str> = proto_plan.lines().collect();
    assert_eq!(
        proto_lines.len(),
        default_lines.len() + 2,
        "--protocol adds two stages; plans were:\n{default_plan}\n---\n{proto_plan}"
    );

    let clippy = default_lines
        .iter()
        .position(|l| l.starts_with("clippy\t"))
        .expect("the default plan has a clippy");
    let sweep = default_lines
        .iter()
        .position(|l| l.starts_with("sweep\t"))
        .expect("the default plan has a sweep");

    // Everything up to and including `clippy` is untouched.
    assert_eq!(&proto_lines[..=clippy], &default_lines[..=clippy]);
    // Then the lint under the opt-out feature set, with `-D warnings` in
    // the command itself so a plan reader sees the denial.
    assert_eq!(
        proto_lines[clippy + 1],
        "clippy-luajit\tcargo clippy --workspace --all-targets --no-default-features \
         --features luajit -- -D warnings",
        "plan was:\n{proto_plan}"
    );
    // The middle of the plan --- doc, build, sweep --- is untouched,
    // shifted by the one added line.
    assert_eq!(
        &proto_lines[clippy + 2..=sweep + 1],
        &default_lines[clippy + 1..=sweep]
    );
    assert_eq!(
        proto_lines[sweep + 2],
        "sweep-luajit\tPMACS_REQUIRE_GPU=1 cargo test --workspace --no-default-features \
         --features luajit --no-fail-fast -- --skip basedpyright",
        "plan was:\n{proto_plan}"
    );
    assert_eq!(&proto_lines[sweep + 3..], &default_lines[sweep + 1..]);
}

/// **Every feature set the plan builds is linted with `-D warnings`.**
///
/// Stated as a property over the plan rather than as a list of stages,
/// so a later feature set added to `--protocol` cannot arrive without
/// its lint: for each distinct `--no-default-features --features …`
/// spelling any `cargo test` stage uses, some clippy stage must use the
/// same spelling and deny warnings. The default sweep's (absent) feature
/// flags pair with the default `clippy` the same way.
///
/// This is the assertion that would have failed before 2026-09-09: the
/// `--protocol` plan then had a `luajit` sweep and no `luajit` lint.
#[test]
fn every_feature_set_the_plan_sweeps_is_also_linted_with_denied_warnings() {
    /// A command's feature configuration, canonicalized so a clippy line
    /// and a sweep line that build the same code compare equal. Token
    /// based rather than substring based: the two commands differ in
    /// every other flag, and `--no-fail-fast` sits between `--features`
    /// and the `--` in one of them but not the other.
    ///
    /// Declared before the first statement, which
    /// `clippy::items_after_statements` requires and which is the same
    /// placement rule the gated-test helpers in `tests/` follow.
    fn feature_set(line: &str) -> String {
        let mut toks = line.split_whitespace();
        let mut no_default = false;
        let mut features = String::new();
        while let Some(t) = toks.next() {
            match t {
                "--no-default-features" => no_default = true,
                "--features" => features = toks.next().unwrap_or_default().to_owned(),
                _ => {}
            }
        }
        format!("no_default={no_default} features={features}")
    }

    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");

    for flags in [vec!["--print-plan"], vec!["--protocol", "--print-plan"]] {
        let (plan, err, ok) = run(root.path(), &flags);
        assert!(ok, "{flags:?} must succeed; stderr:\n{err}");
        let lints: Vec<String> = plan
            .lines()
            .filter(|l| l.contains("cargo clippy") && l.contains("-D warnings"))
            .map(feature_set)
            .collect();
        for sweep in plan.lines().filter(|l| l.contains("cargo test")) {
            let set = feature_set(sweep);
            assert!(
                lints.contains(&set),
                "the plan sweeps the feature set {set:?} but no clippy stage denies \
                 warnings under it, so a warning only that build shows cannot fail \
                 this plan. Lints cover {lints:?}; plan was:\n{plan}"
            );
        }
    }
}

/// Each test selector appears in one `cargo test` invocation per run.
///
/// The plan this replaced ran `--lib`, `--lib --features crdt`, the m4
/// suite and `pmacs-gpu` as their own stages and then swept the
/// workspace, so every unique test executed between 1.65 and 3 times.
/// One `cargo test` line without `--protocol`, two with it, and the two
/// differ in their feature set, so no test binary runs twice under one
/// configuration.
#[test]
fn every_test_selector_appears_once_in_a_run() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (plan, _, _) = run(root.path(), &["--print-plan"]);
    let tests: Vec<&str> = plan.lines().filter(|l| l.contains("cargo test")).collect();
    assert_eq!(
        tests.len(),
        1,
        "one cargo test invocation without --protocol; plan was:\n{plan}"
    );
    assert!(
        tests[0].contains("--workspace"),
        "the one invocation must sweep the whole workspace, so pmacs-protocol \
         and pmacs-gpu are not dropped; plan was:\n{plan}"
    );

    let (plan, _, _) = run(root.path(), &["--protocol", "--print-plan"]);
    let tests: Vec<&str> = plan.lines().filter(|l| l.contains("cargo test")).collect();
    assert_eq!(tests.len(), 2, "two with --protocol; plan was:\n{plan}");
    assert_ne!(
        tests[0].contains("--no-default-features"),
        tests[1].contains("--no-default-features"),
        "the two sweeps must be different feature configurations; plan was:\n{plan}"
    );
}

/// The sweep arms the GPU and skips basedpyright.
///
/// `PMACS_REQUIRE_GPU=1` in the command itself, not merely exported: a
/// machine with no Vulkan adapter fails the sweep rather than passing it
/// with every render test silently skipped. `--skip basedpyright` stays
/// because that server is never armed and its one test hangs without it.
#[test]
fn the_sweep_arms_the_gpu_and_skips_basedpyright() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    for flags in [vec!["--print-plan"], vec!["--protocol", "--print-plan"]] {
        let (plan, _, _) = run(root.path(), &flags);
        for line in plan.lines().filter(|l| l.contains("cargo test")) {
            assert!(
                line.starts_with("PMACS_REQUIRE_GPU=1 "),
                "every sweep arms the GPU in its own command; line was:\n{line}"
            );
            assert!(
                line.ends_with("-- --skip basedpyright"),
                "every sweep skips basedpyright; line was:\n{line}"
            );
            assert!(
                line.contains("--no-fail-fast"),
                "every sweep reports every failure, not the first; line was:\n{line}"
            );
        }
    }
}

/// The build precedes the sweep unconditionally.
///
/// The sweep spawns `pmacs-gpu` as a process and no `cargo test`
/// invocation produces that binary, so the build is a precondition of
/// the sweep on every run, not only under `--protocol`. A separate step,
/// so a build failure is attributed to `build` and not to `sweep`.
#[test]
fn the_build_is_a_named_step_immediately_before_the_sweep() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (plan, _, _) = run(root.path(), &["--print-plan-named"]);
    let lines: Vec<&str> = plan.lines().collect();
    let build = lines
        .iter()
        .position(|l| *l == "build\tcargo build --workspace")
        .unwrap_or_else(|| panic!("no `build` step with the workspace build; plan was:\n{plan}"));
    assert!(
        lines[build + 1].starts_with("sweep\t"),
        "the sweep must immediately follow the build; plan was:\n{plan}"
    );
}

/// `--acceptance` is gone with the plan it belonged to. An argument the
/// script does not know is refused at parse time, before any gate runs.
#[test]
fn acceptance_is_no_longer_an_argument() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (out, err, ok) = run(
        root.path(),
        &["--acceptance", "m4_acceptance", "--print-plan"],
    );
    assert!(!ok, "--acceptance must be refused; stdout:\n{out}");
    assert!(
        err.contains("unknown argument: --acceptance"),
        "and named as unknown; stderr:\n{err}"
    );
    assert!(out.is_empty(), "no plan may be printed; stdout:\n{out}");
}

/// Every `PMACS_REQUIRE_*` variable the tree names has a row in the
/// script's arming table, so a new tool-gated test cannot be left
/// silently unarmed by the gate.
///
/// The table is data inside the script, read here as text; the tree's
/// variables come from `git grep`. Neither side is a second
/// implementation of the other.
#[test]
fn every_require_variable_in_the_tree_has_an_arming_row() {
    let script = std::fs::read_to_string(gate()).expect("read scripts/gate");
    let table_start = script
        .find("arming_table() {")
        .expect("the script has an arming table");
    let table = &script[table_start..];
    let table = &table[..table.find("\nEOF\n").expect("heredoc end")];
    let rows: std::collections::BTreeSet<&str> = table
        .lines()
        .filter(|l| l.starts_with("PMACS_REQUIRE_"))
        .map(|l| l.split(' ').next().unwrap())
        .collect();

    let grep = Command::new("git")
        .args([
            "grep",
            "-h",
            "-o",
            "-E",
            "PMACS_REQUIRE_[A-Z_]+",
            "--",
            "src",
            "tests",
            "pmacs-gpu/src",
        ])
        .current_dir(repo_root())
        .output()
        .expect("git grep");
    let tree: std::collections::BTreeSet<&str> = std::str::from_utf8(&grep.stdout)
        .expect("utf-8")
        .lines()
        .collect();
    assert!(!tree.is_empty(), "the tree names at least one variable");
    let missing: Vec<&&str> = tree.difference(&rows).collect();
    assert!(
        missing.is_empty(),
        "variables named in the tree with no arming row: {missing:?}; rows are {rows:?}"
    );
}

/// The arming report names an unarmed variable with the tool it lacks
/// and the suites that will skip, and arms the rest.
///
/// Driven with a PATH holding only `git` and the shell's needs, so the
/// LSP servers are absent whatever the machine has installed; the
/// report is printed without running a stage.
#[test]
fn the_arming_report_names_the_unarmed_variable_and_its_suites() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let bin = shell_tools_and_a_setsid_stub(root.path());
    let out = Command::new(gate())
        .arg("--print-arming")
        .current_dir(repo_root())
        .env("PATH", &bin)
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .output()
        .expect("run gate --print-arming");
    let report = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "report:\n{report}");
    assert!(
        report.contains("gate: armed      PMACS_REQUIRE_GPU"),
        "the GPU is always armed; report:\n{report}"
    );
    assert!(
        report.contains("gate: armed      PMACS_REQUIRE_SETSID"),
        "a present tool arms its variable; report:\n{report}"
    );
    let lsp = report
        .lines()
        .find(|l| l.contains("PMACS_REQUIRE_LSP"))
        .unwrap_or_else(|| panic!("the report must mention PMACS_REQUIRE_LSP; report:\n{report}"));
    assert!(
        lsp.starts_with("gate: unarmed    PMACS_REQUIRE_LSP") && lsp.contains("rust-analyzer"),
        "an absent tool leaves its variable unarmed and is named; line was:\n{lsp}"
    );
    assert!(
        lsp.contains("tests/m4_acceptance.rs"),
        "the suites that will skip are named; line was:\n{lsp}"
    );
    assert!(
        report.contains("gate: unarmed    PMACS_REQUIRE_PYRIGHT"),
        "basedpyright is never armed and the report says so; report:\n{report}"
    );
}

/// A `bin` directory under `root` holding links to the tools the gate's
/// shell needs and nothing else, so the LSP servers, basedpyright and
/// cargo are absent whatever the machine has installed; and a `setsid`
/// stub.
fn shell_tools_and_a_setsid_stub(root: &Path) -> PathBuf {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).expect("bin");
    for tool in [
        "git",
        "sh",
        "awk",
        "sed",
        "grep",
        "tr",
        "cat",
        "cut",
        "basename",
        "dirname",
        "mktemp",
        "date",
        "sha256sum",
        "wc",
        "cmp",
        "rm",
        "mkdir",
        "tee",
    ] {
        let found = Command::new("sh")
            .arg("-c")
            .arg(format!("command -v {tool}"))
            .output()
            .expect("command -v");
        let path = String::from_utf8_lossy(&found.stdout).trim().to_owned();
        if !path.is_empty() {
            std::os::unix::fs::symlink(&path, bin.join(tool)).expect("symlink tool");
        }
    }
    // `setsid` is the tool under assertion in both rows, so the test
    // provides it rather than borrowing the host's (macOS has none): an
    // executable stub is present in the sense the gate checks, `command
    // -v`, and neither report runs anything that would call it.
    let stub = bin.join("setsid");
    std::fs::write(&stub, "#!/bin/sh\nexit 0\n").expect("setsid stub");
    std::fs::set_permissions(&stub, std::os::unix::fs::PermissionsExt::from_mode(0o755))
        .expect("stub mode");
    bin
}

/// `--print-arming-env` reports the variables as the environment sets
/// them, which is how a CI leg arms (its workflow's `env`), not as the
/// gate would arm them by presence: set with its tool present is armed,
/// set without it is named as failing, and unset without its tool is
/// named as returning early and reading `ok`, with its suites. An empty
/// value is unset, as `support::armed` reads it and as the workflow's
/// `cond && '1' || ''` spelling leaves it on the macOS legs.
///
/// Driven with a cleared environment and a `PATH` of the shell's needs
/// and a `setsid` stub, so no LSP server, basedpyright or cargo is
/// found whatever the machine has.
#[test]
fn the_environment_arming_report_reads_the_variables_a_leg_sets() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let bin = shell_tools_and_a_setsid_stub(root.path());
    let mut cmd = Command::new(gate());
    cmd.arg("--print-arming-env")
        .current_dir(repo_root())
        .env_clear()
        .env("PATH", &bin)
        .env("PMACS_GATE_TARGET_ROOT", root.path())
        .env("PMACS_REQUIRE_SETSID", "1")
        .env("PMACS_REQUIRE_LSP", "1")
        .env("PMACS_REQUIRE_SHELLS", "");
    if let Some(home) = std::env::var_os("HOME") {
        cmd.env("HOME", home);
    }
    let out = cmd.output().expect("run gate --print-arming-env");
    let report = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "report:\n{report}");
    let line = |var: &str| -> String {
        report
            .lines()
            .find(|l| l.contains(&format!("{var}:")) || l.contains(&format!("{var} (")))
            .unwrap_or_else(|| panic!("the report must mention {var}; report:\n{report}"))
            .to_owned()
    };
    assert_eq!(
        line("PMACS_REQUIRE_SETSID"),
        "gate: armed      PMACS_REQUIRE_SETSID (set; setsid present)",
        "set, with its tool present, is armed"
    );
    let lsp = line("PMACS_REQUIRE_LSP");
    assert!(
        lsp.starts_with("gate: armed      PMACS_REQUIRE_LSP (set) but not installed:")
            && lsp.contains("rust-analyzer")
            && lsp.contains("fails"),
        "set, with its tool absent, is named as failing; line was:\n{lsp}"
    );
    let pyright = line("PMACS_REQUIRE_PYRIGHT");
    assert!(
        pyright.starts_with(
            "gate: unarmed    PMACS_REQUIRE_PYRIGHT: unset and not installed: basedpyright-langserver;"
        ) && pyright.contains("returns and reads ok")
            && pyright.contains("tests/m4_acceptance.rs"),
        "unset, with its tool absent: the rows return early and read ok, and the suites are \
         named, not 'skipped by name', which only the gate's sweep does; line was:\n{pyright}"
    );
    let shells = line("PMACS_REQUIRE_SHELLS");
    assert!(
        shells.starts_with("gate: unarmed    PMACS_REQUIRE_SHELLS: unset"),
        "an empty value is unset; line was:\n{shells}"
    );
    let gpu = line("PMACS_REQUIRE_GPU");
    assert!(
        gpu.starts_with("gate: unarmed    PMACS_REQUIRE_GPU: unset;")
            && gpu.contains("returns and reads ok"),
        "the GPU is not armed by this mode either; line was:\n{gpu}"
    );
    let cargo = line("PMACS_REQUIRE_CARGO_BUILD");
    assert!(
        cargo.starts_with(
            "gate: unarmed    PMACS_REQUIRE_CARGO_BUILD: unset and not installed: cargo"
        ),
        "unset is reported as unset, never as what the gate would arm; line was:\n{cargo}"
    );
}

/// `--perf` adds exactly one stage, `scripts/perf-budgets`, after the
/// sweep and before diff-check, and changes nothing else. Budgets are
/// `#[ignore]` and never part of the sweep, so this is the only plan
/// that runs a wall-clock assertion.
#[test]
fn perf_adds_exactly_the_budget_stage_before_diff_check() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (default_plan, _, ok) = run(root.path(), &["--print-plan-named"]);
    assert!(ok);
    let (perf_plan, err, ok) = run(root.path(), &["--perf", "--print-plan-named"]);
    assert!(ok, "--perf --print-plan-named must succeed; stderr:\n{err}");
    let default_lines: Vec<&str> = default_plan.lines().collect();
    let perf_lines: Vec<&str> = perf_plan.lines().collect();
    assert_eq!(
        perf_lines.len(),
        default_lines.len() + 1,
        "plan was:\n{perf_plan}"
    );
    let n = perf_lines.len();
    assert_eq!(&perf_lines[..n - 2], &default_lines[..n - 2]);
    assert_eq!(
        perf_lines[n - 2],
        "perf\tscripts/perf-budgets",
        "plan was:\n{perf_plan}"
    );
    assert_eq!(perf_lines[n - 1], default_lines[n - 2]);
}

/// The budget list names only tests that exist and are `#[ignore]`, so
/// a renamed budget cannot silently leave the list. Read from the script
/// text and compared with the tree's `#[ignore = "wall-clock budget…"]`
/// attributes.
#[test]
fn every_budget_in_the_list_is_an_ignored_test_in_the_tree() {
    let script = std::fs::read_to_string(repo_root().join("scripts/perf-budgets"))
        .expect("read scripts/perf-budgets");
    let start = script.find("budgets() {").expect("budget list");
    let list = &script[start..];
    let list = &list[..list.find("\nEOF\n").expect("heredoc end")];
    let listed: std::collections::BTreeSet<String> = list
        .lines()
        .filter(|l| l.starts_with("--"))
        .flat_map(|l| {
            l.split('\t')
                .nth(1)
                .expect("names after the tab")
                .split(' ')
                .map(|n| n.rsplit("::").next().unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(
        listed.len() >= 10,
        "the list has at least ten budgets: {listed:?}"
    );

    let grep = Command::new("git")
        .args([
            "grep",
            "-A1",
            "-h",
            "-F",
            "#[ignore = \"wall-clock budget",
            "--",
            "src",
            "tests",
        ])
        .current_dir(repo_root())
        .output()
        .expect("git grep");
    let ignored: std::collections::BTreeSet<String> = String::from_utf8_lossy(&grep.stdout)
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            l.strip_prefix("fn ")
                .and_then(|rest| rest.split('(').next())
                .map(str::to_owned)
        })
        .collect();
    let unlisted: Vec<&String> = ignored.difference(&listed).collect();
    let missing: Vec<&String> = listed.difference(&ignored).collect();
    assert!(
        unlisted.is_empty() && missing.is_empty(),
        "budgets marked #[ignore] but not listed: {unlisted:?}; listed but not marked: {missing:?}"
    );
}

/// `--docs` is the documentation-only plan: fmt, doc, the
/// documentation-consistency test and diff-check, in that order and
/// nothing else. A change confined to markdown has nothing for the rest
/// of the sweep to find; the doc stage is where a markdown-shaped change
/// in a doc comment fails, and `docs_consistency` is where a change to
/// the documentation itself does.
///
/// **The test target is the load-bearing line here.** Without it this
/// plan validated a documentation change with nothing that reads
/// documentation: `docs/invariants.md`'s line cap and
/// `docs/divergences.md`'s existence are pinned in that one target and
/// nowhere else, and a change to exactly those two files is what routes
/// a run through `--docs`. Measured before the stage existed:
/// `docs/invariants.md` padded to 304 lines passed `--docs` while
/// `invariants_md_stays_under_its_line_cap` failed when run directly.
#[test]
fn docs_runs_fmt_doc_the_docs_test_and_diff_check() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (plan, err, ok) = run(root.path(), &["--docs", "--print-plan-named"]);
    assert!(ok, "--docs --print-plan-named must succeed; stderr:\n{err}");
    assert_eq!(
        plan,
        "fmt\tcargo fmt --check\n\
         doc\tRUSTDOCFLAGS=-Dwarnings cargo doc --workspace --no-deps\n\
         docs-test\tcargo test --test docs_consistency\n\
         diff-check\tgit diff --check\n",
        "plan was:\n{plan}"
    );
}

/// **`--docs` is a mode; `--protocol` and `--perf` are modifiers of the
/// full plan; asking for both is a usage error, not a smaller run.**
///
/// It was *accepted and dropped* until 2026-09-08. `emit_plan` returns
/// from its `--docs` branch before either modifier is consulted, so
/// `scripts/gate --protocol --docs` emitted the four documentation
/// stages, ran them, printed `gate: all gates passed` and exited
/// **zero**. Nothing in the output said a flag had been ignored: a
/// caller who asked for the protocol sweep got no sweep at all and a
/// green verdict for the ask. That combination was written into two
/// session prompts before a review round found it by reading the
/// emitter — nobody could have found it by running it, which is the
/// point.
///
/// **The refusal is at parse time, so it binds the print modes too.** A
/// plan *printed* for a combination the runner would not honour is the
/// same false evidence in a cheaper form, and `--print-plan-named` is
/// exactly what a session reaches for to record what it is about to
/// run. Exit 2, never 1: this is a request the interface does not have,
/// the same class as an unknown argument, and it must be
/// distinguishable from a gate that ran and failed.
#[test]
fn docs_refuses_the_full_plan_modifiers_rather_than_discarding_them() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");

    for args in [
        vec!["--protocol", "--docs"],
        vec!["--docs", "--protocol"],
        vec!["--perf", "--docs"],
        vec!["--docs", "--perf"],
        vec!["--protocol", "--perf", "--docs"],
        vec!["--protocol", "--docs", "--print-plan"],
        vec!["--docs", "--perf", "--print-plan-named"],
    ] {
        let (out, err, code) = run_code(root.path(), &args);
        assert_eq!(
            code,
            Some(2),
            "{args:?} must be a usage error (exit 2), never a run and never \
             a plan; stdout:\n{out}stderr:\n{err}"
        );
        assert!(
            out.is_empty(),
            "{args:?} must print NO plan --- a printed plan for a discarded \
             flag is the defect itself; stdout:\n{out}"
        );
        assert!(
            err.contains("--docs") && err.contains("cannot be combined"),
            "{args:?} must say which flags conflict, so the caller can tell \
             this from an unknown argument; stderr:\n{err}"
        );
        assert!(
            err.contains("--protocol") && err.contains("--perf"),
            "{args:?} must name both modifiers by name; stderr:\n{err}"
        );
    }

    // And the four plans that remain legal are untouched: the refusal
    // must not be a blanket rejection of the modifiers.
    for args in [
        vec!["--docs", "--print-plan-named"],
        vec!["--protocol", "--print-plan-named"],
        vec!["--perf", "--print-plan-named"],
        vec!["--protocol", "--perf", "--print-plan-named"],
    ] {
        let (plan, err, code) = run_code(root.path(), &args);
        assert_eq!(code, Some(0), "{args:?} must still succeed; stderr:\n{err}");
        assert!(!plan.is_empty(), "{args:?} must still print its plan");
    }
}

/// A run writes the invocation it was asked for into its log directory,
/// one argument per line with the script first, so a recorded green can
/// be audited afterwards for WHICH plan it validated. `plan.txt` says
/// what ran; before this nothing said what was asked, and the two
/// differed silently: `--docs` and the once-accepted `--protocol --docs`
/// produced byte-identical four-line plans, so a green recorded against
/// the wrong spelling could not be told from one recorded against the
/// right one.
#[test]
fn the_log_directory_records_the_invocation_verbatim() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (_out, err, _ok) = run(root.path(), &["--self-test"]);
    let logdir = Path::new(
        err.lines()
            .find_map(|l| l.split_once("log: ").map(|(_, p)| p.trim()))
            .unwrap_or_else(|| panic!("expected a log path; stderr:\n{err}")),
    )
    .parent()
    .expect("log directory")
    .to_path_buf();
    let argv = std::fs::read_to_string(logdir.join("argv.txt")).unwrap_or_else(|e| {
        panic!(
            "argv.txt must be written beside plan.txt in {}: {e}",
            logdir.display()
        )
    });
    let lines: Vec<&str> = argv.lines().collect();
    assert_eq!(
        lines.len(),
        2,
        "one line per argument with the script first; was:\n{argv}"
    );
    assert!(
        lines[0].ends_with("scripts/gate"),
        "the first line names the script as invoked; was {}",
        lines[0]
    );
    assert_eq!(
        lines[1], "--self-test",
        "the argument as given; was:\n{argv}"
    );
    assert!(
        logdir.join("plan.txt").is_file(),
        "and plan.txt sits beside it, so what ran and what was asked can be compared"
    );
}

// --- Derivation, marker, canonical paths --------------------------------

#[test]
fn printing_the_target_dir_creates_nothing() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (dir, _, ok) = run(root.path(), &["--print-target-dir"]);
    assert!(ok, "--print-target-dir must succeed");
    assert!(!dir.trim().is_empty(), "it must print a path");
    assert!(
        !Path::new(dir.trim()).exists(),
        "--print-target-dir must be pure — it printed {dir} and created it"
    );
}

#[test]
fn init_writes_the_ownership_marker_and_is_idempotent() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (dir, _, ok) = run(root.path(), &["--init"]);
    assert!(ok, "--init must succeed");
    let dir = PathBuf::from(dir.trim());

    let marker = dir.join(".pmacs-gate-target");
    assert!(marker.is_file(), "the ownership marker must exist");
    let owner = std::fs::read_to_string(&marker).expect("read marker");
    // Canonical form (§2.5): what prune compares against.
    let expected = repo_root().canonicalize().expect("canonicalize repo root");
    assert_eq!(
        owner.trim(),
        expected.to_string_lossy(),
        "the marker must record the CANONICAL worktree path"
    );

    run(root.path(), &["--init"]);
    let n = std::fs::read_dir(root.path())
        .expect("read root")
        .filter(|e| e.as_ref().is_ok_and(|e| e.path().is_dir()))
        .count();
    assert_eq!(n, 1, "--init must be idempotent");
}

/// **The case that deletes a live lane's artifacts if derivation is not
/// canonical.** Reaching one worktree through a symlink must derive the
/// same directory. If the hash came from an uncanonicalized `$PWD`, the
/// symlinked spelling would derive a *different* directory whose marker
/// records the *canonical* path — a second build directory for a live
/// worktree, indistinguishable from an orphan.
///
/// **This currently passes for a reason the script does not control**,
/// and saying so is more useful than implying otherwise: measured here,
/// `git rev-parse --show-toplevel` already returns a resolved physical
/// path, so the derivation is canonical before `canon()` touches it.
/// Removing `canon()` does not make this test fail today. It pins the
/// **property**, which is what must hold — not the mechanism, which is
/// belt-and-braces against git's behaviour not being contractual.
#[test]
fn a_symlinked_spelling_of_a_worktree_derives_the_same_directory() {
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let link_home = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let link = link_home.path().join("via-symlink");
    if std::os::unix::fs::symlink(repo_root(), &link).is_err() {
        return; // no symlink support; nothing to assert
    }

    let (direct, _, _) = run(root.path(), &["--print-target-dir"]);
    let (through_link, _, _) = run_in(&link, root.path(), &["--print-target-dir"]);
    assert_eq!(
        direct.trim(),
        through_link.trim(),
        "two spellings of one worktree must share one build directory"
    );
}

// --- Pruning ------------------------------------------------------------

/// Build a managed root holding three entries: one orphan (eligible),
/// one unmarked look-alike, and one owned by a live worktree.
fn prune_fixture(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let orphan = root.join("gone-00000000");
    std::fs::create_dir_all(&orphan).expect("mkdir orphan");
    std::fs::write(
        orphan.join(".pmacs-gate-target"),
        format!("{}\n", root.join("no-such-worktree").display()),
    )
    .expect("write orphan marker");

    let lookalike = root.join("pmacs-deadbeef");
    std::fs::create_dir_all(&lookalike).expect("mkdir lookalike");

    let (live, _, _) = run(root, &["--init"]);
    (orphan, lookalike, PathBuf::from(live.trim()))
}

#[test]
fn prune_is_a_dry_run_by_default_and_deletes_nothing() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (orphan, lookalike, live) = prune_fixture(root.path());

    let (out, _, ok) = run(root.path(), &["--prune"]);
    assert!(ok, "--prune must succeed");
    assert!(
        out.contains("WOULD delete") && out.contains(&orphan.to_string_lossy().to_string()),
        "the orphan must be named; output was:\n{out}"
    );
    assert!(
        orphan.exists() && lookalike.exists() && live.exists(),
        "a dry run must delete nothing"
    );
}

#[test]
fn force_deletes_only_the_orphan() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (orphan, lookalike, live) = prune_fixture(root.path());

    let (out, _, ok) = run(root.path(), &["--prune", "--force"]);
    assert!(ok, "output was:\n{out}");
    assert!(!orphan.exists(), "the orphan must be gone");
    assert!(
        lookalike.exists(),
        "a directory that merely RESEMBLES a managed one must never be touched"
    );
    assert!(live.exists(), "a live worktree's directory must survive");
}

/// **A `prunable` worktree record counts as DEAD**, and nothing else in
/// this suite would catch getting it wrong.
///
/// `git worktree list --porcelain` keeps reporting a worktree that was
/// registered but whose directory was deleted without
/// `git worktree remove` — it adds a `prunable <reason>` line to that
/// record. Treating every *listed* path as live would make exactly the
/// directories most worth reclaiming permanently ineligible, silently.
///
/// The other prune tests use a marker pointing at a path git never knew
/// about, so they cannot distinguish "absent from the list" from "listed
/// but prunable". This one registers a real worktree first.
///
/// **Guarded twice, deliberately.** `live_worktrees` also drops any path
/// it cannot enter, so a deleted directory is excluded even if the
/// `prunable` line were ignored — which is why mutating that line away
/// does not fail this test. The check stays because `prunable` is
/// reported for causes *other* than a missing directory (a gitdir file
/// pointing elsewhere, for one), and those the path filter would miss.
/// Deregisters probe worktrees on the way out **even if an assertion
/// panics**. Cleanup written after the asserts would be skipped by the
/// unwind, leaving the real repository carrying a stale record.
struct WorktreePruneGuard;

impl Drop for WorktreePruneGuard {
    fn drop(&mut self) {
        let _ = Command::new("git")
            .args(["worktree", "prune"])
            .current_dir(repo_root())
            .output();
    }
}

#[test]
fn a_registered_worktree_whose_directory_was_deleted_is_prunable() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let home = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let wt = home.path().join("gate-prunable-probe");

    let added = Command::new("git")
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&wt)
        .arg("HEAD")
        .current_dir(repo_root())
        .output()
        .expect("git worktree add");
    // A HARD failure, not a silent return. Skipping here would make the
    // one test that covers `prunable` handling report green on a machine
    // where it never ran — the failure mode this whole suite exists to
    // avoid.
    assert!(
        added.status.success(),
        "could not register a probe worktree, so this test proved nothing:\n{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let _guard = WorktreePruneGuard;

    let (dir, _, ok) = run_in(&wt, root.path(), &["--init"]);
    let dir = PathBuf::from(dir.trim());
    assert!(ok && dir.is_dir(), "--init in the probe worktree");

    // Deleted WITHOUT `git worktree remove`: still registered, and now
    // reported with a `prunable` line.
    std::fs::remove_dir_all(&wt).expect("remove the worktree directory");

    let (out, _, ok) = run(root.path(), &["--prune", "--force"]);
    assert!(ok, "prune must succeed; output was:\n{out}");
    assert!(
        !dir.exists(),
        "a `prunable` record is not a live worktree — its build directory \
         must be reclaimable, or orphans accumulate forever. Output was:\n{out}"
    );
}

// --- Refusals: the two ways prune and the plan could do harm -----------

/// **The data-loss case.** Pruning decides what to delete by subtracting
/// the live worktree set from the managed root. Run from outside any
/// repository, that set cannot be established — and the first version of
/// this script masked the failure with `|| true`, making the set *empty*,
/// which marks **every** managed directory an orphan. `--prune --force`
/// would then have deleted all of them, including live lanes' artifacts.
///
/// The correct answer to "I cannot tell what is live" is to refuse.
///
/// **Two guards, deliberately redundant.** The script refuses both when
/// `git rev-parse --show-toplevel` fails and when `live_worktrees`
/// cannot enumerate — either alone satisfies this test, so mutating
/// away one at a time reads as "vacuous". Removing **both** fails it.
/// Recorded so a later reader does not delete one of them on the
/// grounds that no test noticed.
#[test]
fn prune_outside_a_repository_refuses_and_every_directory_survives() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (orphan, lookalike, live) = prune_fixture(root.path());
    let outside = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");

    // Sanity: the fixture's orphan really is eligible from inside a repo.
    let (inside, _, _) = run(root.path(), &["--prune"]);
    assert!(
        inside.contains("WOULD delete"),
        "fixture is not discriminating — nothing was eligible:\n{inside}"
    );

    let (out, err, ok) = run_in(outside.path(), root.path(), &["--prune", "--force"]);
    assert!(
        !ok,
        "pruning from outside a repository must FAIL, not proceed:\n{out}{err}"
    );
    assert!(
        err.contains("refusing to prune"),
        "the refusal must say why; stderr was:\n{err}"
    );
    assert!(
        orphan.exists() && lookalike.exists() && live.exists(),
        "nothing may be deleted when the live set is unknown"
    );
}

/// The marker is documented as one line. Reading only its first line
/// would accept a corrupted or hand-edited file and then delete a
/// directory on the strength of a file the script did not understand.
#[test]
fn a_multi_line_marker_is_refused_rather_than_read_head_first() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let bad = root.path().join("bad-00000000");
    std::fs::create_dir_all(&bad).expect("mkdir");
    std::fs::write(
        bad.join(".pmacs-gate-target"),
        format!(
            "{}\nstray second line\n",
            root.path().join("gone").display()
        ),
    )
    .expect("write marker");

    let (out, _, ok) = run(root.path(), &["--prune", "--force"]);
    assert!(ok, "output was:\n{out}");
    assert!(
        bad.exists(),
        "a malformed marker must not authorise deletion"
    );
    assert!(
        out.contains("not exactly one line"),
        "the skip reason must name the problem; output was:\n{out}"
    );
}

/// Skips are reported with reasons. A prune that quietly ignores things
/// is how one learns too late that the marker was never written.
#[test]
fn skipped_directories_are_reported_with_a_reason() {
    let _serial = serialize_worktree_list();
    let root = tempfile::Builder::new()
        .prefix("g-")
        .tempdir_in(short_root_base())
        .expect("tempdir");
    let (_, lookalike, _) = prune_fixture(root.path());

    let (out, _, _) = run(root.path(), &["--prune"]);
    assert!(
        out.contains(&lookalike.to_string_lossy().to_string())
            && out.contains("no readable .pmacs-gate-target"),
        "the unmarked directory must be named with its reason; output was:\n{out}"
    );
    assert!(
        out.contains("worktree is live"),
        "the live one must be named with its reason too; output was:\n{out}"
    );
}

// CI's own helper scripts (the cache-budget pull request's addendum): the
// disk the Ubuntu test legs print around their build (#328, #331) and the
// bounded `apt-get update` (#330). Both run only on CI, so these rows hold
// their shape and their wiring here, where a change to them is made.

/// The job named `job` in `ci.yml`, from its header to the next job's.
fn ci_job(workflow: &str, job: &str) -> String {
    let header = format!("\n  {job}:\n");
    let start = workflow
        .find(&header)
        .unwrap_or_else(|| panic!("ci.yml has a `{job}` job"));
    let body = &workflow[start + header.len()..];
    let end = body
        .match_indices("\n  ")
        .find(|(i, _)| {
            let line = &body[i + 3..];
            line.starts_with(|c: char| c.is_ascii_lowercase())
                && line.split('\n').next().is_some_and(|l| l.ends_with(':'))
        })
        .map_or(body.len(), |(i, _)| i);
    body[..end].to_owned()
}

/// `scripts/ci-disk` prints each filesystem once and each named
/// directory's size, in the form a red leg's log is read for, and exits 0
/// on anything it cannot read: a report that failed a leg would hide the
/// failure it is there to explain.
#[test]
fn ci_disk_prints_each_filesystem_and_directory_and_never_fails_a_leg() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sized = dir.path().join("sized");
    std::fs::create_dir(&sized).expect("mkdir");
    std::fs::write(sized.join("blob"), vec![7u8; 3 << 20]).expect("write");
    let out = Command::new(repo_root().join("scripts/ci-disk"))
        .arg("a row's label")
        .arg(&sized)
        .arg(dir.path().join("absent"))
        .output()
        .expect("run scripts/ci-disk");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "exit {:?}:\n{stdout}", out.status);
    let root = stdout
        .lines()
        .find(|l| l.starts_with("disk: a row's label: / on "))
        .unwrap_or_else(|| panic!("a line for `/`:\n{stdout}"));
    let figures = root.rsplit(": ").next().unwrap_or_default();
    let numbers: Vec<&str> = figures
        .split([' ', ',', '(', ')', '%'])
        .filter(|w| w.chars().all(|c| c.is_ascii_digit()) && !w.is_empty())
        .collect();
    assert!(
        figures.contains(" MB, ")
            && figures.contains(" used, ")
            && figures.contains(" available (")
            && numbers.len() == 4,
        "`N MB, N used, N available (P%)`: {root}"
    );
    let mounts: Vec<&str> = stdout
        .lines()
        .filter_map(|l| l.split(": ").nth(2))
        .filter_map(|l| l.split(" on ").next())
        .collect();
    let mut unique = mounts.clone();
    unique.dedup();
    assert_eq!(mounts, unique, "each filesystem once:\n{stdout}");
    let size = stdout
        .lines()
        .find(|l| {
            l.starts_with(&format!(
                "disk: a row's label: size of {}: ",
                sized.display()
            ))
        })
        .unwrap_or_else(|| panic!("a size line for the directory:\n{stdout}"));
    let mb: u64 = size
        .trim_end_matches(" MB")
        .rsplit(": ")
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("a size in MB: {size}"));
    assert!(mb >= 3, "the 3 MB written is counted: {size}");
    assert!(
        !stdout.contains("absent"),
        "a missing directory is skipped:\n{stdout}"
    );

    let bare = Command::new(repo_root().join("scripts/ci-disk"))
        .output()
        .expect("run scripts/ci-disk bare");
    assert!(
        bare.status.success() && bare.stdout.is_empty(),
        "no label: usage on stderr, and still exit 0"
    );
}

/// The Ubuntu test legs print the disk before and after the workspace
/// build and, whatever the tests did, after them: the `test` job's Linux
/// legs and `Test (crdt)`, the jobs #328 and #331 were seen on and beside.
#[test]
fn the_ubuntu_test_legs_print_the_disk_around_the_build_and_after_the_tests() {
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    for (job, build) in [
        (
            "test",
            "- run: cargo build --workspace --no-default-features ",
        ),
        ("crdt-test", "- run: cargo build --workspace\n"),
    ] {
        let body = ci_job(&workflow, job);
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("`{job}` holds `{needle}`"))
        };
        let before = at("scripts/ci-disk \"before the workspace build\" target");
        let built = at(build);
        let after = at("scripts/ci-disk \"after the workspace build\" target");
        let tests = at("- run: cargo test --all-targets ");
        let last = at("scripts/ci-disk \"after the tests\" target");
        assert!(
            before < built && built < after && after < tests && tests < last,
            "`{job}`: the disk before the build, after it, and after the tests"
        );
        let step = &body[body[..last].rfind("\n      - ").expect("a step")..last];
        assert!(
            step.contains("if: always()"),
            "`{job}`: the last report runs whatever the tests did:{step}"
        );
    }
}

/// `scripts/ci-free-disk` removes nothing at or above what a leg wants, and
/// below it names only toolchains no leg uses; it exits 0 on anything, since a
/// report that failed a leg would hide the shortage. `--dry-run` runs the
/// choice and removes nothing, so this row can run anywhere.
#[test]
fn ci_free_disk_acts_only_below_what_a_leg_wants_and_never_fails_it() {
    let run = |args: &[&str]| {
        let out = Command::new(repo_root().join("scripts/ci-free-disk"))
            .args(args)
            .output()
            .expect("run scripts/ci-free-disk");
        assert!(out.status.success(), "exit {:?} for {args:?}", out.status);
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    assert!(run(&[]).is_empty(), "no threshold: usage on stderr, exit 0");
    let enough = run(&["--dry-run", "0"]);
    assert!(
        enough.starts_with("disk: room: ") && enough.ends_with("wanted: nothing removed\n"),
        "at or above what is wanted it removes nothing: {enough}"
    );
    let short = run(&["--dry-run", "999999999"]);
    let paths: Vec<&str> = short
        .lines()
        .map(|l| {
            l.strip_prefix("disk: room: would remove ")
                .unwrap_or_else(|| panic!("each line names a path: {l}"))
        })
        .collect();
    assert!(paths.contains(&"/usr/local/lib/android"), "{paths:?}");
    for path in &paths {
        let lower = path.to_lowercase();
        for used in ["node", "go", "rust", "cargo", "python", "npm", "lua", "bin"] {
            assert!(
                !lower.split('/').any(|part| part == used),
                "`{path}` is a tool a test leg runs"
            );
        }
    }
}

/// Both Ubuntu test jobs make room before they print the disk and build, and
/// build with line tables, set before the cache step whose key hashes `CARGO_*`
/// (#328): the two together are what a small root holds, neither alone (E10m.7).
#[test]
fn the_ubuntu_test_legs_make_room_and_build_with_line_tables() {
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    for job in ["test", "crdt-test"] {
        let body = ci_job(&workflow, job);
        let at = |needle: &str| {
            body.find(needle)
                .unwrap_or_else(|| panic!("`{job}` holds `{needle}`"))
        };
        let room = at("run: scripts/ci-free-disk 45000");
        let before = at("scripts/ci-disk \"before the workspace build\" target");
        assert!(room < before, "`{job}`: room first, then the figure");
        let lines = at("line-tables-only");
        let cache = at("uses: Swatinem/rust-cache@v2");
        assert!(lines < cache, "`{job}`: the profile is in the cache's key");
    }
}

/// The `test` legs build the workspace without `--all-targets`. Their test
/// step is root-only, so the other crates' test targets built there were
/// never run, and they were the disk: a crdt leg's target reached 84 GB of
/// a 147,719 MB disk (#328, #331). `--workspace` stays, for the `pmacs-gpu`
/// binary the crdt legs spawn and no `cargo test` produces.
#[test]
fn the_test_legs_build_the_workspace_without_all_targets() {
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    let body = ci_job(&workflow, "test");
    let builds: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("- run: cargo build --workspace"))
        .collect();
    assert_eq!(builds.len(), 1, "one workspace build: {builds:?}");
    assert!(
        !builds[0].contains("--all-targets"),
        "the workspace build links no test targets the root-only test step never runs: {}",
        builds[0]
    );
}

/// The link the workspace build gave up is kept on one leg: the no-crdt
/// leg, the roomiest, builds the test targets of `pmacs-protocol`,
/// `pmacs-syntax` and `pmacs-parse-unit`, and prints the disk after them.
/// Its condition selects that leg alone: only the matrix's `include` has
/// an empty `crdt`.
#[test]
fn the_no_crdt_leg_links_the_small_crates_test_targets() {
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    let body = ci_job(&workflow, "test");
    let step = |needle: &str| {
        let at = body
            .find(needle)
            .unwrap_or_else(|| panic!("`test` holds `{needle}`"));
        let start = body[..at].rfind("\n      - ").expect("a step");
        let end = body[at..].find("\n      - ").map_or(body.len(), |e| at + e);
        body[start..end].to_owned()
    };
    for needle in [
        "run: cargo build -p pmacs-protocol -p pmacs-syntax -p pmacs-parse-unit --all-targets",
        "run: scripts/ci-disk \"after the small crates' test targets\" target",
    ] {
        let text = step(needle);
        assert!(
            text.contains("if: matrix.crdt == ''"),
            "the no-crdt leg alone runs `{needle}`:{text}"
        );
    }
    assert_eq!(
        body.matches("crdt: \"\"").count(),
        1,
        "one leg has an empty `crdt`, the no-crdt one"
    );
    let built = body
        .find("- run: cargo build --workspace")
        .expect("the build");
    let small = body
        .find("cargo build -p pmacs-protocol")
        .expect("the small crates");
    let tests = body
        .find("- run: cargo test --all-targets ")
        .expect("the tests");
    assert!(
        built < small && small < tests,
        "after the workspace build, before the tests"
    );
}

/// Both `pmacs-syntax` and `pmacs-parse-unit` sit outside the workspace
/// default members, so the root-only `cargo test` step never runs their
/// unit or worker-containment suites. The `test` job runs them explicitly
/// on the Linux no-crdt leg (where the small-crates build step above
/// already linked them at zero extra disk) and on one macOS leg (so the
/// reactive memory-watch path runs on macOS too).
#[test]
fn the_syntax_and_parse_unit_crates_run_on_linux_and_macos() {
    let workflow =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    let body = ci_job(&workflow, "test");
    let needle = "run: cargo test -p pmacs-syntax -p pmacs-parse-unit --all-targets --no-fail-fast";
    let at = body
        .find(needle)
        .unwrap_or_else(|| panic!("`test` holds `{needle}`"));
    let start = body[..at].rfind("\n      - ").expect("a step");
    let end = body[at..].find("\n      - ").map_or(body.len(), |e| at + e);
    let step = &body[start..end];
    assert!(
        step.contains("matrix.crdt == ''") && step.contains("runner.os == 'macOS'"),
        "the step must run on both the Linux no-crdt leg and a macOS leg:{step}"
    );
}

/// Subprocess entry for `gpu_probe_records_skips_and_treats_empty_require_gpu_as_unset`:
/// does nothing unless `PMACS_TEST_GPU_PROBE_CHILD` is set so the gate's
/// `PMACS_REQUIRE_GPU=1` does not trip it directly.
#[test]
fn gpu_probe_skip_child_entry() {
    if std::env::var_os("PMACS_TEST_GPU_PROBE_CHILD").is_none() {
        return;
    }
    let status = Command::new("sh")
        .args(["-c", "exit 3"])
        .status()
        .expect("exit 3");
    let output = std::process::Output {
        status,
        stdout: Vec::new(),
        stderr: b"no adapter\n".to_vec(),
    };
    let report = PathBuf::from("/nonexistent");
    assert!(common::gpu_probe::probe_facts(&output, &report, "synthetic").is_none());
}

/// `common::gpu_probe::probe_facts` treats an empty `PMACS_REQUIRE_GPU=""`
/// as unset (matching `tests/support/mod.rs`'s `armed`) and writes one
/// skip record naming the caller to `PMACS_SKIP_LOG`; with
/// `PMACS_REQUIRE_GPU=1` it panics instead and writes no skip record.
#[test]
fn gpu_probe_records_skips_and_treats_empty_require_gpu_as_unset() {
    let dir = tempfile::tempdir().expect("tempdir");
    let log = dir.path().join("skipped-rows.txt");
    let out = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "gpu_probe_skip_child_entry", "--test-threads=1"])
        .env("PMACS_TEST_GPU_PROBE_CHILD", "1")
        .env("PMACS_REQUIRE_GPU", "")
        .env("PMACS_SKIP_LOG", &log)
        .output()
        .expect("run child with empty PMACS_REQUIRE_GPU");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success()
            && stdout.contains("running 1 test")
            && stdout.contains("test gpu_probe_skip_child_entry ... ok"),
        "empty PMACS_REQUIRE_GPU must count as unset; stdout:\n{stdout}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let recorded = std::fs::read_to_string(&log).unwrap_or_default();
    let lines: Vec<&str> = recorded.lines().collect();
    assert_eq!(lines.len(), 1, "one skip line recorded: {recorded:?}");
    assert!(
        lines[0].starts_with(
            "gate_script_acceptance::gpu_probe_skip_child_entry \
             (tests/gate_script_acceptance.rs:"
        ) && lines[0].ends_with("): no wgpu adapter (synthetic) and PMACS_REQUIRE_GPU unset"),
        "unexpected skip line: {:?}",
        lines[0]
    );

    let armed_log = dir.path().join("armed-skipped-rows.txt");
    let armed = Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "gpu_probe_skip_child_entry", "--test-threads=1"])
        .env("PMACS_TEST_GPU_PROBE_CHILD", "1")
        .env("PMACS_REQUIRE_GPU", "1")
        .env("PMACS_SKIP_LOG", &armed_log)
        .output()
        .expect("run child with PMACS_REQUIRE_GPU=1");
    assert!(
        !armed.status.success(),
        "non-empty PMACS_REQUIRE_GPU=1 must panic on status 3"
    );
    assert!(
        !armed_log.exists(),
        "an armed panic must not write a skip record"
    );
}

/// A stub `sudo` that runs its arguments, and an `apt-get` that records
/// its arguments and then does what `behavior` says: `stall` (sleeps, as
/// #330's legs did), `ok`, or `fail-once` (fails, then succeeds).
fn apt_stub(behavior: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).expect("mkdir");
    let calls = dir.path().join("calls");
    let apt = match behavior {
        "stall" => "exec sleep 60".to_owned(),
        "ok" => "exit 0".to_owned(),
        _ => format!(
            "[ \"$(wc -l < '{}')\" -ge 2 ] && exit 0; exit 100",
            calls.display()
        ),
    };
    for (name, body) in [
        ("sudo", "exec \"$@\"".to_owned()),
        (
            "apt-get",
            format!("echo \"$*\" >> '{}'\n{apt}", calls.display()),
        ),
    ] {
        let path = bin.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write stub");
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .expect("chmod stub");
    }
    dir
}

fn ci_apt_update(stub: &Path) -> (std::process::Output, Vec<String>, std::time::Duration) {
    let path = format!(
        "{}:{}",
        stub.join("bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let started = std::time::Instant::now();
    let out = Command::new(repo_root().join("scripts/ci-apt-update"))
        .env("PATH", path)
        .env("CI_APT_UPDATE_SECONDS", "1")
        .output()
        .expect("run scripts/ci-apt-update");
    let calls = std::fs::read_to_string(stub.join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    (out, calls, started.elapsed())
}

/// `scripts/ci-apt-update` kills an `apt-get update` that stalls at its
/// bound, tries three times, and then fails naming #330, where an
/// unbounded one held two legs to their 45-minute ceiling; one that
/// fails once is retried, and one that succeeds runs once. Every attempt
/// carries apt's own timeout on a stalled transfer.
#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "scripts/ci-apt-update runs on the Ubuntu legs, which have apt and coreutils' timeout"
)]
fn ci_apt_update_bounds_a_stalled_update_and_retries_it() {
    let stall = apt_stub("stall");
    let (out, calls, took) = ci_apt_update(stall.path());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && calls.len() == 3 && stderr.contains("(#330)"),
        "three bounded attempts, then a failure naming #330: {calls:?}\n{stderr}"
    );
    assert!(
        took < std::time::Duration::from_secs(30),
        "each attempt cut at its 1 s bound, not the stub's 60 s: {took:?}"
    );
    assert!(
        calls
            .iter()
            .all(|c| c == "-o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 update"),
        "{calls:?}"
    );

    let once = apt_stub("fail-once");
    let (out, calls, _) = ci_apt_update(once.path());
    assert!(
        out.status.success() && calls.len() == 2,
        "a failed attempt is retried: {calls:?}"
    );

    let ok = apt_stub("ok");
    let (out, calls, _) = ci_apt_update(ok.path());
    assert!(out.status.success() && calls.len() == 1, "{calls:?}");
}

/// Every `apt-get update` in the workflows goes through the bounded
/// script (#330): `ci.yml`'s three, before the install each feeds.
#[test]
fn no_workflow_runs_an_unbounded_apt_get_update() {
    for name in ["ci.yml", "grammar-fuzz.yml", "release.yml"] {
        let workflow = std::fs::read_to_string(repo_root().join(".github/workflows").join(name))
            .expect("read workflow");
        assert!(
            !workflow
                .lines()
                .any(|l| !l.trim_start().starts_with('#') && l.contains("apt-get update")),
            "{name} runs `apt-get update` itself; call scripts/ci-apt-update"
        );
    }
    let ci =
        std::fs::read_to_string(repo_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    for job in ["gpu-render", "test", "crdt-test"] {
        let body = ci_job(&ci, job);
        let update = body
            .find("scripts/ci-apt-update")
            .unwrap_or_else(|| panic!("`{job}` updates through the script"));
        let install = body
            .find("sudo apt-get install")
            .unwrap_or_else(|| panic!("`{job}` installs"));
        assert!(update < install, "`{job}`: the update before the install");
    }
}

/// The files `tests/suite.rs` loads as its modules, in its order: each
/// `#[path = "FILE.rs"]` with the `mod FILE;` under it. A path with a
/// directory in it is a helper, not a test file.
fn suite_modules() -> Vec<String> {
    let suite = std::fs::read_to_string(repo_root().join("tests/suite.rs")).expect("read suite.rs");
    let lines: Vec<&str> = suite.lines().collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let Some(file) = line
            .strip_prefix("#[path = \"")
            .and_then(|rest| rest.strip_suffix(".rs\"]"))
        else {
            continue;
        };
        if file.contains('/') {
            continue;
        }
        assert_eq!(
            lines.get(at + 1).copied(),
            Some(format!("mod {file};").as_str()),
            "tests/suite.rs: `{line}` is followed by its own `mod {file};`"
        );
        found.push(file.to_owned());
    }
    found
}

/// The `[[test]]` targets `Cargo.toml` declares, each as its name and the
/// file under `tests/` its path names.
fn declared_test_targets() -> Vec<(String, String)> {
    let manifest =
        std::fs::read_to_string(repo_root().join("Cargo.toml")).expect("read Cargo.toml");
    let quoted = |line: &str, key: &str| -> Option<String> {
        let value = line.strip_prefix(key)?.trim_start().strip_prefix('=')?;
        Some(value.trim().trim_matches('"').to_owned())
    };
    let mut found = Vec::new();
    let mut lines = manifest.lines();
    while let Some(line) = lines.next() {
        if line != "[[test]]" {
            continue;
        }
        let (mut name, mut path) = (None, None);
        for field in lines.by_ref().take_while(|l| !l.trim().is_empty()) {
            name = name.or_else(|| quoted(field, "name"));
            path = path.or_else(|| quoted(field, "path"));
        }
        let name = name.expect("a `[[test]]` states its name");
        let path = path.unwrap_or_else(|| panic!("`[[test]]` {name} states its path"));
        let file = path
            .strip_prefix("tests/")
            .and_then(|p| p.strip_suffix(".rs"))
            .unwrap_or_else(|| panic!("`[[test]]` {name}: `{path}` is a file of tests/"))
            .to_owned();
        found.push((name, file));
    }
    found
}

/// Since the fold, integration tests are declared and not discovered
/// (`autotests = false`): a file of `tests/` runs because `tests/suite.rs`
/// names it as a module or because `Cargo.toml` names it as a `[[test]]`.
/// A file in neither list is compiled by nothing and its rows stop running
/// with no red anywhere; a file in both runs twice. So every `tests/*.rs`
/// is in exactly one, a target of its own carries its file's name (a
/// `--test FILE` selector depends on it), and both lists name only files
/// that exist.
#[test]
fn every_test_file_is_a_suite_module_or_a_declared_target_and_never_both() {
    let manifest =
        std::fs::read_to_string(repo_root().join("Cargo.toml")).expect("read Cargo.toml");
    assert!(
        manifest.lines().any(|l| l == "autotests = false"),
        "Cargo.toml no longer sets `autotests = false`: every file of tests/ \
         would be built as a target of its own beside `suite`"
    );
    let mut files: Vec<String> = std::fs::read_dir(repo_root().join("tests"))
        .expect("list tests/")
        .filter_map(|entry| {
            let name = entry.expect("a directory entry").file_name();
            Some(name.to_str()?.strip_suffix(".rs")?.to_owned())
        })
        .filter(|file| file != "suite")
        .collect();
    files.sort();
    assert!(
        files.len() > 200,
        "tests/ was listed: {} files",
        files.len()
    );

    let modules = suite_modules();
    let mut sorted = modules.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        modules, sorted,
        "tests/suite.rs lists each file once, in order"
    );

    let targets = declared_test_targets();
    assert_eq!(
        targets.first(),
        Some(&("suite".to_owned(), "suite".to_owned())),
        "the first `[[test]]` is `suite`"
    );
    let alone: Vec<String> = targets[1..]
        .iter()
        .map(|(name, file)| {
            assert_eq!(name, file, "a target of its own is named for its file");
            file.clone()
        })
        .collect();

    let mut problems = Vec::new();
    for file in &files {
        match (modules.contains(file), alone.contains(file)) {
            (true, false) | (false, true) => {}
            (false, false) => problems.push(format!(
                "tests/{file}.rs is in neither list, so nothing runs it: add \
                 `#[path = \"{file}.rs\"] mod {file};` to tests/suite.rs, or a \
                 `[[test]]` with its reason to Cargo.toml if it needs its own process"
            )),
            (true, true) => problems.push(format!(
                "tests/{file}.rs is a module of tests/suite.rs and a `[[test]]` \
                 of its own, so its rows run twice"
            )),
        }
    }
    for listed in modules.iter().chain(&alone) {
        if !files.contains(listed) {
            problems.push(format!("tests/{listed}.rs is listed and does not exist"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// A `--test FILE` in a script or a workflow selects a target, and a file
/// folded into `suite` is not one: cargo answers "no test target named",
/// in a perf job or a budget run and nowhere in the sweep. So every file
/// of `tests/` that a script, a workflow, the CI registry or the
/// keybindings reference selects that way is a `[[test]]` of its own.
#[test]
fn a_test_file_selected_by_name_is_a_target_of_its_own() {
    let modules = suite_modules();
    let mut sources = Vec::new();
    for dir in ["scripts", ".github/workflows"] {
        for entry in std::fs::read_dir(repo_root().join(dir)).expect("list the directory") {
            let path = entry.expect("a directory entry").path();
            if path.is_file() {
                sources.push(path);
            }
        }
    }
    assert!(sources.len() > 10, "scripts and workflows were listed");
    // And the two documents that give such a command to be run as written:
    // the registry's selector cells, and the keybindings reference's own
    // regeneration line.
    for doc in ["docs/ci-red-signatures.md", "docs/keybindings.md"] {
        sources.push(repo_root().join(doc));
    }
    let mut selected = 0;
    let mut problems = Vec::new();
    for path in &sources {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        for (at, line) in text.lines().enumerate() {
            let mut rest = line;
            while let Some(found) = rest.find("--test ") {
                rest = &rest[found + "--test ".len()..];
                let name: String = rest
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if modules.contains(&name) {
                    problems.push(format!(
                        "{}:{}: `--test {name}` selects a file folded into `suite`",
                        path.display(),
                        at + 1
                    ));
                } else if repo_root()
                    .join("tests")
                    .join(format!("{name}.rs"))
                    .is_file()
                {
                    selected += 1;
                }
            }
        }
    }
    assert!(selected > 0, "the selectors were found");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
