// pmacs_fake_lsp.rs --- Test helper. Tiny LSP-protocol echo peer.

//! Test helper binary, used only by `tests/m4_acceptance.rs` to
//! exercise the M4.5 LSP transport without depending on a real
//! language server being installed.
//!
//! Behaviour:
//!
//! * Reads `Content-Length`-framed JSON-RPC bodies from stdin.
//! * On `initialize`: replies with a minimal capabilities object.
//! * On `initialized`: silent.
//! * On `textDocument/didOpen` or `textDocument/didChange`: echoes
//!   the document URI back as a `pmacs/echo` notification so the
//!   test can verify the wire is alive, and pushes a synthetic
//!   `publishDiagnostics` so M4.6 tests have content to read.
//! * On `textDocument/completion`: returns a deterministic
//!   `CompletionList` with three items so M4.7 tests can read it.
//!   With `PMACS_FAKE_LSP_COMPLETION_PLAN` naming a JSON file (E10a.1)
//!   the answer's `result` is that file's content instead, read at each
//!   request, so a test writes its own items --- a `textEdit`, an
//!   `InsertReplaceEdit`, `isIncomplete` --- beside its assertions; an
//!   unreadable plan answers `null`.
//! * On `textDocument/hover`: returns a `MarkupContent`-shaped
//!   markdown payload. With `PMACS_FAKE_LSP_HOVER_LINES=N` set (E8) it
//!   returns instead a fenced code block followed by `N` numbered prose
//!   lines and no range, and with `N = 0` a `null` result, so a test can
//!   drive the hover popup's empty, long and past-the-bound behaviours.
//!   `PMACS_FAKE_LSP_HOVER_DELAY_MS=N` holds every hover answer back
//!   `N` ms, so a test can move the caret while one is in flight.
//!   `PMACS_FAKE_LSP_HOVER_LINE_BYTES=W` pads each numbered line with
//!   `é` to at most `W` bytes, so a test can drive the byte bounds of a
//!   line and of the whole text (E8 fix round 1).
//! * On `textDocument/signatureHelp`: returns a one-signature
//!   payload with two parameters and the second one active. With
//!   `PMACS_FAKE_LSP_SIG_NONASCII` set (E8.5) the label is
//!   `fn größe(höhe: u8, b: u8)`, its parameters given as label offsets
//!   in UTF-16 units (this server negotiates no encoding, so UTF-16 is
//!   the spec's default) and the first active.
//! * On any other request: replies with `result: {"echo": params}`.
//! * On `shutdown`: replies with `null` and waits for `exit`.
//! * On `exit`: exits 0.
//! * If launched with `PMACS_FAKE_LSP_MODE=garbage`: writes
//!   intentionally malformed framing once and exits 0, so the
//!   client can verify protocol-violation handling.
//! * If launched with `PMACS_FAKE_LSP_MODE=crash`: replies to
//!   `initialize`, then exits with code 7 immediately, so the
//!   client can verify crash + restart handling.
//! * If launched with `PMACS_FAKE_LSP_MODE=crashafteranswer` (E10v.2):
//!   an ordinary server until it has answered one request other than
//!   `initialize`, then it exits with code 7, every generation: a server
//!   that crashes soon after serving, which the restart bound stops at
//!   three. With `PMACS_FAKE_LSP_ERROR_CODE` set (E10v fix round 1), that
//!   one answer is a JSON-RPC error with that code (`-32603`, `-32801`)
//!   instead of a result: a server that answers only errors and exits.
//! * If launched with `PMACS_FAKE_LSP_MODE=crashlater` (E10v fix round
//!   1): answers `initialize` and nothing else, as `silent`, and exits
//!   with code 7 a planned time after it starts:
//!   `PMACS_FAKE_LSP_LIFETIMES_MS`, a comma list of milliseconds, read by
//!   the generation's number (its line in `PMACS_FAKE_LSP_PID_SINK`,
//!   which this mode needs), the last value repeating. So a test has a
//!   generation outlive the restart bound's window between two that die
//!   at once.
//! * If launched with `PMACS_FAKE_LSP_MODE=crashonmarker` (E10v.3): an
//!   ordinary server until a `didOpen` or `didChange` carries the text
//!   `PMACS-CRASH-NOW`; then, if the file `PMACS_FAKE_LSP_ABORT_ONCE`
//!   names does not exist, it creates it and exits with code 7. So the
//!   first generation crashes when the user types the marker and the one
//!   restarted after it serves, the marker in its documents and all.
//! * If `PMACS_FAKE_LSP_MESSAGE_SINK` names a file (any mode, E10v.3):
//!   appends one `{"pid", "method", "id", "uri", "version", "text"}`
//!   JSON line per message received, `id` null for a notification, `uri`
//!   the `textDocument.uri` when it has one, `version` its
//!   `textDocument.version` (a `didOpen`'s or a `didChange`'s), `text` a
//!   `didOpen`'s text, so a test reads each generation's order of
//!   documents and requests and the versions it was sent.
//! * If `PMACS_FAKE_LSP_RESULT_PLAN` names a JSON object file (any mode,
//!   E10v.5): a request whose method is one of its keys is answered with
//!   that key's value as its `result`, read at each request, ahead of the
//!   mode's own answer; so a test writes the locations a definition,
//!   references or `workspace/symbol` answer names, in another file, in
//!   this server's UTF-16 columns. `PMACS_FAKE_LSP_RESULT_HOLD_MS` holds
//!   each planned answer that many milliseconds (E10v.6).
//! * If launched with `PMACS_FAKE_LSP_MODE=abortonopen` (E8c): the
//!   first generation to receive a `didOpen` aborts (`SIGABRT`). That
//!   models the crash #299's quit met and its report, not its trigger:
//!   rust-analyzer survives the `didOpen` of a Rust file nested 20,000
//!   deep and overflows a worker's stack in the handlers of the requests
//!   that follow it (`inlayHint`, `semanticTokens/range`,
//!   `semanticTokens/full`; E8c review 1). `PMACS_FAKE_LSP_ABORT_ONCE`
//!   names the file that marks the abort as done, so the generation the
//!   client restarts serves normally; rust-analyzer's restarted
//!   generation survives only because it is sent nothing (#355).
//! * If launched with `PMACS_FAKE_LSP_MODE=stopanswering` (E8c): an
//!   ordinary server until a `didOpen` or `didChange` carries the text
//!   `PMACS-STOP-ANSWERING`, the command. From then on it reads and
//!   writes nothing and stays alive, after writing `stopped` to the
//!   file `PMACS_FAKE_LSP_STOP_SINK` names: an initialized server that
//!   has stopped answering, `shutdown` included. With
//!   `PMACS_FAKE_LSP_ABORT_ONCE` naming a file, only the first generation
//!   to see the command stops (E10v.4b).
//! * If `PMACS_FAKE_LSP_PID_SINK` names a file (any mode): each
//!   generation appends its process id as one line when it starts, so
//!   a test can check that none outlives the editor (E8c).
//! * If launched with `PMACS_FAKE_LSP_MODE=rooturi`: writes the
//!   `rootUri` received in `initialize` to the file named by
//!   `PMACS_FAKE_LSP_ROOT_SINK`, so a test can assert the
//!   auto-attach path derives the project root from the opened file.
//! * If launched with `PMACS_FAKE_LSP_MODE=fullonly`: advertises a
//!   full-only `semanticTokensProvider` (`"full": true`, no delta
//!   member) and rejects `semanticTokens/full/delta` with a JSON-RPC
//!   error — a conforming full-only server, for testing that the
//!   client never requests delta without the negotiated capability.
//! * If launched with `PMACS_FAKE_LSP_MODE=rangeonly`: advertises a
//!   range-only `semanticTokensProvider` (`"range": true`, no `full`)
//!   and rejects `semanticTokens/full` — per LSP, `full` and `range`
//!   are optional, independent capabilities.
//! * If launched with `PMACS_FAKE_LSP_MODE=rangeonly16`: `rangeonly`
//!   plus UTF-16 position encoding, with strict UTF-16 bounds
//!   validation on `/range` — rejects a client that sent raw byte
//!   columns for non-ASCII text.
//! * If launched with `PMACS_FAKE_LSP_MODE=sighelp`: additionally
//!   advertises `signatureHelpProvider` with `(` / `,` triggers, so a
//!   test can drive the Arc 1d auto-trigger. Every other mode omits the
//!   capability and therefore never auto-triggers.
//! * If launched with `PMACS_FAKE_LSP_MODE=applyeditplan`: the
//!   `WorkspaceEdit` this server hands the client is read verbatim from
//!   the JSON file named by `PMACS_FAKE_LSP_EDIT_PLAN`, both for the
//!   `executeCommand`-driven server→client `workspace/applyEdit` (id
//!   9100) and for `textDocument/rename`. The client's **response** to
//!   9100 is then written, whole, to the file named by
//!   `PMACS_FAKE_LSP_APPLYEDIT_SINK` (written to a sibling `.part` and
//!   renamed, so a reader never sees half a record).
//!
//!   One parameterized mode rather than one mode per fixture: the eight
//!   delete-guard cases differ only in their payload, and a payload the
//!   *test* writes sits next to the assertions that depend on it
//!   instead of being mirrored across two files. Fail-closed — an
//!   unreadable or unparsable plan sends no `applyEdit` at all and
//!   reports itself through the sink, so a broken fixture cannot read
//!   as a pass.
//! * In every mode, `PMACS_FAKE_LSP_RENAME_HOLD_MS` holds the answer
//!   to `textDocument/rename` that many milliseconds (C7c fix round 3).
//! * In every mode, `PMACS_FAKE_LSP_FORMAT_HOLD_MS` holds the
//!   `textDocument/formatting` reply for that many milliseconds before
//!   it is written (E7.3: a formatter that answers after a save's
//!   bounded wait has given up).
//! * In every mode (#558), formatting's capability and answer:
//!   `PMACS_FAKE_LSP_NO_FORMAT_PROVIDER`, when set, leaves
//!   `documentFormattingProvider` out of the `initialize` answer, a
//!   server that does not format (basedpyright's shape);
//!   `PMACS_FAKE_LSP_FORMAT_REGISTER=<language>` sends
//!   `client/registerCapability` for `textDocument/formatting` (id
//!   `fake-format`) right after `initialized`, its `documentSelector`
//!   `[{ "language": <language> }]`, or null for `*`, so a server
//!   that formats only by a later registration can be built with the
//!   knob above; with it set, a `didOpen` or `didChange` carrying
//!   `PMACS-UNREGISTER-FORMAT` sends `client/unregisterCapability` for
//!   that registration, once; `PMACS_FAKE_LSP_FORMAT_ERROR_CODE=<code>`
//!   answers `textDocument/formatting` with a JSON-RPC error of that
//!   code (`-32601`, `MethodNotFound`, as basedpyright answers) instead
//!   of edits. The client's answers to these two requests (ids 9400
//!   and 9401) reach the message sink and are not echoed back.
//! * If launched with `PMACS_FAKE_LSP_MODE=semantichold` (E6b.3): a
//!   full-only, range-capable semantic-token server whose answers are
//!   computed from the document it holds --- every maximal run of ASCII
//!   word bytes is one `namespace` token (legend index 0) --- and are
//!   HELD for `PMACS_FAKE_LSP_SEMANTIC_HOLD_MS` milliseconds before
//!   they are written (`PMACS_FAKE_LSP_SEMANTIC_RANGE_HOLD_MS` for
//!   `/range`, defaulting to the same). The hold makes the window
//!   between a keystroke and the server's answer long enough and
//!   deterministic enough for the headless GPU probe to watch the
//!   frames inside it; the document-derived tokens make the answer
//!   align with the text as a real server's would, so a token typed
//!   into existence appears only when the answer lands.
//! * If launched with `PMACS_FAKE_LSP_MODE=contentmodified` (E6d.2):
//!   every `textDocument/*` request is answered with the
//!   `ContentModified` error (-32801), the spec's "the document moved,
//!   ask again" code, which is what rust-analyzer answers a request
//!   overtaken by the next `didChange`; notifications still update
//!   the held document.
//! * If launched with `PMACS_FAKE_LSP_MODE=clientfault` (C7b fix
//!   round 1): every `textDocument/*` request is answered with
//!   `InvalidParams` (-32602), the code rust-analyzer gives
//!   `prepareRename` on a blank --- the client's own mistake, which
//!   must reach `*errors*` and leave the modeline alone.
//! * If launched with `PMACS_FAKE_LSP_MODE=incremental` (E6d.1): a
//!   server that negotiates `TextDocumentSyncKind.Incremental`
//!   (`textDocumentSync: { openClose, change: 2 }`, the object form
//!   rust-analyzer sends) and applies each ranged `contentChange` to
//!   the document it holds, in order, ranges read in the spec-default
//!   UTF-16 units; `incremental8` is the same server advertising
//!   `positionEncoding: "utf-8"`, so both encodings of a range are
//!   exercised. A change carrying no `range` replaces the document.
//!   Every other mode negotiates full sync (`textDocumentSync: 1`),
//!   which is what the client must fall back to.
//! * If launched with `PMACS_FAKE_LSP_MODE=didsave` (E7c.1): full sync
//!   in the options form with `save: { includeText: true }`, and
//!   `didsavenotext` the same with `save: true`, so a client sends
//!   `textDocument/didSave` with the text and without it. Each
//!   `didSave` received is appended to `PMACS_FAKE_LSP_SAVE_SINK` as
//!   one `{"uri", "text", "dropped", "changes_seen"}` JSON line
//!   (`text` null when the notification carried none, `changes_seen`
//!   the `didChange`s read before it) and answered with a flycheck cycle
//!   --- `$/progress` begin and end on `rust-analyzer/flycheck/<n>`,
//!   title `cargo check` --- which is what rust-analyzer does with a
//!   save. Every other mode declares no `save`, and a conforming
//!   client sends it nothing on save. In `didsave` (the text arrives)
//!   the cycle also publishes what a check would (E7c.3): one
//!   `rustc`-sourced error covering each `CHECKME` in the saved text,
//!   positioned in the saved text, published after the cycle's end
//!   --- and every `didChange` publishes one `pmacs-fake-lsp`-sourced
//!   warning covering each `CHECKME` in the text it holds, as a
//!   server's own analysis does; both sets go out under the same
//!   URI, the check's kept from the last save, so the client sees
//!   the two bases rust-analyzer mixes in one notification. With
//!   `PMACS_FAKE_LSP_DROP_SAVES=n` the first n `didSave`s are recorded
//!   (`dropped: true`) and otherwise ignored. With
//!   `PMACS_FAKE_LSP_SAVE_HOLD_MS=ms` the fake sleeps that long after
//!   recording a save it answers, before its cycle and reading anything
//!   further: a server whose first frame after a save is late (#285's
//!   shape, 1.2 s on a CI runner), so a client that resends a save on a
//!   clock is told apart from one that resends behind its own
//!   `didChange` (E7c fix round 3).
//! * If `PMACS_FAKE_LSP_POSITION_ENCODING` is set (any mode): the
//!   position encoding the server negotiates, `utf-8` as rust-analyzer
//!   does; unset, a mode's own choice or the spec's UTF-16 (E10a.3).
//! * If `PMACS_FAKE_LSP_INIT_SINK` names a file (any mode): the
//!   `initializationOptions` the client sent, as JSON (E7c.2).
//! * If `PMACS_FAKE_LSP_CAPABILITIES_SINK` names a file (any mode): the
//!   `capabilities` the client sent in `initialize`, as JSON (E10v.1).
//! * If `PMACS_FAKE_LSP_PUBLISH_PLAN` names a JSON file (any mode but
//!   `didsave`, E10v.1): the diagnostics this server publishes are that
//!   plan's, not the synthetic pair. The plan is an array of steps, each
//!   `{"method"?, "contains"?, "publish": [{"version"?, "diagnostics"},
//!   ...]}`; the steps fire in order, each once, on the first `didOpen`
//!   or `didChange` after the step before that matches its `method`
//!   (`"textDocument/didOpen"` or `".../didChange"`, either when absent)
//!   and whose held text contains `contains` (any text when absent). A
//!   firing step sends its publishes in order under the notification's
//!   URI, each with its `version` as given (none when absent or null;
//!   the string `"received"` is the version of the notification that
//!   fired the step, as a server publishes for the text it was sent),
//!   so a test scripts the order a real server published in, such as
//!   HLS 2.15.0.0's `v24:error` then `v3:[]` (#479). The plan is read
//!   once, at the first document notification; an unreadable plan
//!   publishes nothing.
//! * If `PMACS_FAKE_LSP_CHANGE_SINK` names a file (any mode): appends
//!   one `{"method", "text", "ranged"}` JSON line per received didOpen
//!   / didChange --- `text` the document as the server holds it after
//!   the notification, `ranged` whether the didChange carried ranges
//!   --- so a test can replay the exact document-sync sequence the
//!   server saw: the auto-pairing Q#AP7 ordering observable ("the
//!   first didChange after `(` carries `()`"), and E6d.1's equality of
//!   the held document under both sync kinds.

