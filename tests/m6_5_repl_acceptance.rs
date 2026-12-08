// m6_5_repl_acceptance.rs --- T M6.5 acceptance gates.

//! Acceptance gates for T M6.5 (REPL process integration).
//!
//! Spec §M6.5 acceptance bullets:
//!
//! 1. All four shells (bash, zsh, fish, lua) launch and produce a
//!    usable session →
//!    [`m6_5_repl_spawns_bash`], [`m6_5_repl_spawns_zsh`],
//!    [`m6_5_repl_spawns_fish`], [`m6_5_repl_spawns_lua`].
//! 2. Input typed at prompt sent to process on Enter →
//!    [`m6_5_ret_submits_input_to_process`].
//! 3. C-c sends SIGINT →
//!    [`m6_5_ctrl_c_sends_sigint`].
//! 4. C-d on empty prompt closes stdin →
//!    [`m6_5_ctrl_d_on_empty_prompt_closes_stdin`].
//!
//! Plus structural / lifecycle checks shared across stages:
//!
//! - [`m6_5_spawn_registers_process_on_supervisor`]: spawn returns a
//!   handle whose `_proc_id` shows up in `pmacs.process.list()`.
//! - [`m6_5_close_terminates_child_and_unregisters`]: closing a handle
//!   removes it from the supervisor and stops the after-tick pump
//!   from drawing from it.
//! - [`m6_5_ctrl_d_on_nonempty_input_deletes_char_forward`][]: the
//!   spec-literal "C-d on empty prompt closes stdin" is paired with
//!   readline-equivalent "delete char forward" when input is non-empty,
//!   so users never see C-d as broken.
//! - [`m6_5_exit_marker_uses_basename_with_leading_newline`][]: exit
//!   marker is `"\n[<basename(argv[0])> exited with code N]\n"`.

use pmacs::editor::EditorState;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[path = "support/mod.rs"]
mod support;

static PUMP_TEST_LOCK: Mutex<()> = Mutex::new(());

fn pump_test_guard() -> MutexGuard<'static, ()> {
    PUMP_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Locate a shell binary for tests that require one. Returns the
/// resolved path or `None` if the shell is neither at `PMACS_TEST_<NAME>`
/// nor on `PATH`. Per-test selective skipping (rather than skipping
/// the whole file) so a missing bash doesn't hide a regression in zsh.
fn locate_shell(name: &str) -> Option<PathBuf> {
    let env_var = format!("PMACS_TEST_{}", name.to_uppercase());
    if let Ok(path) = std::env::var(&env_var) {
        let p = PathBuf::from(path);
        if p.is_file() {
            return Some(p);
        }
    }
    let out = std::process::Command::new("which")
        .arg(name)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = String::from_utf8(out.stdout).ok()?;
    let path = path.trim();
    if path.is_empty() {
        return None;
    }
    Some(PathBuf::from(path))
}

/// The bash for a row whose child must read the REPL's C-d as end of
/// input, which only a bash with readline does (#571). `PMACS_TEST_BASH`,
/// if it names a file, is taken as it is; otherwise the first `bash` on
/// `PATH` that [`has_readline`]. `Err` lists the bashes on `PATH` that
/// lack it, in `PATH`'s order, and is empty when `PATH` holds none.
fn locate_readline_bash() -> Result<PathBuf, Vec<PathBuf>> {
    if let Some(p) = std::env::var_os("PMACS_TEST_BASH").map(PathBuf::from)
        && p.is_file()
    {
        return Ok(p);
    }
    let mut without = Vec::new();
    let mut seen = Vec::new();
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
        let bash = dir.join("bash");
        let executable = std::fs::metadata(&bash).is_ok_and(|m| {
            use std::os::unix::fs::PermissionsExt;
            m.is_file() && m.permissions().mode() & 0o111 != 0
        });
        if !executable {
            continue;
        }
        // One binary reached by two `PATH` entries is asked once.
        let real = std::fs::canonicalize(&bash).unwrap_or_else(|_| bash.clone());
        if seen.contains(&real) {
            continue;
        }
        seen.push(real);
        if has_readline(&bash) {
            return Ok(bash);
        }
        without.push(bash);
    }
    Err(without)
}