use std::collections::HashMap;
use std::io::{self, Read, Write};

#[allow(
    clippy::too_many_lines,
    reason = "linear LSP-method dispatch; splitting a test helper this much fragments the read"
)]
fn main() {
    let mode = std::env::var("PMACS_FAKE_LSP_MODE").unwrap_or_default();
    if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_PID_SINK")
        && let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&sink)
    {
        let _ = writeln!(f, "{}", std::process::id());
    }
    // E10v fix round 1: `crashlater` exits its generation's planned time
    // after it starts.
    if mode == "crashlater" {
        let generation = std::env::var("PMACS_FAKE_LSP_PID_SINK")
            .ok()
            .and_then(|sink| std::fs::read_to_string(sink).ok())
            .map_or(1, |t| t.lines().count().max(1));
        let lifetimes: Vec<u64> = std::env::var("PMACS_FAKE_LSP_LIFETIMES_MS")
            .unwrap_or_default()
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect();
        let lifetime = lifetimes
            .get(generation - 1)
            .or(lifetimes.last())
            .copied()
            .unwrap_or(0);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(lifetime));
            std::process::exit(7);
        });
    }
    if mode == "garbage" {
        write_garbage();
        return;
    }
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    let mut crashed_after_init = false;
    let mut open_docs: HashMap<String, String> = HashMap::new();
    // `filewatchjoin` / `filewatchretire` mid-session triggers.
    let mut didchange_count: u32 = 0;
    // E7c.1: flycheck cycles echoed for `didsave` modes, one token each.
    let mut didsave_count: u32 = 0;
    let mut didsave_seen: u32 = 0;
    // E7c.3: `didsave` mode's two diagnostic sets, the check's (from
    // the last saved text) and the server's own (from the text held).
    let mut check_diagnostics: Vec<serde_json::Value> = Vec::new();
    let mut native_diagnostics: Vec<serde_json::Value> = Vec::new();
    // `fullonly` observability: counts /full responses (rid-1, rid-2…).
    let mut full_count: u32 = 0;
    // E10v.1: the publish plan's steps, read at the first document
    // notification, and how many have fired.
    let mut publish_plan: Option<Vec<serde_json::Value>> = None;
    let mut publish_fired: usize = 0;
    // #558: `PMACS-UNREGISTER-FORMAT` unregisters formatting once.
    let mut format_unregistered = false;
    loop {
        let body = match read_frame(&mut stdin) {
            Ok(Some(b)) => b,
            Ok(None) => return, // EOF
            Err(e) => {
                eprintln!("frame read error: {e}");
                return;
            }
        };
        let msg: serde_json::Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("bad json: {e}");
                continue;
            }
        };
        let method = msg
            .get("method")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        let id = msg.get("id").cloned();
        let params = msg
            .get("params")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        // E8c: the server that stops serving, in its two shapes (see the
        // module docs), ahead of every arm that would answer.
        if mode == "abortonopen"
            && method == "textDocument/didOpen"
            && let Ok(once) = std::env::var("PMACS_FAKE_LSP_ABORT_ONCE")
            && !std::path::Path::new(&once).exists()
        {
            let _ = std::fs::write(&once, std::process::id().to_string());
            std::process::abort();
        }
        // E10v.3: `crashonmarker`, once, on the user's marker, before the
        // message sink below records the notification that carried it.
        if mode == "crashonmarker"
            && (method == "textDocument/didOpen" || method == "textDocument/didChange")
            && params.to_string().contains("PMACS-CRASH-NOW")
            && let Ok(once) = std::env::var("PMACS_FAKE_LSP_ABORT_ONCE")
            && !std::path::Path::new(&once).exists()
        {
            let _ = std::fs::write(&once, std::process::id().to_string());
            std::process::exit(7);
        }
        // E10v.4b: with `PMACS_FAKE_LSP_ABORT_ONCE`, only the first
        // generation to see the command stops; the one restarted after it
        // serves, the command in its document and all.
        if mode == "stopanswering"
            && carries_stop_command(&method, &params)
            && std::env::var("PMACS_FAKE_LSP_ABORT_ONCE").map_or(true, |once| {
                let first = !std::path::Path::new(&once).exists();
                if first {
                    let _ = std::fs::write(&once, std::process::id().to_string());
                }
                first
            })
        {
            if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_STOP_SINK") {
                let _ = std::fs::write(&sink, "stopped");
            }
            loop {
                std::thread::park();
            }
        }
        // #558: formatting by registration; the client's answers are
        // dropped after the message sink below has recorded them.
        if let Ok(language) = std::env::var("PMACS_FAKE_LSP_FORMAT_REGISTER") {
            if method == "initialized" {
                let selector = if language == "*" {
                    serde_json::Value::Null
                } else {
                    serde_json::json!([{ "language": language }])
                };
                write_frame(
                    &mut stdout,
                    &serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 9400,
                        "method": "client/registerCapability",
                        "params": { "registrations": [{
                            "id": "fake-format",
                            "method": "textDocument/formatting",
                            "registerOptions": { "documentSelector": selector }
                        }] }
                    }),
                );
            }
            if !format_unregistered && carries_text(&method, &params, "PMACS-UNREGISTER-FORMAT") {
                format_unregistered = true;
                write_frame(
                    &mut stdout,
                    &serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 9401,
                        "method": "client/unregisterCapability",
                        "params": { "unregisterations": [{
                            "id": "fake-format",
                            "method": "textDocument/formatting"
                        }] }
                    }),
                );
            }
        }
        // T M4.5 `wsconfig`: the client's reply to the
        // `workspace/configuration` request we sent at `initialized`
        // arrives here as a response (id 9001, has `result`, no
        // method). Echo its result array back as a notification so
        // the test can assert what pmacs answered.
        if mode == "wsconfig"
            && method.is_empty()
            && msg.get("result").is_some()
            && id.as_ref().and_then(serde_json::Value::as_u64) == Some(9001)
        {
            let echo = serde_json::json!({
                "jsonrpc": "2.0",
                "method": "pmacs/wsconfig",
                "params": { "answer": msg.get("result").cloned() }
            });
            write_frame(&mut stdout, &echo);
            continue;
        }
        // `applyeditplan`: the client's reply to the server→client
        // `workspace/applyEdit` (id 9100) is the whole observable —
        // `applied` plus `failureReason`. Capture it for the test and
        // stop, so the generic echo arm below does not answer a
        // response as though it were a request.
        if mode == "applyeditplan"
            && method.is_empty()
            && id.as_ref().and_then(serde_json::Value::as_u64) == Some(9100)
        {
            write_sink(&msg);
            continue;
        }
        // T M4.5 async-bridge failure-path test modes:
        //  * `error`  — answer every `textDocument/*` request with a
        //    JSON-RPC error object (drives `Handle:await()` -> failed).
        //  * `silent` — accept the request but never answer it while
        //    staying alive (drives the request-timeout sweep, and
        //    makes supersede deterministic: a superseded handle can
        //    only settle via cancellation, never racing a response).
        // E10v fix round 1: `crashafteranswer` with an error code answers
        // its one request of the user's work with that error, then exits.
        if mode == "crashafteranswer"
            && let Some(idv) = &id
            && !method.is_empty()
            && method != "initialize"
            && method != "shutdown"
            && let Some(code) = std::env::var("PMACS_FAKE_LSP_ERROR_CODE")
                .ok()
                .and_then(|c| c.parse::<i64>().ok())
        {
            let resp = serde_json::json!({
                "jsonrpc": "2.0",
                "id": idv,
                "error": { "code": code, "message": "pmacs-fake-lsp: every answer an error" }
            });
            write_frame(&mut stdout, &resp);
            let _ = stdout.flush();
            std::process::exit(7);
        }
        if method.starts_with("textDocument/") {
            if mode == "error" && id.is_some() {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id.clone(),
                    "error": { "code": -32603, "message": "synthetic error" }
                });
                write_frame(&mut stdout, &resp);
                continue;
            }
            // `contentmodified` (E6d.2): every request is answered with
            // the spec's retry code, as rust-analyzer answers a request
            // the next `didChange` overtook. Notifications (`didOpen`,
            // `didChange`) still update the held document below.
            if mode == "contentmodified" && id.is_some() {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id.clone(),
                    "error": { "code": -32801, "message": "content modified" }
                });
                write_frame(&mut stdout, &resp);
                continue;
            }
            // `clientfault`: every request is the client's mistake by
            // the server's word --- `InvalidParams`, as rust-analyzer
            // answers `prepareRename` where there is nothing to rename.
            if mode == "clientfault" && id.is_some() {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id.clone(),
                    "error": { "code": -32602, "message": "no such position" }
                });
                write_frame(&mut stdout, &resp);
                continue;
            }
            if mode == "silent" || (mode == "crashlater" && id.is_some()) {
                continue;
            }
        }
        let had_id = id.is_some();
        // E10v.3: every message, in the order received.
        if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_MESSAGE_SINK")
            && let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&sink)
        {
            let line = serde_json::json!({
                "pid": std::process::id(),
                "method": method,
                "id": id.clone().unwrap_or(serde_json::Value::Null),
                "uri": params.pointer("/textDocument/uri").cloned().unwrap_or(serde_json::Value::Null),
                "version": params.pointer("/textDocument/version").cloned().unwrap_or(serde_json::Value::Null),
                "text": if method == "textDocument/didOpen" {
                    params.pointer("/textDocument/text").cloned().unwrap_or(serde_json::Value::Null)
                } else {
                    serde_json::Value::Null
                },
            });
            let _ = writeln!(f, "{line}");
        }
        // #558: the client's answer to a formatting registration or
        // unregistration is recorded above and not echoed back.
        if method.is_empty()
            && matches!(
                id.as_ref().and_then(serde_json::Value::as_u64),
                Some(9400 | 9401)
            )
        {
            continue;
        }
        // E10v.5: a planned result for this method.
        if let (Some(idv), Ok(path)) = (&id, std::env::var("PMACS_FAKE_LSP_RESULT_PLAN"))
            && let Some(result) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|plan| plan.get(method.as_str()).cloned())
        {
            // E10v.6: `PMACS_FAKE_LSP_RESULT_HOLD_MS` holds a planned
            // answer, so the user can switch buffers before it lands.
            if let Some(ms) = std::env::var("PMACS_FAKE_LSP_RESULT_HOLD_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
            {
                std::thread::sleep(std::time::Duration::from_millis(ms));
            }
            write_frame(
                &mut stdout,
                &serde_json::json!({ "jsonrpc": "2.0", "id": idv, "result": result }),
            );
            continue;
        }
        match (method.as_str(), id) {
            ("initialize", Some(idv)) => {
                let mut resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "capabilities": {
                            "textDocumentSync": 1,
                            "hoverProvider": true,
                            "completionProvider": { "triggerCharacters": ["."] },
                            "definitionProvider": true,
                            "inlayHintProvider": true,
                            "documentFormattingProvider": true,
                            "diagnosticProvider": { "interFileDependencies": false, "workspaceDiagnostics": false },
                            "semanticTokensProvider": {
                                "legend": {
                                    "tokenTypes": ["namespace", "function", "variable"],
                                    "tokenModifiers": ["declaration", "readonly"]
                                },
                                // The default mode implements /full/delta, so
                                // it truthfully NEGOTIATES delta. Clients may
                                // only send /full/delta when `full` is
                                // `{ "delta": true }`; a bare `true` (the
                                // `fullonly` override below) is full-only.
                                "full": { "delta": true }
                            }
                        },
                        "serverInfo": { "name": "pmacs-fake-lsp", "version": "0.1.0" }
                    }
                });
                // #558: a server that does not format, or formats only
                // by a later registration.
                if std::env::var_os("PMACS_FAKE_LSP_NO_FORMAT_PROVIDER").is_some()
                    && let Some(caps) = resp["result"]["capabilities"].as_object_mut()
                {
                    caps.remove("documentFormattingProvider");
                }
                // E10a.3: `PMACS_FAKE_LSP_POSITION_ENCODING` names the
                // encoding to negotiate in any mode (`utf-8`, as
                // rust-analyzer does); the mode-specific settings below
                // still override it.
                if let Ok(encoding) = std::env::var("PMACS_FAKE_LSP_POSITION_ENCODING") {
                    resp["result"]["capabilities"]["positionEncoding"] =
                        serde_json::Value::from(encoding);
                }
                // T M4.5 Option B: `posecho` negotiates UTF-16 and
                // echoes request positions back (see definition arm)
                // so a test can prove the byte↔UTF-16 round-trip.
                if mode == "posecho" {
                    resp["result"]["capabilities"]["positionEncoding"] =
                        serde_json::Value::from("utf-16");
                }
                // T M4.5: advertise prepareRename only in the
                // prepare-* modes, so the default `rename` mode keeps
                // exercising the no-prepare path.
                if mode == "prepare" || mode == "preprefuse" {
                    resp["result"]["capabilities"]["renameProvider"] =
                        serde_json::json!({ "prepareProvider": true });
                }
                // `fullonly`: a conforming FULL-ONLY semantic-token
                // server — advertises `"full": true` (no delta member)
                // and REJECTS /full/delta below. Exercises the client
                // rule that a stored resultId alone must never cause a
                // delta request.
                if mode == "fullonly" {
                    resp["result"]["capabilities"]["semanticTokensProvider"]["full"] =
                        serde_json::Value::from(true);
                }
                // `semantichold`: full-only AND range-capable, as
                // rust-analyzer advertises both; the client picks.
                if mode == "semantichold" {
                    let p = &mut resp["result"]["capabilities"]["semanticTokensProvider"];
                    p["full"] = serde_json::Value::from(true);
                    p["range"] = serde_json::Value::from(true);
                }
                // `rangeonly`: LSP allows a provider to advertise
                // `range` WITHOUT `full` — the /full arm below rejects
                // in this mode, so a client that ignores the split gets
                // a visible failure instead of silent staleness.
                if mode.starts_with("rangeonly") {
                    let p = &mut resp["result"]["capabilities"]["semanticTokensProvider"];
                    if let Some(obj) = p.as_object_mut() {
                        obj.remove("full");
                        obj.insert("range".into(), serde_json::Value::from(true));
                    }
                }
                // `rangeonly16` additionally negotiates UTF-16, so the
                // /range arm can validate that the client converted its
                // byte columns to UTF-16 code units.
                if mode == "rangeonly16" {
                    resp["result"]["capabilities"]["positionEncoding"] =
                        serde_json::Value::from("utf-16");
                }
                // `incremental` / `incremental8`: ranged didChange, in
                // the object form rust-analyzer advertises; the `8`
                // variant negotiates UTF-8 columns as rust-analyzer
                // does, the bare one the spec's UTF-16 default.
                if mode.starts_with("incremental") {
                    resp["result"]["capabilities"]["textDocumentSync"] =
                        serde_json::json!({ "openClose": true, "change": 2 });
                    if mode == "incremental8" {
                        resp["result"]["capabilities"]["positionEncoding"] =
                            serde_json::Value::from("utf-8");
                    }
                }
                // `didsave` / `didsavenotext` (E7c.1): the options form
                // with `save`, as rust-analyzer declares it (`save:
                // { includeText: false }` there); every other mode
                // declares no `save`, so the client must send no
                // `didSave` to it.
                if mode == "didsave" {
                    resp["result"]["capabilities"]["textDocumentSync"] = serde_json::json!({
                        "openClose": true, "change": 1, "save": { "includeText": true }
                    });
                }
                if mode == "didsavenotext" {
                    resp["result"]["capabilities"]["textDocumentSync"] =
                        serde_json::json!({ "openClose": true, "change": 1, "save": true });
                }
                // Arc 1d: advertise signature help only in `sighelp`, so
                // every other mode keeps the no-auto-trigger path (the
                // `textDocument/signatureHelp` arm below still answers
                // the manual `M-x lsp.signature-help` in any mode).
                if mode == "sighelp" {
                    // "«" (U+00AB, 2 UTF-8 bytes) exercises the rule
                    // that LSP trigger characters are strings, not
                    // ASCII bytes.
                    resp["result"]["capabilities"]["signatureHelpProvider"] = serde_json::json!({
                        "triggerCharacters": ["(", "\u{ab}"],
                        "retriggerCharacters": [","]
                    });
                }
                // T M4.5 hardening `rooturi`: record the `rootUri` the
                // client sent in `initialize` to a side-channel file
                // (env `PMACS_FAKE_LSP_ROOT_SINK`). Lets a test prove
                // the auto-attach path derives the project root from
                // the opened file, not the editor's cwd. Mirrors the
                // `filewatch` mode's `.received` disk side-channel.
                if mode == "rooturi"
                    && let Ok(sink) = std::env::var("PMACS_FAKE_LSP_ROOT_SINK")
                {
                    let recorded = params
                        .get("rootUri")
                        .and_then(|v| v.as_str())
                        .unwrap_or("<null>");
                    let _ = std::fs::write(&sink, recorded);
                }
                // E7c.2: record the `initializationOptions` the client
                // sent, in any mode (env `PMACS_FAKE_LSP_INIT_SINK`), so
                // a test can prove what a config resolved to at spawn.
                if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_INIT_SINK") {
                    let recorded = params
                        .get("initializationOptions")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let _ = std::fs::write(&sink, recorded.to_string());
                }
                // E10v.1: the client capabilities, so a test can read
                // what the client advertised (`versionSupport`).
                if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_CAPABILITIES_SINK") {
                    let recorded = params
                        .get("capabilities")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let _ = std::fs::write(&sink, recorded.to_string());
                }
                write_frame(&mut stdout, &resp);
                if mode == "crash" {
                    crashed_after_init = true;
                }
            }
            // T M4.5 `wsconfig`: pull config the way gopls / pyright
            // / clangd do right after initialize.
            ("initialized", _) if mode == "wsconfig" => {
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9001,
                    "method": "workspace/configuration",
                    "params": { "items": [
                        { "section": "pmacs.probe" },
                        { "section": "does.not.exist" }
                    ] }
                });
                write_frame(&mut stdout, &req);
            }
            // T M4.5 `inlayrefresh` / `semantictokensrefresh`: right
            // after initialize, signal that cached inlay hints /
            // semantic tokens are stale via the matching server→client
            // refresh request. The client must answer (null) and
            // re-pull the corresponding `textDocument/*`.
            ("initialized", _) if mode == "inlayrefresh" => {
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9200,
                    "method": "workspace/inlayHint/refresh",
                    "params": serde_json::Value::Null
                });
                write_frame(&mut stdout, &req);
            }
            ("initialized", _) if mode == "semantictokensrefresh" => {
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9201,
                    "method": "workspace/semanticTokens/refresh",
                    "params": serde_json::Value::Null
                });
                write_frame(&mut stdout, &req);
            }
            // T M4.5 `filewatch`: dynamically register a
            // `workspace/didChangeWatchedFiles` watcher (RelativePattern
            // rooted at PMACS_FAKE_LSP_WATCH_BASE, `**/*.txt`, all
            // kinds). The client must reply null and start watching.
            ("initialized", _) if mode == "filewatch" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9300,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-1",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": {
                                "baseUri": format!("file://{base}"),
                                "pattern": "**/*.txt"
                            },
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 D1: `filewatchabs` registers the same watcher
            // as a PLAIN-STRING glob — `<base>/**/*.txt`, the form
            // rust-analyzer and gopls actually send. Per LSP it matches
            // the file's ABSOLUTE path; its relative reading matches
            // nothing, so the mode discriminates the match subject.
            ("initialized", _) if mode == "filewatchabs" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9301,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-abs",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": format!("{base}/**/*.txt"),
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 D3: `filewatchjoin` registers one watcher at
            // initialized and a SECOND one — same base, different
            // pattern — on the first didChange it receives. The
            // didChange is the test's trigger for a mid-session join,
            // which is what the join-wakes / registration-epoch /
            // queued-baseline witnesses need and no
            // at-initialized-only mode can produce.
            ("initialized", _) if mode == "filewatchjoin" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9310,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-j1",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": {
                                "baseUri": format!("file://{base}"),
                                "pattern": "**/*.aaa"
                            },
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 D3: `filewatchretire` registers at
            // initialized, UNREGISTERS on the first didChange (the
            // group's last member leaves — retirement), and
            // re-registers on the second (a fresh group whose
            // baseline folds whatever happened while unwatched).
            ("initialized", _) if mode == "filewatchretire" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9320,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-r1",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": {
                                "baseUri": format!("file://{base}"),
                                "pattern": "**/*.txt"
                            },
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 review P1 guard: `filewatchbare` registers a
            // BARE STRING with no base and no leading `/` — `*.txt`.
            // The string arm and the `filewatchflat` arm below carry the
            // same pattern deliberately: `flat` proves a
            // RelativePattern stays relative, and this proves the
            // classification is read from THE PATTERN rather than from
            // the union arm it arrived in. The first fix for #233
            // called every string absolute, which matched this against
            // `<base>/foo.txt` and broke a case that had worked since
            // May. Without this mode that regression is invisible.
            ("initialized", _) if mode == "filewatchbare" => {
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9304,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-bare",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": "*.txt",
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 F2 guard: `filewatchflat` registers a
            // RelativePattern whose pattern has no leading `**/`
            // (`*.txt` at the base). It matches base-level files
            // RELATIVELY and no absolute path at all, so a fix that
            // matches every form against the absolute path goes red.
            ("initialized", _) if mode == "filewatchflat" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                let req = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9302,
                    "method": "client/registerCapability",
                    "params": { "registrations": [{
                        "id": "watch-flat",
                        "method": "workspace/didChangeWatchedFiles",
                        "registerOptions": { "watchers": [{
                            "globPattern": {
                                "baseUri": format!("file://{base}"),
                                "pattern": "*.txt"
                            },
                            "kind": 7
                        }] }
                    }] }
                });
                write_frame(&mut stdout, &req);
            }
            // Issue #233 D2: `filewatchrereg` registers the SAME id
            // twice with no unregister between — `**/*.old` then
            // `**/*.new` — exactly rust-analyzer's shape. The second
            // registration must supersede the first: only `.new`
            // events may ever reach `.received`.
            ("initialized", _) if mode == "filewatchrereg" => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                for (rid, pattern) in [(9303, "**/*.old"), (9304, "**/*.new")] {
                    let req = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": rid,
                        "method": "client/registerCapability",
                        "params": { "registrations": [{
                            "id": "watch-re",
                            "method": "workspace/didChangeWatchedFiles",
                            "registerOptions": { "watchers": [{
                                "globPattern": {
                                    "baseUri": format!("file://{base}"),
                                    "pattern": pattern
                                },
                                "kind": 7
                            }] }
                        }] }
                    });
                    write_frame(&mut stdout, &req);
                }
            }
            ("initialized", _) => {}
            // T M4.5: the client's file-watch notifications. Append
            // `type uri` lines to `<base>/.received` as a test
            // side-channel (the protocol stream is drained by the Lua
            // server-request pump, so a disk channel is observable).
            ("workspace/didChangeWatchedFiles", _) => {
                let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                if !base.is_empty()
                    && let Some(changes) = params.get("changes").and_then(|c| c.as_array())
                    && let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(format!("{base}/.received"))
                {
                    use std::io::Write as _;
                    for ch in changes {
                        let t = ch
                            .get("type")
                            .and_then(serde_json::Value::as_i64)
                            .unwrap_or(0);
                        let u = ch
                            .get("uri")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or("");
                        let _ = writeln!(f, "{t} {u}");
                    }
                }
            }
            ("shutdown", Some(idv)) => {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": serde_json::Value::Null
                });
                write_frame(&mut stdout, &resp);
            }
            ("exit", _) => return,
            ("textDocument/completion", Some(idv)) => {
                // E10a.1: `PMACS_FAKE_LSP_COMPLETION_PLAN` names a JSON
                // file whose content is the answer's `result`, whole,
                // so a test writes the items beside what it asserts of
                // them. An unreadable plan answers `null`, an empty
                // list to the client, so a broken fixture opens no
                // popup and cannot read as a pass.
                if let Ok(plan) = std::env::var("PMACS_FAKE_LSP_COMPLETION_PLAN") {
                    let result = std::fs::read_to_string(&plan)
                        .ok()
                        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
                        .unwrap_or(serde_json::Value::Null);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "result": result
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // E7.4: `PMACS_FAKE_LSP_COMPLETION_EXTRA_EDIT=line:col:text`
                // gives every item one `additionalTextEdits` entry
                // inserting `text` (with `\n` spelled `\\n`) at that
                // position --- an auto-import's shape.
                let extra = std::env::var("PMACS_FAKE_LSP_COMPLETION_EXTRA_EDIT")
                    .ok()
                    .and_then(|spec| {
                        let mut parts = spec.splitn(3, ':');
                        let line: u32 = parts.next()?.parse().ok()?;
                        let col: u32 = parts.next()?.parse().ok()?;
                        let text = parts.next()?.replace("\\n", "\n");
                        Some(serde_json::json!([{
                            "range": {
                                "start": { "line": line, "character": col },
                                "end": { "line": line, "character": col }
                            },
                            "newText": text
                        }]))
                    });
                let mut resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "isIncomplete": false,
                        "items": [
                            {
                                "label": "println",
                                "kind": 3,
                                "detail": "macro println!",
                                "documentation": {
                                    "kind": "markdown",
                                    "value": "Prints to stdout with a newline."
                                },
                                "insertText": "println!"
                            },
                            {
                                "label": "print",
                                "kind": 3,
                                "detail": "macro print!",
                                "insertText": "print!"
                            },
                            {
                                "label": "panic",
                                "kind": 3,
                                "detail": "macro panic!",
                                "insertText": "panic!"
                            }
                        ]
                    }
                });
                if let Some(extra) = extra
                    && let Some(items) = resp
                        .get_mut("result")
                        .and_then(|r| r.get_mut("items"))
                        .and_then(serde_json::Value::as_array_mut)
                {
                    for item in items {
                        item["additionalTextEdits"] = extra.clone();
                    }
                }
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/hover", Some(idv)) => {
                if let Some(ms) = std::env::var("PMACS_FAKE_LSP_HOVER_DELAY_MS")
                    .ok()
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                }
                let lines = std::env::var("PMACS_FAKE_LSP_HOVER_LINES")
                    .ok()
                    .and_then(|v| v.parse::<usize>().ok());
                let result = match lines {
                    Some(0) => serde_json::Value::Null,
                    Some(n) => {
                        use std::fmt::Write as _;
                        let width = std::env::var("PMACS_FAKE_LSP_HOVER_LINE_BYTES")
                            .ok()
                            .and_then(|v| v.parse::<usize>().ok());
                        let mut value = String::from("```rust\nfn hovered()\n```\n\n");
                        for i in 0..n {
                            let mut line = format!("line {i} of the long hover");
                            if let Some(width) = width {
                                while line.len() + 'é'.len_utf8() <= width {
                                    line.push('é');
                                }
                            }
                            let _ = writeln!(value, "{line}");
                        }
                        serde_json::json!({
                            "contents": { "kind": "markdown", "value": value }
                        })
                    }
                    None => serde_json::json!({
                        "contents": {
                            "kind": "markdown",
                            "value": "# pmacs-fake-lsp\n\nSynthetic hover content for the symbol under cursor."
                        },
                        "range": {
                            "start": { "line": 0, "character": 0 },
                            "end":   { "line": 0, "character": 4 }
                        }
                    }),
                };
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": result,
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/signatureHelp", Some(idv))
                if std::env::var_os("PMACS_FAKE_LSP_SIG_NONASCII").is_some() =>
            {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "signatures": [{
                            "label": "fn größe(höhe: u8, b: u8)",
                            "parameters": [{ "label": [9, 17] }, { "label": [19, 24] }],
                        }],
                        "activeSignature": 0,
                        "activeParameter": 0
                    }
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/signatureHelp", Some(idv)) => {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "signatures": [
                            {
                                "label": "fn echo(name: &str, count: usize) -> String",
                                "documentation": "Echoes `name` `count` times.",
                                "parameters": [
                                    { "label": "name: &str" },
                                    { "label": "count: usize" }
                                ],
                                "activeParameter": 1
                            }
                        ],
                        "activeSignature": 0,
                        "activeParameter": 1
                    }
                });
                write_frame(&mut stdout, &resp);
            }
            ("workspace/didChangeConfiguration", _) => {
                // Record the pushed `settings` so a test can assert the
                // daemon delivered configuration after `initialized` (the
                // push-model config-delivery path push-only servers like the
                // VS Code JSON server rely on). One JSON line per push.
                if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_CONFIG_SINK") {
                    use std::io::Write as _;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&sink)
                    {
                        let settings = params
                            .get("settings")
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        let _ = writeln!(f, "{settings}");
                    }
                }
            }
            ("textDocument/didOpen" | "textDocument/didChange", _) => {
                if method == "textDocument/didChange" {
                    didchange_count += 1;
                    // `semantictokensrefresh` (E6d.5): a refresh after
                    // every didChange as well, which is rust-analyzer's
                    // cadence --- it asks after nearly every edit --- so
                    // a client that answers each with a request it
                    // never awaits is caught by the job it leaves.
                    if mode == "semantictokensrefresh" {
                        let req = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 9300 + u64::from(didchange_count),
                            "method": "workspace/semanticTokens/refresh",
                            "params": serde_json::Value::Null
                        });
                        write_frame(&mut stdout, &req);
                    }
                    let base = std::env::var("PMACS_FAKE_LSP_WATCH_BASE").unwrap_or_default();
                    // `filewatchjoin` / `filewatchretire`: a didChange
                    // is the test's mid-session trigger; see the
                    // `initialized` arms above.
                    if mode == "filewatchjoin" && didchange_count == 1 {
                        let req = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 9311,
                            "method": "client/registerCapability",
                            "params": { "registrations": [{
                                "id": "watch-j2",
                                "method": "workspace/didChangeWatchedFiles",
                                "registerOptions": { "watchers": [{
                                    "globPattern": {
                                        "baseUri": format!("file://{base}"),
                                        "pattern": "**/*.bbb"
                                    },
                                    "kind": 7
                                }] }
                            }] }
                        });
                        write_frame(&mut stdout, &req);
                    }
                    if mode == "filewatchretire" && didchange_count == 1 {
                        let req = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 9321,
                            "method": "client/unregisterCapability",
                            "params": { "unregisterations": [{
                                "id": "watch-r1",
                                "method": "workspace/didChangeWatchedFiles"
                            }] }
                        });
                        write_frame(&mut stdout, &req);
                    }
                    if mode == "filewatchretire" && didchange_count == 2 {
                        let req = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": 9322,
                            "method": "client/registerCapability",
                            "params": { "registrations": [{
                                "id": "watch-r2",
                                "method": "workspace/didChangeWatchedFiles",
                                "registerOptions": { "watchers": [{
                                    "globPattern": {
                                        "baseUri": format!("file://{base}"),
                                        "pattern": "**/*.txt"
                                    },
                                    "kind": 7
                                }] }
                            }] }
                        });
                        write_frame(&mut stdout, &req);
                    }
                }
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                // The version this notification carried, for a planned
                // publish at `"received"` (E10v fix round 1).
                let version = params
                    .pointer("/textDocument/version")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                // The document as the server holds it after this
                // notification: a didOpen's text; a didChange's
                // changes applied in order to the held text, a ranged
                // one replacing its range (E6d.1) and an unranged one
                // the whole document.
                let mut ranged = false;
                let text = if method == "textDocument/didOpen" {
                    params
                        .get("textDocument")
                        .and_then(|t| t.get("text"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                } else {
                    let held = uri
                        .as_str()
                        .and_then(|u| open_docs.get(u))
                        .cloned()
                        .unwrap_or_default();
                    params
                        .get("contentChanges")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|changes| {
                            let mut doc = held;
                            for change in changes {
                                let text = change.get("text")?.as_str()?;
                                match change.get("range") {
                                    Some(range) => {
                                        ranged = true;
                                        let utf8 = mode == "incremental8";
                                        let start = range_offset(&doc, range.get("start")?, utf8)?;
                                        let end = range_offset(&doc, range.get("end")?, utf8)?;
                                        if start > end || end > doc.len() {
                                            return None;
                                        }
                                        doc.replace_range(start..end, text);
                                    }
                                    None => text.clone_into(&mut doc),
                                }
                            }
                            Some(doc)
                        })
                };
                if let (Some(uri_s), Some(text)) = (uri.as_str(), text.as_deref()) {
                    open_docs.insert(uri_s.to_owned(), text.to_owned());
                }
                // E7c.3, `didsave` mode: the server's own analysis of
                // the text it now holds, published with the check's
                // last set --- rust-analyzer's mix.
                if mode == "didsave"
                    && let Some(text) = text.as_deref()
                {
                    native_diagnostics = marker_diagnostics(text, "pmacs-fake-lsp", 2, "e7c: held");
                    let mut all = check_diagnostics.clone();
                    all.extend(native_diagnostics.iter().cloned());
                    let notification = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": { "uri": uri, "diagnostics": all },
                    });
                    write_frame(&mut stdout, &notification);
                }
                // Auto-pairing Q#AP7: the ordering observable is "the
                // FIRST didChange after `(` carries `()`" — provable
                // only from what the server actually received, in
                // order. Mirror of `PMACS_FAKE_LSP_ROOT_SINK`: append
                // one JSON line per didOpen/didChange to the sink
                // file so a test can replay the exact sequence.
                if let (Ok(sink), Some(text)) =
                    (std::env::var("PMACS_FAKE_LSP_CHANGE_SINK"), text.as_deref())
                {
                    use std::io::Write as _;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&sink)
                    {
                        let line =
                            serde_json::json!({ "method": method, "text": text, "ranged": ranged });
                        let _ = writeln!(f, "{line}");
                    }
                }
                let echo = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "pmacs/echo",
                    "params": {
                        "method": method,
                        "uri": uri,
                    }
                });
                write_frame(&mut stdout, &echo);
                // Arc 8 Stage 3b: `leanprogress` mode emits one
                // `$/lean/fileProgress` covering line 0, so the Lean
                // subscriber can be pinned end-to-end through the real
                // drain rather than by calling its handler directly.
                if mode == "leanprogress" && uri.is_string() {
                    let progress = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "$/lean/fileProgress",
                        "params": {
                            "textDocument": { "uri": uri, "version": 1 },
                            "processing": [{
                                "range": {
                                    "start": { "line": 0, "character": 0 },
                                    "end":   { "line": 1, "character": 0 }
                                },
                                "kind": 1
                            }]
                        }
                    });
                    write_frame(&mut stdout, &progress);
                }
                // E10v.1: a publish plan replaces the synthetic pair.
                let plan_path = std::env::var("PMACS_FAKE_LSP_PUBLISH_PLAN").ok();
                if let (Some(path), true) = (&plan_path, uri.is_string() && mode != "didsave") {
                    let steps = publish_plan.get_or_insert_with(|| {
                        std::fs::read_to_string(path)
                            .ok()
                            .and_then(|t| serde_json::from_str::<Vec<serde_json::Value>>(&t).ok())
                            .unwrap_or_default()
                    });
                    if let Some(step) = steps.get(publish_fired) {
                        let method_ok = step
                            .get("method")
                            .and_then(serde_json::Value::as_str)
                            .is_none_or(|m| m == method);
                        let text_ok = step
                            .get("contains")
                            .and_then(serde_json::Value::as_str)
                            .is_none_or(|c| text.as_deref().is_some_and(|t| t.contains(c)));
                        if method_ok && text_ok {
                            publish_fired += 1;
                            let publishes = step
                                .get("publish")
                                .and_then(serde_json::Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            for p in publishes {
                                let mut params = serde_json::json!({
                                    "uri": uri,
                                    "diagnostics": p.get("diagnostics").cloned()
                                        .unwrap_or_else(|| serde_json::json!([])),
                                });
                                if let Some(v) = p.get("version").filter(|v| !v.is_null()) {
                                    params["version"] = if v == "received" {
                                        version.clone()
                                    } else {
                                        v.clone()
                                    };
                                }
                                write_frame(
                                    &mut stdout,
                                    &serde_json::json!({
                                        "jsonrpc": "2.0",
                                        "method": "textDocument/publishDiagnostics",
                                        "params": params,
                                    }),
                                );
                            }
                        }
                    }
                }
                // Also push a synthetic `publishDiagnostics`
                // notification with two entries (one Error, one
                // Warning) so M4.6 tests can exercise the store ---
                // except in `didsave`, whose two marker sets are the
                // whole of what it publishes (E7c.3), and under a
                // publish plan (E10v.1).
                if uri.is_string() && mode != "didsave" && plan_path.is_none() {
                    let diags = serde_json::json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {
                            "uri": uri,
                            "diagnostics": [
                                {
                                    "range": {
                                        "start": { "line": 0, "character": 4 },
                                        "end":   { "line": 0, "character": 8 },
                                    },
                                    "severity": 1,
                                    "message": "synthetic error",
                                    "source": "pmacs-fake-lsp",
                                    "code": "E0001"
                                },
                                {
                                    "range": {
                                        "start": { "line": 2, "character": 0 },
                                        "end":   { "line": 2, "character": 5 },
                                    },
                                    "severity": 2,
                                    "message": "synthetic warning",
                                    "source": "pmacs-fake-lsp",
                                    "code": "W0001"
                                }
                            ]
                        }
                    });
                    write_frame(&mut stdout, &diags);
                }
            }
            ("textDocument/definition", Some(idv)) => {
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                // `posecho`: echo the request's own position back as
                // the range (so the stored byte offset round-trips iff
                // encode∘decode is correct) AND stamp the *wire*
                // `character` the client sent into the result `uri` as
                // `pos:N` (so the test can see the intermediate UTF-16
                // value and prove the outbound encode was non-identity;
                // the `uri` string is not a Position so the client's
                // inbound rewrite leaves it untouched).
                let (uri, range) = if mode == "posecho" {
                    let pos = params
                        .get("position")
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    let ch = pos
                        .get("character")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(0);
                    (
                        serde_json::Value::from(format!("pos:{ch}")),
                        serde_json::json!({ "start": pos, "end": pos }),
                    )
                } else if mode == "defenv" {
                    // T M4.5 L1 cross-file: point the definition at a
                    // *different* file URI supplied via env, so the
                    // client must decode the URI, open-or-reuse that
                    // buffer, and reposition (SP-4 Gap A path).
                    let target = std::env::var("PMACS_FAKE_LSP_DEF_URI").unwrap_or_default();
                    (
                        serde_json::Value::from(target),
                        serde_json::json!({
                            "start": { "line": 2, "character": 0 },
                            "end":   { "line": 2, "character": 3 }
                        }),
                    )
                } else {
                    (
                        uri,
                        serde_json::json!({
                            "start": { "line": 7, "character": 4 },
                            "end":   { "line": 7, "character": 9 }
                        }),
                    )
                };
                // `posecho` (E10v.5): the echoed range under the request's
                // own document, whose text it is converted against, and the
                // `pos:N` stamp in a second location's `uri`, since a
                // position is converted against the document its location
                // names and `pos:N` names none.
                let result = if mode == "posecho" {
                    let own = params
                        .get("textDocument")
                        .and_then(|t| t.get("uri"))
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    serde_json::json!([{ "uri": own, "range": range }, { "uri": uri, "range": range }])
                } else {
                    serde_json::json!([{ "uri": uri, "range": range }])
                };
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": result
                });
                write_frame(&mut stdout, &resp);
            }
            // T M4.5 Location-shaped nav. Distinct line per method so
            // a test can confirm each routes into its own kind slot.
            (
                m @ ("textDocument/references"
                | "textDocument/declaration"
                | "textDocument/typeDefinition"
                | "textDocument/implementation"),
                Some(idv),
            ) => {
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let line = match m {
                    "textDocument/references" => 11,
                    "textDocument/declaration" => 21,
                    "textDocument/typeDefinition" => 31,
                    _ => 41, // implementation
                };
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [{
                        "uri": uri,
                        "range": {
                            "start": { "line": line, "character": 2 },
                            "end":   { "line": line, "character": 6 }
                        }
                    }]
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/formatting", Some(idv)) => {
                // E7.3: `PMACS_FAKE_LSP_FORMAT_HOLD_MS` holds the reply,
                // so a save's bounded wait can be exceeded by a server
                // that then answers --- the late-answer path.
                hold_for("PMACS_FAKE_LSP_FORMAT_HOLD_MS", None);
                // #558: an error in place of edits, with the code given.
                if let Some(code) = std::env::var("PMACS_FAKE_LSP_FORMAT_ERROR_CODE")
                    .ok()
                    .and_then(|c| c.parse::<i64>().ok())
                {
                    write_frame(
                        &mut stdout,
                        &serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": idv,
                            "error": {
                                "code": code,
                                "message": "Unhandled method textDocument/formatting"
                            }
                        }),
                    );
                    continue;
                }
                // Synthetic two-edit reply: trim leading whitespace on
                // line 0 and append a semicolon at line 3, col 7.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [
                        {
                            "range": {
                                "start": { "line": 0, "character": 0 },
                                "end":   { "line": 0, "character": 4 }
                            },
                            "newText": ""
                        },
                        {
                            "range": {
                                "start": { "line": 3, "character": 7 },
                                "end":   { "line": 3, "character": 7 }
                            },
                            "newText": ";"
                        }
                    ]
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/prepareRename", Some(idv)) => {
                // `posecho` negotiates UTF-16. Validate the request
                // position before replying so the position-codec test
                // below catches byte-column regressions in this builder.
                if mode == "posecho"
                    && let Some(message) = utf16_position_error(&params, &open_docs)
                {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": { "code": -32602, "message": message }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5: `preprefuse` → null (not renameable here);
                // otherwise the `{ range, placeholder }` shape over
                // the line-0 cols 3..6 span ("foo").
                let result = if mode == "preprefuse" {
                    serde_json::Value::Null
                } else {
                    serde_json::json!({
                        "range": {
                            "start": { "line": 0, "character": 3 },
                            "end":   { "line": 0, "character": 6 }
                        },
                        "placeholder": "foo"
                    })
                };
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": result
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/rename", Some(idv)) => {
                // `PMACS_FAKE_LSP_RENAME_HOLD_MS` holds the answer (a
                // slow request for the activity indicator's rows, C7c
                // fix round 3); nothing is read while it lasts.
                hold_for("PMACS_FAKE_LSP_RENAME_HOLD_MS", None);
                // Same UTF-16 validation as prepareRename: rename and
                // prepareRename both carry a single Position.
                if mode == "posecho"
                    && let Some(message) = utf16_position_error(&params, &open_docs)
                {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": { "code": -32602, "message": message }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5 L2: reply with a `WorkspaceEdit`. The edit
                // replaces the 3-char span at line 0, cols 3..6 with
                // the requested `newName` (so the test can assert the
                // buffer text changed). In `rename` mode a *second*
                // file URI is taken from `PMACS_FAKE_LSP_RENAME_URI`
                // and given the same edit, plus a `create` resource
                // op — exercising the cross-file applier and the
                // unsupported-op count. Otherwise the edit is
                // single-file (the request's own document).
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let new_name = params
                    .get("newName")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("renamed")
                    .to_owned();
                let edit = serde_json::json!([{
                    "range": {
                        "start": { "line": 0, "character": 3 },
                        "end":   { "line": 0, "character": 6 }
                    },
                    "newText": new_name
                }]);
                let workspace_edit = if mode == "applyeditplan" {
                    // The user-initiated caller of the same applier.
                    // Whatever plan the test wrote drives `M-x
                    // lsp.rename`, so the status-line half of the
                    // failure contract is reachable from a test.
                    match edit_plan() {
                        Ok(plan) => plan,
                        Err(message) => {
                            write_sink(&serde_json::json!({ "fakeError": message }));
                            serde_json::json!({})
                        }
                    }
                } else if mode == "rename" {
                    let second = std::env::var("PMACS_FAKE_LSP_RENAME_URI").unwrap_or_default();
                    serde_json::json!({
                        "documentChanges": [
                            {
                                "textDocument": { "uri": uri, "version": 1 },
                                "edits": edit.clone()
                            },
                            {
                                "textDocument": { "uri": second, "version": 1 },
                                "edits": edit.clone()
                            }
                        ]
                    })
                } else {
                    let mut changes = serde_json::Map::new();
                    changes.insert(uri.as_str().unwrap_or("").to_owned(), edit);
                    serde_json::json!({ "changes": changes })
                };
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": workspace_edit
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/codeAction", Some(idv)) => {
                // T M4.5 L3: two actions — one with an inline edit
                // (replace line-0 cols 3..6 with "ED1"), one that is
                // command-only (the client must `executeCommand` it,
                // and we then drive the change via a server→client
                // `applyEdit`). The command carries the document URI
                // as its argument so the executeCommand arm knows
                // what to edit.
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let mut changes = serde_json::Map::new();
                changes.insert(
                    uri.as_str().unwrap_or("").to_owned(),
                    serde_json::json!([{
                        "range": {
                            "start": { "line": 0, "character": 3 },
                            "end":   { "line": 0, "character": 6 }
                        },
                        "newText": "ED1"
                    }]),
                );
                // Command action first so a "apply the first action"
                // client drives the executeCommand→applyEdit path;
                // the inline-edit action second still exercises the
                // CodeAction.edit normalisation in the store.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [
                        {
                            "title": "Run server command",
                            "kind": "refactor",
                            "command": {
                                "title": "Run",
                                "command": "pmacs.fake.applyEdit",
                                "arguments": [uri]
                            }
                        },
                        {
                            "title": "Inline fix",
                            "kind": "quickfix",
                            "edit": { "changes": changes }
                        }
                    ]
                });
                write_frame(&mut stdout, &resp);
            }
            ("workspace/executeCommand", Some(idv)) => {
                // T M4.5 L3: the real edit is delivered out of band
                // via a server→client `workspace/applyEdit` request
                // (id 9100), exactly as rust-analyzer et al. do.
                // Replace line-1 cols 0..3 with "ED2". Then answer
                // the original executeCommand with a null result; the
                // client's reply to 9100 lands in the default arm and
                // is ignored.
                let cmd = params
                    .get("command")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if cmd == "pmacs.fake.applyEdit" {
                    let target = params
                        .get("arguments")
                        .and_then(serde_json::Value::as_array)
                        .and_then(|a| a.first())
                        .cloned()
                        .unwrap_or(serde_json::Value::Null);
                    // T M4.5 L4 `resourceops`: deliver an ordered
                    // documentChanges that creates a file, fills it
                    // (create-before-edit ordering), renames a
                    // sibling, and deletes another — paths derived
                    // from the request URI's directory so the test
                    // doesn't have to thread them through env.
                    if mode == "applyeditplan" {
                        // Fail-closed: with no readable plan there is
                        // nothing meaningful to apply, so send no
                        // `applyEdit` at all and report through the
                        // sink. Sending an empty edit instead would
                        // make the client answer `applied = false` for
                        // a fixture reason, which is indistinguishable
                        // from the refusal these tests are asserting.
                        match edit_plan() {
                            Ok(plan) => {
                                let apply = serde_json::json!({
                                    "jsonrpc": "2.0",
                                    "id": 9100,
                                    "method": "workspace/applyEdit",
                                    "params": { "label": "fake plan", "edit": plan }
                                });
                                write_frame(&mut stdout, &apply);
                            }
                            Err(message) => {
                                write_sink(&serde_json::json!({ "fakeError": message }));
                            }
                        }
                        let resp = serde_json::json!({
                            "jsonrpc": "2.0",
                            "id": idv,
                            "result": serde_json::Value::Null
                        });
                        write_frame(&mut stdout, &resp);
                        continue;
                    }
                    let we = if mode == "resourceops" {
                        let s = target.as_str().unwrap_or("");
                        let base = match s.rfind('/') {
                            Some(i) => &s[..=i],
                            None => "",
                        };
                        let created = format!("{base}created.rs");
                        let b = format!("{base}b.rs");
                        let b2 = format!("{base}b2.rs");
                        let c = format!("{base}c.rs");
                        serde_json::json!({
                            "documentChanges": [
                                { "kind": "create", "uri": created },
                                {
                                    "textDocument": { "uri": created, "version": 1 },
                                    "edits": [{
                                        "range": {
                                            "start": { "line": 0, "character": 0 },
                                            "end":   { "line": 0, "character": 0 }
                                        },
                                        "newText": "NEW"
                                    }]
                                },
                                { "kind": "rename", "oldUri": b, "newUri": b2 },
                                { "kind": "delete", "uri": c }
                            ]
                        })
                    } else {
                        serde_json::json!({
                            "documentChanges": [{
                                "textDocument": { "uri": target, "version": 1 },
                                "edits": [{
                                    "range": {
                                        "start": { "line": 1, "character": 0 },
                                        "end":   { "line": 1, "character": 3 }
                                    },
                                    "newText": "ED2"
                                }]
                            }]
                        })
                    };
                    let apply = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 9100,
                        "method": "workspace/applyEdit",
                        "params": { "label": "fake refactor", "edit": we }
                    });
                    write_frame(&mut stdout, &apply);
                }
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": serde_json::Value::Null
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/semanticTokens/full", Some(idv)) => {
                // `semantichold` (E6b.3): tokens from the document as
                // the server holds it at THIS point of the stream, then
                // the hold, then the answer. Notifications that arrive
                // during the hold wait in the pipe, as they would
                // behind a slow server's main loop.
                if mode == "semantichold" {
                    full_count += 1;
                    let uri = params
                        .get("textDocument")
                        .and_then(|t| t.get("uri"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let data = word_tokens(open_docs.get(uri).map_or("", String::as_str), None);
                    hold_for("PMACS_FAKE_LSP_SEMANTIC_HOLD_MS", None);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "result": { "resultId": format!("hold-{full_count}"), "data": data }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // `rangeonly`: a range-only provider rejects /full —
                // the client should have sent a range request.
                if mode.starts_with("rangeonly") {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": {
                            "code": -32601,
                            "message": "semanticTokens/full not supported"
                        }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // `fullonly`: bump the resultId per request so a test
                // can observe WHICH pull refreshed the store — a
                // repull that wrongly went to /full/delta is rejected
                // and leaves the previous rid in place.
                if mode == "fullonly" {
                    full_count += 1;
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "result": {
                            "resultId": format!("rid-{full_count}"),
                            "data": [0, 0, 4, 1, 1, 0, 5, 3, 2, 0, 2, 2, 7, 0, 2]
                        }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5: relative-encoded `data`. Three tokens:
                //   [0,0,4,1,1]  line 0 col 0 len 4, function, decl
                //   [0,5,3,2,0]  same line col 5 len 3, variable
                //   [2,2,7,0,2]  +2 lines col 2 len 7, namespace, ro
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "resultId": "rid-1",
                        "data": [0, 0, 4, 1, 1, 0, 5, 3, 2, 0, 2, 2, 7, 0, 2]
                    }
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/semanticTokens/range", Some(idv)) => {
                // `semantichold` (E6b.3): the same document-derived
                // tokens, restricted to the requested lines, under the
                // range hold (which defaults to the full hold).
                if mode == "semantichold" {
                    full_count += 1;
                    // Append the range asked for to PMACS_FAKE_RANGE_SINK
                    // when named, one JSON line per request, so a test
                    // can read which lines the client chose (E6b.4).
                    if let Ok(sink) = std::env::var("PMACS_FAKE_RANGE_SINK") {
                        use std::io::Write as _;
                        if let Ok(mut f) = std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&sink)
                        {
                            let _ =
                                writeln!(f, "{}", params.get("range").cloned().unwrap_or_default());
                        }
                    }
                    let uri = params
                        .get("textDocument")
                        .and_then(|t| t.get("uri"))
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let line = |key: &str| {
                        params
                            .get("range")
                            .and_then(|r| r.get(key))
                            .and_then(|p| p.get("line"))
                            .and_then(serde_json::Value::as_u64)
                            .map_or(0, |l| u32::try_from(l).unwrap_or(u32::MAX))
                    };
                    let lines = (line("start"), line("end"));
                    let data =
                        word_tokens(open_docs.get(uri).map_or("", String::as_str), Some(lines));
                    hold_for(
                        "PMACS_FAKE_LSP_SEMANTIC_RANGE_HOLD_MS",
                        Some("PMACS_FAKE_LSP_SEMANTIC_HOLD_MS"),
                    );
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "result": { "resultId": format!("hold-range-{full_count}"), "data": data }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // `rangeonly16`: strict bounds validation in UTF-16
                // units. A client that sent raw byte columns for
                // non-ASCII text overshoots the last line's UTF-16
                // length and is rejected — the fixture for the
                // outbound-position conversion.
                if mode == "rangeonly16"
                    && let Ok(sink) = std::env::var("PMACS_FAKE_RANGE_SINK")
                {
                    let _ = std::fs::write(&sink, format!("{params}"));
                }
                if mode == "rangeonly16"
                    && let Some(message) = utf16_range_error(&params, &open_docs)
                {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": { "code": -32602, "message": message }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5: same shape as /full, scoped to a range.
                // One token: line 1 col 0 len 3, variable.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": { "resultId": "rid-range", "data": [1, 0, 3, 2, 0] }
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/semanticTokens/full/delta", Some(idv)) => {
                // `fullonly`: a conforming full-only server rejects a
                // delta request outright — the client should never have
                // sent it (capabilities advertised `"full": true` with
                // no delta member). `semantichold` is full-only too.
                if mode == "fullonly" || mode == "semantichold" {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": {
                            "code": -32601,
                            "message": "semanticTokens/full/delta not supported"
                        }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5: a `SemanticTokensDelta` over the /full data
                // `[0,0,4,1,1, 0,5,3,2,0, 2,2,7,0,2]` — replace the
                // last 5-int group (idx 10..15) with [3,0,9,1,0], so
                // token 3 becomes line 3 col 0 len 9, function.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": {
                        "resultId": "rid-2",
                        "edits": [
                            { "start": 10, "deleteCount": 5, "data": [3, 0, 9, 1, 0] }
                        ]
                    }
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/inlayHint", Some(idv)) => {
                if mode == "inlaybounds"
                    && let Some(message) = inlay_range_error(&params, &open_docs)
                {
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": { "code": -32603, "message": message }
                    });
                    write_frame(&mut stdout, &resp);
                    continue;
                }
                // T M4.5: a type hint (string label, kind 1) and a
                // parameter hint (label *parts*, kind 2) so both
                // label shapes are exercised.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [
                        {
                            "position": { "line": 0, "character": 9 },
                            "label": ": i32",
                            "kind": 1,
                            "paddingLeft": false,
                            "paddingRight": false,
                            "tooltip": "inferred type"
                        },
                        {
                            "position": { "line": 1, "character": 4 },
                            "label": [ { "value": "count" }, { "value": ":" } ],
                            "kind": 2,
                            "paddingLeft": false,
                            "paddingRight": true
                        }
                    ]
                });
                write_frame(&mut stdout, &resp);
            }
            // T M4.5 symbols/highlight. documentSymbol returns the
            // *hierarchical* DocumentSymbol shape (exercises tree
            // flatten + depth + parent); workspace/symbol the flat
            // SymbolInformation shape (exercises location.uri);
            // documentHighlight a two-occurrence list.
            ("textDocument/documentSymbol", Some(idv)) => {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [{
                        "name": "Outer", "kind": 5,
                        "range": { "start": { "line": 1, "character": 0 }, "end": { "line": 9, "character": 0 } },
                        "selectionRange": { "start": { "line": 1, "character": 6 }, "end": { "line": 1, "character": 11 } },
                        "children": [{
                            "name": "inner", "kind": 6,
                            "range": { "start": { "line": 3, "character": 2 }, "end": { "line": 5, "character": 2 } },
                            "selectionRange": { "start": { "line": 3, "character": 7 }, "end": { "line": 3, "character": 12 } }
                        }]
                    }]
                });
                write_frame(&mut stdout, &resp);
            }
            ("workspace/symbol", Some(idv)) => {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [{
                        "name": "WsThing", "kind": 12,
                        "location": {
                            "uri": "file:///ws.rs",
                            "range": { "start": { "line": 7, "character": 3 }, "end": { "line": 7, "character": 10 } }
                        },
                        "containerName": "modw"
                    }]
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/documentHighlight", Some(idv)) => {
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": [
                        { "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 9 } }, "kind": 2 },
                        { "range": { "start": { "line": 6, "character": 0 }, "end": { "line": 6, "character": 5 } } }
                    ]
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/waitForDiagnostics", Some(idv)) => {
                // Arc 8 Stage 3b: Lean's `WaitForDiagnosticsParams` is
                // `{ uri, version }` (v4.9.0
                // `src/Lean/Data/Lsp/Extra.lean`). Validated here rather
                // than echoed, because the generic echo arm below
                // accepts anything — which is exactly how a client
                // sending only `uri` shipped looking correct. A client
                // that omits `version`, or sends a non-integer, gets an
                // InvalidParams error the way a real server would.
                let uri_ok = params
                    .get("uri")
                    .and_then(serde_json::Value::as_str)
                    .is_some();
                let version_ok = params
                    .get("version")
                    .and_then(serde_json::Value::as_i64)
                    .is_some();
                let resp = if uri_ok && version_ok {
                    serde_json::json!({
                        "jsonrpc": "2.0", "id": idv, "result": serde_json::Value::Null
                    })
                } else {
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "error": {
                            "code": -32602,
                            "message": "waitForDiagnostics requires { uri, version }"
                        }
                    })
                };
                write_frame(&mut stdout, &resp);
            }
            (_, Some(idv)) => {
                // Generic echo response.
                let resp = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": idv,
                    "result": { "echo": params, "method": method }
                });
                write_frame(&mut stdout, &resp);
            }
            ("textDocument/didSave", None) => {
                // E7c.1: record what the save carried, then run the
                // flycheck cycle rust-analyzer runs on a save --- a
                // `$/progress` begin and end on its flycheck token,
                // which E7b.1 renders as a suffix on `ready`.
                // `PMACS_FAKE_LSP_DROP_SAVES=n` drops the first n saves
                // after recording them: no cycle, no publish, as
                // rust-analyzer does with a save whose check trigger a
                // write cancelled (E7c.1's retry).
                didsave_seen += 1;
                let dropped = std::env::var("PMACS_FAKE_LSP_DROP_SAVES")
                    .ok()
                    .and_then(|n| n.parse::<u32>().ok())
                    .is_some_and(|n| didsave_seen <= n);
                if let Ok(sink) = std::env::var("PMACS_FAKE_LSP_SAVE_SINK") {
                    use std::io::Write as _;
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&sink)
                    {
                        // `changes_seen`: how many `didChange`s the
                        // fake had read when this save arrived, so a
                        // test can say a resent save came behind the
                        // change and not before it (E7c fix round 3).
                        let line = serde_json::json!({
                            "uri": params["textDocument"]["uri"],
                            "text": params.get("text").cloned().unwrap_or(serde_json::Value::Null),
                            "dropped": dropped,
                            "changes_seen": didchange_count,
                        });
                        let _ = writeln!(f, "{line}");
                    }
                }
                if mode.starts_with("didsave") && !dropped {
                    // A late first frame: nothing is read or written
                    // while the hold lasts, as a busy server's main
                    // loop answers nothing.
                    hold_for("PMACS_FAKE_LSP_SAVE_HOLD_MS", None);
                    let token = format!("rust-analyzer/flycheck/{didsave_count}");
                    didsave_count += 1;
                    for value in [
                        serde_json::json!({ "kind": "begin", "title": "cargo check" }),
                        serde_json::json!({ "kind": "end" }),
                    ] {
                        let notification = serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "$/progress",
                            "params": { "token": token, "value": value },
                        });
                        write_frame(&mut stdout, &notification);
                    }
                    // E7c.3: the check's diagnostics, computed for the
                    // saved text and published after the cycle, beside
                    // the server's own for the text it holds.
                    if let Some(saved) = params.get("text").and_then(|t| t.as_str()) {
                        check_diagnostics = marker_diagnostics(saved, "rustc", 1, "e7c: check");
                        let uri = params["textDocument"]["uri"].clone();
                        let mut all = check_diagnostics.clone();
                        all.extend(native_diagnostics.iter().cloned());
                        let notification = serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": { "uri": uri, "diagnostics": all },
                        });
                        write_frame(&mut stdout, &notification);
                    }
                }
            }
            ("pmacs/showMessage", None) => {
                // E7c.4: a `window/showMessage` echo, in every mode:
                // the client sends the notification's params and the
                // fake sends them back as the real thing.
                let notification = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "window/showMessage",
                    "params": params,
                });
                write_frame(&mut stdout, &notification);
            }
            ("pmacs/progress", None) => {
                // E7b.1: a progress echo, in every mode. The client
                // sends `pmacs/progress` with a `$/progress` payload
                // (`token`, `value`) and the fake sends it back as the
                // real notification, so a test drives any progress
                // cycle --- rust-analyzer's flycheck, its cache
                // priming, a numeric token --- through the client's
                // own drain, with the test choosing when each begin
                // and end arrives.
                let notification = serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "$/progress",
                    "params": params,
                });
                write_frame(&mut stdout, &notification);
            }
            _ => {}
        }
        if crashed_after_init {
            // Honour the test's request to die after the first
            // useful exchange.
            std::process::exit(7);
        }
        // E10v.2: `crashafteranswer` serves one request of the user's
        // work, then dies, every generation.
        if mode == "crashafteranswer" && had_id && method != "initialize" && method != "shutdown" {
            let _ = stdout.flush();
            std::process::exit(7);
        }
    }
}