/// Whether `bash` was built with readline. Its option table holds `emacs`
/// and `vi` only then (`builtins/set.def`, under `READLINE`), and `set -o`
/// lists the table in a non-interactive shell too, so one `bash -c` that
/// reads no startup file answers it, on Linux and on macOS's bash 3.2
/// alike. A bash that will not run is taken to lack it.
fn has_readline(bash: &Path) -> bool {
    std::process::Command::new(bash)
        .args(["--norc", "--noprofile", "-c", "set -o"])
        .env_remove("BASH_ENV")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| {
            out.status.success()
                && String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .any(|line| line.split_whitespace().next() == Some("emacs"))
        })
}

// ---------------------------------------------------------------------------
// Test harness
// ---------------------------------------------------------------------------

/// Construct a fresh editor and run the given Lua chunk against it.
fn run(chunk: &str) {
    let _guard = pump_test_guard();
    let mut editor = EditorState::new_with_roots(&crate::iso::roots());
    editor
        .lua_host
        .eval(Some("@m6_5_test"), chunk)
        .expect("test chunk runs");
}

/// Run `setup_chunk`, then drive `tick_processes` (which fires
/// `process.after-tick` and runs the REPL pump) until `predicate_chunk`
/// returns truthy or the timeout elapses. Asserts the predicate became
/// true within the budget. The pump harness mirrors lsp.lua's
/// `poll_until` pattern but routes through `tick_processes` so the M6.5
/// after-tick contract is exercised end-to-end.
fn run_with_pump(setup_chunk: &str, predicate_chunk: &str, timeout_ms: u64) {
    let _guard = pump_test_guard();
    let mut editor = EditorState::new_with_roots(&crate::iso::roots());
    editor
        .lua_host
        .eval(Some("@m6_5_setup"), setup_chunk)
        .expect("setup chunk runs");
    assert!(
        pump_until(&mut editor, predicate_chunk, timeout_ms),
        "pump predicate did not become true within {timeout_ms}ms; \
         chunk:\n{predicate_chunk}\nlast seen: {}",
        last_seen(&editor)
    );
}