/// Whether a `didOpen` or `didChange` carries `stopanswering`'s command,
/// the text `PMACS-STOP-ANSWERING`.
fn carries_stop_command(method: &str, params: &serde_json::Value) -> bool {
    carries_text(method, params, "PMACS-STOP-ANSWERING")
}

/// Whether a `didOpen`'s text or a `didChange`'s changes carry `command`.
fn carries_text(method: &str, params: &serde_json::Value, command: &str) -> bool {
    let has = |v: Option<&serde_json::Value>| {
        v.and_then(serde_json::Value::as_str)
            .is_some_and(|text| text.contains(command))
    };
    match method {
        "textDocument/didOpen" => has(params.get("textDocument").and_then(|d| d.get("text"))),
        "textDocument/didChange" => params
            .get("contentChanges")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|changes| changes.iter().any(|c| has(c.get("text")))),
        _ => false,
    }
}

fn read_frame<R: Read>(r: &mut R) -> io::Result<Option<Vec<u8>>> {
    // Read header byte-by-byte until \r\n\r\n, then read body.
    let mut header = Vec::new();
    let mut window = [0u8; 4];
    let mut filled = 0usize;
    loop {
        let mut byte = [0u8; 1];
        match r.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
        header.push(byte[0]);
        if filled < 4 {
            window[filled] = byte[0];
            filled += 1;
        } else {
            window.copy_within(1..4, 0);
            window[3] = byte[0];
        }
        if &window == b"\r\n\r\n" {
            break;
        }
    }
    let header_str =
        std::str::from_utf8(&header).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut content_length: Option<usize> = None;
    for line in header_str.split("\r\n") {
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse().ok();
        }
    }
    let n = content_length
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing Content-Length"))?;
    let mut body = vec![0u8; n];
    r.read_exact(&mut body)?;
    Ok(Some(body))
}

/// E7c.3: one diagnostic per `CHECKME` in `text`, covering the word,
/// positioned in `text` (UTF-16 columns, which are byte columns for
/// this ASCII marker), with the given `source`, `severity` and
/// `message` --- what a check or an analysis of that text would say.
fn marker_diagnostics(
    text: &str,
    source: &str,
    severity: u32,
    message: &str,
) -> Vec<serde_json::Value> {
    const MARKER: &str = "CHECKME";
    let mut out = Vec::new();
    for (line_no, line) in text.split('\n').enumerate() {
        let mut from = 0;
        while let Some(i) = line[from..].find(MARKER) {
            let col = from + i;
            out.push(serde_json::json!({
                "range": {
                    "start": { "line": line_no, "character": col },
                    "end": { "line": line_no, "character": col + MARKER.len() },
                },
                "severity": severity,
                "source": source,
                "message": message,
            }));
            from = col + MARKER.len();
        }
    }
    out
}

fn write_frame<W: Write>(w: &mut W, body: &serde_json::Value) {
    let bytes = serde_json::to_vec(body).expect("json serialize");
    let _ = write!(w, "Content-Length: {}\r\n\r\n", bytes.len());
    let _ = w.write_all(&bytes);
    let _ = w.flush();
}

/// Read the `applyeditplan` payload — a whole `WorkspaceEdit` object,
/// written by the test. Every failure is a message rather than a panic,
/// so it can reach the test through the sink instead of dying as an
/// unexplained transport EOF.
fn edit_plan() -> Result<serde_json::Value, String> {
    let path = std::env::var("PMACS_FAKE_LSP_EDIT_PLAN")
        .map_err(|_| "PMACS_FAKE_LSP_EDIT_PLAN is unset".to_owned())?;
    let raw = std::fs::read(&path).map_err(|e| format!("reading {path}: {e}"))?;
    serde_json::from_slice(&raw).map_err(|e| format!("parsing {path}: {e}"))
}