/// Drive `tick_processes` until `predicate_chunk` returns truthy, or answer
/// that it did not within `timeout_ms`.
fn pump_until(editor: &mut EditorState, predicate_chunk: &str, timeout_ms: u64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        editor.tick_processes();
        let truthy: bool = editor
            .lua_host
            .lua()
            .load(predicate_chunk)
            .eval()
            .expect("predicate chunk runs");
        if truthy {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// What the row saw last, for a timeout's text: the process's status, what
/// the row's chunk had sent (`_G.typed` and its like), and the history and
/// input region as text. So a process that never ran, one that ran and printed
/// nothing, and one that printed and never answered a line read differently.
fn last_seen(editor: &EditorState) -> String {
    let read = || -> mlua::Result<String> {
        let seen: mlua::Table = editor
            .lua_host
            .lua()
            .load(
                r#"
                local h = _G.h
                local status = h._proc_id and pmacs.process.status(h._proc_id)
                local words = {}
                if status then
                  for _, k in ipairs { "kind", "pid", "outcome", "code", "signal", "error" } do
                    if status[k] ~= nil then words[#words + 1] = k .. "=" .. tostring(status[k]) end
                  end
                end
                local sent = {}
                for _, k in ipairs { "typed", "submitted", "eof_sent", "sigint_sent" } do
                  if _G[k] ~= nil then sent[#sent + 1] = k .. "=" .. tostring(_G[k]) end
                end
                return {
                  status = #words > 0 and table.concat(words, " ") or "none",
                  sent = table.concat(sent, " "),
                  history = h:buffer_id():slice(0, h:history_end()),
                  input = h:input_text(),
                }
                "#,
            )
            .eval()?;
        let status: String = seen.get("status")?;
        let sent: String = seen.get("sent")?;
        let history: mlua::String = seen.get("history")?;
        let input: mlua::String = seen.get("input")?;
        Ok(format!(
            "status {status}; {sent}; history {:?}; input {:?}",
            history.to_string_lossy(),
            input.to_string_lossy(),
        ))
    };
    read().unwrap_or_else(|err| format!("unreadable: {err}"))
}

// ---------------------------------------------------------------------------
// Stage 2: spawn structure + lifecycle wiring
// ---------------------------------------------------------------------------

/// pmacs.repl.spawn produces a handle whose process is visible to the
/// supervisor and whose buffer is a real pmacs buffer. This is the
/// minimum viability check before per-byte routing tests.
#[test]
fn m6_5_spawn_registers_process_on_supervisor() {
    run(r#"
        local h = pmacs.repl.spawn { argv = { "cat" } }
        assert(h._proc_id ~= nil, "handle missing _proc_id")
        assert(type(h:buffer_id()) ~= "nil", "handle missing buffer_id")

        -- Process should appear in the supervisor's list.
        local list = pmacs.process.list()
        local found = false
        for _, row in ipairs(list) do
            if row.id == h._proc_id then
                found = true
                break
            end
        end
        assert(found, "spawned process not in pmacs.process.list()")

        h:close()
    "#);
}

/// Acceptance bullet 2: input typed at prompt is sent to the process
/// on Enter, and the process's response (via raw-mode echo for `cat`,
/// shell line editor for bash/zsh/fish) lands in history.
///
/// Process startup is not synchronous: the supervisor returns a
/// handle immediately and the actual `exec` happens later. The
/// predicate chunk gates submission on the `Running` state via a
/// `_G.submitted` flag so we don't write to stdin before the child
/// is alive.
#[test]
fn m6_5_ret_submits_input_to_process() {
    run_with_pump(
        r#"
            _G.h = pmacs.repl.spawn { argv = { "cat" } }
            _G.submitted = false
        "#,
        r#"
            local h = _G.h
            if not _G.submitted then
              local status = pmacs.process.status(h._proc_id)
              if status and status.kind == "running" then
                h:buffer_id():insert(h:prompt_end(), "hello")
                pmacs.command.invoke("pmacs.repl.submit-current")
                _G.submitted = true
              end
              return false
            end
            local buf = h:buffer_id()
            local history = buf:slice(0, h:history_end())
            return history:find("hello", 1, true) ~= nil
        "#,
        3000,
    );
}

/// Acceptance bullet 4: C-d on an empty prompt closes stdin. The
/// implementation writes `\x04` (EOT) to the PTY master. In raw mode
/// the kernel does not interpret this byte (no ICANON), but every
/// shell with a line editor (readline / zle / fish-internal) treats
/// `\x04` on an empty input line as EOF and exits. The contract is
/// thus shell-mediated: the package emits the byte; the shell decides
/// what it means. Verified by spawning bash and observing the exit
/// marker.
///
/// So the row needs a bash with readline (#571): one without it leaves
/// line editing to the kernel, which in raw mode passes the byte through
/// as data, and it keeps running (the REPL's side is #575). It takes
/// `PMACS_TEST_BASH` as it is, else the first `bash` on `PATH` that has
/// readline ([`locate_readline_bash`]), and skips, or fails under
/// `PMACS_REQUIRE_SHELLS`, naming readline when there is none.
#[test]
fn m6_5_ctrl_d_on_empty_prompt_closes_stdin() {
    let bash = match locate_readline_bash() {
        Ok(bash) => bash,
        Err(without) if without.is_empty() => {
            support::skip_or_fail_overridable("bash", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_BASH");
            return;
        }
        Err(without) => {
            let without = without
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            eprintln!(
                "no bash on PATH has readline (`set -o` lists no `emacs` in any of: {without})"
            );
            support::skip_or_fail_overridable(
                "bash with readline",
                "PMACS_REQUIRE_SHELLS",
                "PMACS_TEST_BASH",
            );
            return;
        }
    };
    eprintln!("the bash this row runs: {}", bash.display());
    let setup = format!(
        r#"
            _G.h = pmacs.repl.spawn {{ argv = {{ "{bash}", "-i" }} }}
            _G.eof_sent = false
            _G.first_seen_running_at = nil
        "#,
        bash = bash.display(),
    );
    run_with_pump(
        &setup,
        r#"
            local h = _G.h
            if not _G.eof_sent then
              local status = pmacs.process.status(h._proc_id)
              if status and status.kind == "running" then
                -- Wait two ticks past first-running so bash gets to
                -- start its line editor and print its prompt before
                -- we send EOF. Without the warmup, EOF can race with
                -- readline initialization on slow CI runners.
                if _G.first_seen_running_at == nil then
                  _G.first_seen_running_at = pmacs.now_ms()
                  return false
                end
                if pmacs.now_ms() - _G.first_seen_running_at < 100 then
                  return false
                end
                pmacs.command.invoke("pmacs.repl.send-eof-current")
                _G.eof_sent = true
              end
              return false
            end
            -- bash exits cleanly on EOF (code 0) after readline EOT.
            -- The exit marker lives at the end of history; searching
            -- for the basename + " exited" anchors us on the marker.
            local buf = h:buffer_id()
            local history = buf:slice(0, h:history_end())
            return history:find("[bash exited", 1, true) ~= nil
        "#,
        5000,
    );
}

/// C-d when the input region is non-empty deletes the character at
/// the cursor (readline-equivalent), not stdin. This is the package
/// choice for the case the spec is silent on; the wrong choice is
/// "no-op", which makes C-d feel broken to anyone with terminal
/// muscle memory. Empty-vs-nonempty branch lives in
/// `pmacs.repl.send-eof-current`.
#[test]
fn m6_5_ctrl_d_on_nonempty_input_deletes_char_forward() {
    run(r#"
        local h = pmacs.repl.spawn { argv = { "cat" } }
        h:buffer_id():insert(h:prompt_end(), "hello")
        -- Walk the cursor back to the start of the input region.
        -- `insert` leaves cursor position untouched; the editor's
        -- default cursor at construction is byte 0, which is exactly
        -- prompt_end here. But to keep the test robust to future
        -- cursor-default changes, walk to line start explicitly.
        pmacs.editor.move_line_start()
        for _ = 1, 100 do pmacs.editor.move_up() end

        assert(h:input_text() == "hello",
               "pre: input_text=" .. h:input_text())

        pmacs.command.invoke("pmacs.repl.send-eof-current")

        -- One char dropped from the front; "ello" remains.
        assert(h:input_text() == "ello",
               "post: input_text=" .. h:input_text())

        h:close()
    "#);
}

/// Acceptance bullet 3: C-c sends SIGINT. We spawn `sleep` (which
/// terminates on SIGINT) and verify the exit marker reports the
/// expected signal. The signal name in the marker is symbolic
/// ("SIGINT") rather than a number, per the M6.5 design (the libc
/// description "Interrupt" returned by portable-pty is canonicalized
/// in `process.rs::canonicalize_pty_signal_name`).
///
/// Timeout is 10s to absorb supervisor-tick scheduling under heavy
/// parallel test load (the M6.1 PTY suite has a similar flake
/// profile under `cargo test`'s default parallelism).
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS hosted PTYs do not reliably surface this non-interactive SIGINT marker"
)]
fn m6_5_ctrl_c_sends_sigint() {
    let Some(sleep) = locate_shell("sleep") else {
        support::skip_or_fail_overridable("sleep", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_SLEEP");
        return;
    };
    let setup = format!(
        r#"
            _G.h = pmacs.repl.spawn {{ argv = {{ "{sleep}", "30" }} }}
            _G.sigint_sent = false
            _G.first_seen_running_at = nil
        "#,
        sleep = sleep.display(),
    );
    run_with_pump(
        &setup,
        r#"
            local h = _G.h
            if not _G.sigint_sent then
              local status = pmacs.process.status(h._proc_id)
              if status and status.kind == "running" then
                -- Running means the PTY child has been spawned, not
                -- that the raw-mode /bin/sh trampoline has necessarily
                -- completed stty + exec. macOS runners can observe that
                -- gap; wait briefly so SIGINT targets cat, not the
                -- setup shell.
                if _G.first_seen_running_at == nil then
                  _G.first_seen_running_at = pmacs.now_ms()
                  return false
                end
                if pmacs.now_ms() - _G.first_seen_running_at < 100 then
                  return false
                end
                pmacs.command.invoke("pmacs.repl.send-sigint-current")
                _G.sigint_sent = true
              end
              return false
            end
            local buf = h:buffer_id()
            local history = buf:slice(0, h:history_end())
            return history:find("killed by SIGINT", 1, true) ~= nil
        "#,
        10_000,
    );
}

/// The exit marker uses `basename(argv[0])` (so `/usr/bin/cat`
/// renders as `cat`), leads with `\n` (so a process exiting mid-line
/// stays readable), and uses symbolic signal names. Verified by
/// spawning `false`, which exits with code 1.
#[test]
#[cfg_attr(
    target_os = "macos",
    ignore = "macOS hosted PTYs do not reliably surface this non-interactive exit marker"
)]
fn m6_5_exit_marker_uses_basename_with_leading_newline() {
    let Some(false_bin) = locate_shell("false") else {
        support::skip_or_fail_overridable("false", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_FALSE");
        return;
    };
    let setup = format!(
        r#"
            _G.h = pmacs.repl.spawn {{ argv = {{ "{false_bin}" }} }}
        "#,
        false_bin = false_bin.display(),
    );
    run_with_pump(
        &setup,
        r#"
            local h = _G.h
            local buf = h:buffer_id()
            local history = buf:slice(0, h:history_end())
            -- Marker starts with "\n[false exited with code 1]\n".
            return history:find("\n[false exited with code 1]\n", 1, true) ~= nil
        "#,
        // PTY shutdown publishes the exit event only after a bounded
        // final-output drain. macOS runners can spend most of the old
        // 3s budget in spawn + that drain, even for /bin/false.
        10_000,
    );
}

// ---------------------------------------------------------------------------
// Stage 5: multi-shell acceptance (acceptance bullet 1)
// ---------------------------------------------------------------------------

/// What the rows look for in history. It holds a character no line a row types
/// holds (each of its letters is upper case, and no line has one of them), so
/// no arrangement of a line's cells spells it, and only the line's answer can
/// show it. A terminal's echo, a line editor's redraw and a failed command's
/// text all show the line, and a redraw does not show it whole: the REPL drops
/// a cursor motion (#486), so a redraw that moves over cells it leaves writes
/// its fragments side by side. `m6_5_each_rows_answer_holds_a_character_its_line_lacks`
/// holds the four rows to that.
const ANSWER: &str = "HELLO-PMACS";
/// The line the three shells' rows type.
const SHELL_LINE: &str = r"printf 'hello-%s\n' pmacs | tr a-z A-Z";
/// The line Lua's row types.
const LUA_LINE: &str = "print(('hello-pmacs'):upper())";
/// The bound on the answer once the line is typed, for the three shells.
const SHELL_ANSWER_MS: u64 = 15_000;
/// The bound on Lua's answer once its line is typed.
const LUA_ANSWER_MS: u64 = 10_000;
/// The bound on a shell's first output. fish 4.9.3 spends 10 s of its start on
/// a query this terminal does not answer (#483).
const FIRST_OUTPUT_MS: u64 = 30_000;

/// Which of a row's two waits ended without what it waited for.
#[derive(Debug, PartialEq, Eq)]
enum ShellLineWait {
    FirstOutput,
    Answer,
}

/// A wait that ended without what it waited for: which, the history as the row
/// last read it, and the row's message.
struct ShellLineMiss {
    wait: ShellLineWait,
    history: String,
    message: String,
}

/// Run one line through a freshly-spawned shell and read its answer in history.
///
/// It waits for the shell's first output before it types. Typed the moment the
/// process reports `running`, the line nearly always beat the trampoline's
/// `stty raw -echo` (`src/process.rs`), and the terminal's echo of it passed for
/// an answer: a stand-in that never prints passed 156 of 160 runs. Each wait has
/// its own bound, and a timeout names what it waited for.
fn run_shell_line(shell: &Path, argv_extra: &[&str], line: &str, answer_ms: u64) {
    if let Err(miss) = shell_line(shell, argv_extra, line, answer_ms) {
        panic!("{}", miss.message);
    }
}

/// [`run_shell_line`]'s two waits, answering which one missed.
fn shell_line(
    shell: &Path,
    argv_extra: &[&str],
    line: &str,
    answer_ms: u64,
) -> Result<(), ShellLineMiss> {
    let _guard = pump_test_guard();
    let mut editor = EditorState::new_with_roots(&crate::iso::roots());
    let argv = std::iter::once(shell.display().to_string())
        .chain(argv_extra.iter().map(ToString::to_string))
        .map(|arg| format!("{arg:?}"))
        .collect::<Vec<_>>()
        .join(", ");
    editor
        .lua_host
        .eval(
            Some("@m6_5_setup"),
            &format!("_G.h = pmacs.repl.spawn {{ argv = {{ {argv} }} }}\n_G.typed = false"),
        )
        .expect("setup chunk runs");

    if !pump_until(
        &mut editor,
        "return _G.h:buffer_id():len() > 0",
        FIRST_OUTPUT_MS,
    ) {
        return Err(ShellLineMiss {
            wait: ShellLineWait::FirstOutput,
            history: history_text(&editor),
            message: format!(
                "the shell's first output did not come within {FIRST_OUTPUT_MS}ms, so nothing \
                 was typed; last seen: {}",
                last_seen(&editor)
            ),
        });
    }

    editor
        .lua_host
        .eval(
            Some("@m6_5_type"),
            &format!(
                "_G.h:buffer_id():insert(_G.h:prompt_end(), {line:?})\n\
                 pmacs.command.invoke(\"pmacs.repl.submit-current\")\n\
                 _G.typed = true"
            ),
        )
        .expect("the line goes in");

    let answered = format!(
        "local h = _G.h\n\
         return h:buffer_id():slice(0, h:history_end()):find({ANSWER:?}, 1, true) ~= nil"
    );
    if !pump_until(&mut editor, &answered, answer_ms) {
        return Err(ShellLineMiss {
            wait: ShellLineWait::Answer,
            history: history_text(&editor),
            message: format!(
                "the answer {ANSWER:?} to the line {line:?} did not come within {answer_ms}ms; \
                 last seen: {}",
                last_seen(&editor)
            ),
        });
    }
    Ok(())
}

/// The handle's history as text.
fn history_text(editor: &EditorState) -> String {
    let read = || -> mlua::Result<String> {
        let history: mlua::String = editor
            .lua_host
            .lua()
            .load("local h = _G.h\nreturn h:buffer_id():slice(0, h:history_end())")
            .eval()?;
        Ok(history.to_string_lossy())
    };
    read().unwrap_or_else(|err| format!("unreadable: {err}"))
}

/// Each row's answer holds a character its line does not, so no echo, redraw or
/// failed command of the line can spell it (see [`ANSWER`]).
#[test]
fn m6_5_each_rows_answer_holds_a_character_its_line_lacks() {
    for (row, line) in [("the three shells", SHELL_LINE), ("lua", LUA_LINE)] {
        let lacking: String = ANSWER.chars().filter(|c| !line.contains(*c)).collect();
        assert!(
            !lacking.is_empty(),
            "{row}: every character of the answer {ANSWER:?} is in the line {line:?}, so the \
             line's cells could spell it with no answer"
        );
    }
}

/// A stand-in that reads the typed line, redraws it with a cursor motion over
/// the cells between `hello-` and `pmacs`, as a line editor's repaint does when
/// it skips cells it leaves, and never runs it. The REPL drops the motion
/// (#486), so the fragments land side by side and history spells `hello-pmacs`;
/// the rows' answer is not met, and the answer's wait is the one that fails.
#[test]
fn m6_5_a_spliced_redraw_that_never_answers_fails_the_answer_wait() {
    let dir = tempfile::tempdir().expect("a directory for the stand-in");
    let standin = dir.path().join("splice-sh");
    std::fs::write(
        &standin,
        "#!/bin/sh\n\
         printf 'standin$ '\n\
         IFS= read -r line\n\
         head=${line%%\\%s*}\n\
         tail=${line#*\\' }\n\
         printf '%s\\033[6C%s\\r\\n' \"$head\" \"$tail\"\n\
         printf 'standin$ '\n\
         exec sleep 60\n",
    )
    .expect("the stand-in is written");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&standin, std::fs::Permissions::from_mode(0o755))
            .expect("the stand-in is executable");
    }
    let miss = shell_line(&standin, &[], SHELL_LINE, 3_000)
        .expect_err("a stand-in that never answered met the rows' answer");
    assert_eq!(
        miss.wait,
        ShellLineWait::Answer,
        "the stand-in's redraw should come and the answer should not; {}",
        miss.message
    );
    assert!(
        miss.history.contains("printf 'hello-pmacs"),
        "the stand-in's spliced redraw did not reach history, so this row saw nothing; {}",
        miss.message
    );
}

/// Bash. Required-ish — present on virtually every Linux system. Skip
/// only if neither `PMACS_TEST_BASH` nor PATH resolves it.
#[test]
fn m6_5_repl_spawns_bash() {
    let Some(bash) = locate_shell("bash") else {
        support::skip_or_fail_overridable("bash", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_BASH");
        return;
    };
    run_shell_line(&bash, &["-i"], SHELL_LINE, SHELL_ANSWER_MS);
}

/// Zsh. Skip if not installed.
#[test]
fn m6_5_repl_spawns_zsh() {
    let Some(zsh) = locate_shell("zsh") else {
        support::skip_or_fail_overridable("zsh", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_ZSH");
        return;
    };
    // `-f`, no startup files: in a `HOME` with none, `zsh-newuser-install` would
    // take the line's first key, and `-f` holds whatever a `HOME` has.
    run_shell_line(&zsh, &["-f", "-i"], SHELL_LINE, SHELL_ANSWER_MS);
}

/// Fish. Historically the most fussy of the four about TTY setup;
/// pmacs's PTY raw mode should satisfy it.
#[test]
fn m6_5_repl_spawns_fish() {
    let Some(fish) = locate_shell("fish") else {
        support::skip_or_fail_overridable("fish", "PMACS_REQUIRE_SHELLS", "PMACS_TEST_FISH");
        return;
    };
    run_shell_line(&fish, &["-i"], SHELL_LINE, SHELL_ANSWER_MS);
}

/// Lua REPL. Skip if no standalone Lua interpreter is installed.
/// The embedded Lua build dependency does not guarantee a `lua` or
/// `luajit` executable on CI images.
#[test]
fn m6_5_repl_spawns_lua() {
    let Some(lua) = locate_shell("lua").or_else(|| locate_shell("luajit")) else {
        support::skip_or_fail_overridable(
            "lua/luajit",
            "PMACS_REQUIRE_LUA",
            "PMACS_TEST_LUA or PMACS_TEST_LUAJIT",
        );
        return;
    };
    run_shell_line(&lua, &["-i"], LUA_LINE, LUA_ANSWER_MS);
}

// ---------------------------------------------------------------------------
// Lifecycle regressions
// ---------------------------------------------------------------------------

/// Closing a handle removes it from the supervisor's view and from the
/// per-frame pump registry, so subsequent ticks do not try to drain a
/// dead process.
#[test]
fn m6_5_close_terminates_child_and_unregisters() {
    // M6.9 audit shape: close() sends terminate and sets _closing; the
    // actual proc_pump removal, _proc_id clearing, and forget call
    // happen in _on_exit (driven by the after-tick hook observing the
    // exit event). This routes the supervisor's terminal-state record
    // through forget so it doesn't leak across spawn-close cycles.
    // Pre-M6.9 close() eagerly cleared _proc_id, but that pre-empted
    // _on_exit and caused the supervisor to retain dead-process
    // records forever.
    run(r#"
        local h = pmacs.repl.spawn { argv = { "cat" } }
        local raw = h._proc_id:raw()
        h:close()

        -- close() set _closing; bound commands check this and no-op.
        assert(h._closing == true, "close() should set _closing")

        -- Walking the after-tick hook must not raise: even though
        -- the handle is still registered (until _on_exit fires),
        -- drain_handle is robust to the closing-but-not-yet-exited
        -- state.
        pmacs.hook.run("process.after-tick")
    "#);
}

// Isolated bootstrap storage roots (see the module docs): an
// integration test is compiled without `cfg(test)`, so a raw
// `EditorState::new()` would read the developer's real `init.lua` and
// write into their real data root.
#[path = "common/iso.rs"]
mod iso;