/// Publish one JSON record to `PMACS_FAKE_LSP_APPLYEDIT_SINK`.
///
/// Written to a sibling `.part` and renamed. A reader polling for the
/// file therefore never observes a partial record, so a test's wait
/// predicate cannot be weaker than its assertion — the `m4_5` config-sink
/// race in reverse.
fn write_sink(value: &serde_json::Value) {
    let Ok(path) = std::env::var("PMACS_FAKE_LSP_APPLYEDIT_SINK") else {
        return;
    };
    let part = format!("{path}.part");
    if std::fs::write(&part, serde_json::to_vec(value).unwrap_or_default()).is_ok() {
        let _ = std::fs::rename(&part, &path);
    }
}

fn write_garbage() {
    let mut stdout = io::stdout().lock();
    let _ = stdout.write_all(b"NotAValidLspFrame\r\nGarbageHeader\r\n\r\n{}");
    let _ = stdout.flush();
}

fn document_end_position(text: &str) -> (u64, u64) {
    let mut line = 0;
    let mut col = 0;
    for byte in text.bytes() {
        if byte == b'\n' {
            line += 1;
            col = 0;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// `rangeonly16` bounds validation: the request's end position must not
/// exceed the document end measured in UTF-16 code units (the
/// negotiated encoding). Byte-column overshoot on non-ASCII text is
/// exactly the client bug this catches.
fn utf16_range_error(
    params: &serde_json::Value,
    open_docs: &HashMap<String, String>,
) -> Option<String> {
    // Fail-CLOSED: a fixture that silently skips validation on an
    // unexpected state (missing uri / unrecorded doc) reads as a pass.
    let Some(uri) = params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(serde_json::Value::as_str)
    else {
        return Some("range request carried no textDocument.uri".into());
    };
    let Some(text) = open_docs.get(uri) else {
        return Some(format!("no didOpen text recorded for {uri}"));
    };
    let (mut line, mut col) = (0u64, 0u64);
    for ch in text.chars() {
        if ch == '\n' {
            line += 1;
            col = 0;
        } else {
            col += ch.len_utf16() as u64;
        }
    }
    let end = params.get("range")?.get("end")?;
    let end_line = end.get("line")?.as_u64()?;
    let end_col = end.get("character")?.as_u64()?;
    if end_line > line || (end_line == line && end_col > col) {
        Some(format!(
            "invalid utf-16 range end {end_line}:{end_col}; document ends at {line}:{col}"
        ))
    } else {
        None
    }
}

/// The byte offset in `text` of an LSP `Position`, its `character`
/// read in UTF-8 units when `utf8`, else UTF-16 (E6d.1's incremental
/// modes). `None` for a position past the document, so a range the
/// client got wrong fails the application rather than clamping into
/// a document that happens to look right.
fn range_offset(text: &str, position: &serde_json::Value, utf8: bool) -> Option<usize> {
    let line = usize::try_from(position.get("line")?.as_u64()?).ok()?;
    let character = usize::try_from(position.get("character")?.as_u64()?).ok()?;
    let mut line_start = 0usize;
    for _ in 0..line {
        line_start = text[line_start..].find('\n').map(|i| line_start + i + 1)?;
    }
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |i| line_start + i);
    let line_text = &text[line_start..line_end];
    if utf8 {
        (character <= line_text.len() && line_text.is_char_boundary(character))
            .then_some(line_start + character)
    } else {
        let mut units = 0usize;
        for (byte_idx, ch) in line_text.char_indices() {
            if units == character {
                return Some(line_start + byte_idx);
            }
            if units > character {
                return None;
            }
            units += ch.len_utf16();
        }
        (units == character).then_some(line_end)
    }
}

/// `posecho` validation for single-position requests. Unlike the
/// whole-document range fixture, this checks the requested line itself
/// so an overlarge byte column cannot hide behind a later line.
fn utf16_position_error(
    params: &serde_json::Value,
    open_docs: &HashMap<String, String>,
) -> Option<String> {
    let Some(uri) = params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(serde_json::Value::as_str)
    else {
        return Some("position request carried no textDocument.uri".into());
    };
    let Some(text) = open_docs.get(uri) else {
        return Some(format!("no didOpen text recorded for {uri}"));
    };
    let Some(position) = params.get("position") else {
        return Some("position request carried no position".into());
    };
    let Some(line) = position.get("line").and_then(serde_json::Value::as_u64) else {
        return Some("position request carried no numeric line".into());
    };
    let Some(col) = position
        .get("character")
        .and_then(serde_json::Value::as_u64)
    else {
        return Some("position request carried no numeric character".into());
    };
    let Ok(line_index) = usize::try_from(line) else {
        return Some(format!("invalid utf-16 position line {line}"));
    };
    let Some(line_text) = text.split('\n').nth(line_index) else {
        return Some(format!("invalid utf-16 position line {line}"));
    };
    let max_col = line_text.chars().map(char::len_utf16).sum::<usize>() as u64;
    if col > max_col {
        Some(format!(
            "invalid utf-16 position {line}:{col}; line ends at {line}:{max_col}"
        ))
    } else {
        None
    }
}

fn inlay_range_error(
    params: &serde_json::Value,
    open_docs: &HashMap<String, String>,
) -> Option<String> {
    let uri = params
        .get("textDocument")
        .and_then(|t| t.get("uri"))
        .and_then(serde_json::Value::as_str)?;
    let text = open_docs.get(uri)?;
    let (last_line, last_col) = document_end_position(text);
    let end = params.get("range")?.get("end")?;
    let line = end.get("line")?.as_u64()?;
    let col = end.get("character")?.as_u64()?;
    if line > last_line || (line == last_line && col > last_col) {
        Some(format!(
            "invalid inlay range end {line}:{col}; document ends at {last_line}:{last_col}"
        ))
    } else {
        None
    }
}

/// `semantichold`: every maximal run of ASCII word bytes
/// (`[A-Za-z0-9_]`) in `text` as one relative-encoded semantic token of
/// legend type 0 (`namespace`) with no modifiers, in document order;
/// with `lines`, only the runs on lines `start..=end`. Columns are
/// byte columns, which on this ASCII-only tokenizer equal UTF-16 units.
fn word_tokens(text: &str, lines: Option<(u32, u32)>) -> Vec<u32> {
    let mut data = Vec::new();
    let (mut prev_line, mut prev_col) = (0u32, 0u32);
    for (line_idx, line) in text.split('\n').enumerate() {
        let line_no = u32::try_from(line_idx).unwrap_or(u32::MAX);
        if let Some((start, end)) = lines
            && (line_no < start || line_no > end)
        {
            continue;
        }
        let bytes = line.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                continue;
            }
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let col = u32::try_from(start).unwrap_or(u32::MAX);
            let len = u32::try_from(i - start).unwrap_or(u32::MAX);
            let delta_line = line_no - prev_line;
            let delta_col = if delta_line == 0 { col - prev_col } else { col };
            data.extend_from_slice(&[delta_line, delta_col, len, 0, 0]);
            prev_line = line_no;
            prev_col = col;
        }
    }
    data
}

/// `semantichold`: sleep for the milliseconds named by `var`, or by
/// `fallback` when `var` is unset; no sleep when neither is.
fn hold_for(var: &str, fallback: Option<&str>) {
    let ms = std::env::var(var)
        .ok()
        .or_else(|| fallback.and_then(|f| std::env::var(f).ok()))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}
