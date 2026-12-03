# pmacs declared divergences

A frontend-only capability, or a deliberate difference between the two
frontends, ships with an entry here stating what diverges, why it was
accepted, and what removes it. An entry is removed when its condition is
met.

The register has no line cap, and that is the point of its being a file
of its own: it grows with every capability that ships ahead of parity
and shrinks as conditions are met, which is the opposite law from
`docs/invariants.md`, whose rules must stay short enough to be read
whole. Under one cap a growing register squeezes the rules.

- **Frontend color slots.** A frontend's overlay color is keyed by the
  connecting peer's Unix uid, so the same user reconnecting keeps its
  color. The daemon reads that uid with `SO_PEERCRED` (Linux and
  Android); elsewhere `peer_uid` returns `None` and the slot falls back
  to the `FrontendId`, stable within a connection and not across one. A
  token the frontend sent instead would let any peer claim another's
  identity on a socket the kernel alone authenticates, so the
  degradation was accepted. Removed when the daemon carries a session
  identity of its own; until then the acceptance asserts equality only
  where the credential exists, and prints both colors where it does not.
- **Recenter.** `C-l` (`window.recenter`) moves the daemon's window so
  that the caret's line is mid-view, and the grid, which paints that
  window, follows it. The GPU frontend owns its viewport and keeps the
  caret in view by its own rule; no message tells it to scroll, so
  `C-l` there changes nothing on screen. Read at E10a.4 (2026-11-22)
  through the headless probe: the view's first line was 14 before the
  key and after it, twice. A recenter the frontend made for itself would
  be a key it answers without the daemon, a dispatch shadow, and was not
  taken. Removed when the daemon can move a semantic frontend's view,
  which is E11's `WindowViewport`.
- **Popup scrolling.** The hover and signature popup (E8) carries the
  server's whole text up to the wire's bound on both frontends, and
  both show at most a fraction of the window and say how many lines a
  bound left out. The left button inside the popup is the popup's on
  both: a click or a drag there does nothing, so it neither moves the
  caret beneath nor closes the popup, and a right click reaches the
  text under it as it does anywhere. They differ on the wheel. Past
  what its box shows, the GPU frontend scrolls the popup under the
  wheel, a frontend-local view fact the daemon never learns; the grid
  swallows a wheel turn inside its popup, paints the rows that fit,
  and closes with a row counting the rest and naming `C-c H`, which
  opens the whole text in `*lsp-help*`, the persistent and searchable
  form on both. Accepted on the owner's ruling at E8's review 1
  (2026-10-05), which chose that the grid take the wheel over its
  popup rather than scroll it: the grid paints with the completion
  popup's painter, which windows its rows from the first and keeps no
  scroll offset, and `*lsp-help*` serves the reader the rest. The
  entry's first reason, "a grid popup has no pointer to scroll it
  with", was false: the TUI captures the mouse, and until E8's fix
  round 1 a wheel turn or a click inside the grid popup scrolled the
  window or moved the caret beneath it and closed the popup. Removed
  when the grid popup scrolls under the wheel, or the popup becomes a
  focusable panel on both.
- **Line wrap.** Under `ui.line-wrap = "wrap"` both frontends wrap at
  word boundaries (D35, reversing Q#LL5's character wrap for prose),
  and a word wider than the row breaks by glyph on both, so every
  character stays reachable. They do not break at the same places
  everywhere. The GPU frontend runs cosmic-text's `WordOrGlyph`, which
  breaks by Unicode line breaking (UAX #14); the grid breaks after a run
  of spaces, a tab, a hyphen, an en or em dash and a slash, and on
  either side of a double-width character (`text_view::walk_line`), with
  no UAX #14 dependency. On spaced Latin prose and code the two agree.
  They differ where UAX #14 has a rule the grid lacks: the grid breaks
  after a hyphen or slash before a digit (`-5`, `1/2`), never before an
  em dash, and before closing CJK punctuation that UAX #14 keeps with
  the character it follows. A space hanging past the edge draws its
  caret past the edge on the GPU and at the next row's first cell on the
  grid, where the line's end also owns a row of its own when it falls at
  or past the edge. Under `"truncate"`, text past the edge is reachable
  by moving the cursor in the grid frontend and not yet reachable in the
  GPU frontend. The break half is removed when the grid adopts UAX #14
  or the GPU adopts the grid's break set; the truncate half when
  horizontal reach of truncated text exists on the GPU.
- **Zoom chords, Ctrl+wheel and the macOS Cmd chords (D22).** `C-+`
  and `C-=` zoom in,
  `C--` out and `C-0` resets, as **global** bindings, so a grid frontend
  reaches them too and the terminal's own zoom chords are shadowed while
  pmacs runs. The keymap cannot express "GPU frontends only":
  `keymap_stack::Scope` is `Buffer | Mode | Global` and carries no
  frontend identity, and `FrontendEvent` has no command-invocation
  variant, so a GPU frontend cannot ask for a command by name either.
  The alternative was leaving the zoom commands reachable only through
  `M-x`, which is not a zoom control. What a grid frontend gets is
  therefore an answer instead of silence: the commands change the GPU
  font preference --- live for an attached GPU session, and at the next
  one otherwise --- and the status line names the GPU font and the new
  size, `zoom: GPU font 17.00 px (applies to GPU sessions)`, or `zoom:
  GPU font back to its default (applies to GPU sessions)` on a reset.
  The line does NOT distinguish "now" from "next session", which is a
  shortfall against what this entry asks and not a thing it delivers: no
  frontend-kind fact is reachable from Lua (`pmacs.frontend.id()`
  returns an id and nothing else), and adding an accessor was rejected
  as core surface E1 does not authorize. A grid user is therefore told
  which sessions the change applies to, never when it took effect.
  Two GPU-only islands ride the same entry. Ctrl+wheel in the GPU
  frontend sends the zoom chords, one per whole notch, and scrolls
  nothing; the grid frontend has no wheel modifier to give. On macOS
  the GPU frontend translates the six standard Cmd chords --- Cmd-C,
  -V, -X, -Z, -S and -A --- to their Ctrl equivalents before the
  keymap sees them, so they do whatever `C-c`, `C-v`, `C-x`, `C-z`,
  `C-s` and `C-a` do in pmacs (`C-c` and `C-x` are prefix keys, `C-v`
  is the OS paste), and every other Super chord stays withheld from the
  daemon; a terminal on macOS never sees Cmd at all, so the grid
  frontend cannot match it. `Q#Z3` (ship no bindings), `Q#GA8` (no
  frontend-only bindings) and `Q#S1-7` (Super chords withheld) are
  recorded as overruled for this entry's duration. Removed when
  capability-aware keymap resolution lands, at which point the zoom
  chords bind on GPU frontends only, the grid frontend keeps its
  terminal's zoom, and the Cmd table becomes a frontend-scoped binding
  the keymap can see and `describe-key` can name.
- **Vertical scrollbar (E3.1).** The GPU frontend paints a track and
  thumb in its right gutter, draggable, with a press on bare track
  paging one screenful toward it; the grid frontend has none, and
  gets none, because a terminal's scrollbar is the terminal
  emulator's and a second one painted in cells would compete with
  it. The two frontends therefore disagree about what a document
  taller than the window looks like: the GPU shows how far down it
  is and where, the grid says so only in the mode line's `Top` /
  `Bot` / percentage readout, which is the same fact at a coarser
  resolution rather than a missing one. Removed when the grid
  frontend gains a cell-drawn scroll indicator, or when the mode
  line's readout is ruled sufficient and this entry becomes a
  statement of intent rather than a shortfall.
- **Own-caret current-line wash (E3.3).** Under a set
  `ui.current-line` face the GPU frontend washes the line its own
  caret is on; the grid frontend does not, and neither does the
  daemon's semantic projection, which deliberately emits no
  `CurrentLine` decoration because deriving one would force a
  whole-buffer line table on every frame. So the face is honored by
  one frontend and inert in the other, and a user who sets it in
  `init.lua` sees it only in the GUI. The face was chosen over a
  `pmacs.config` setting precisely because it is the channel that
  exists: every config-derived GPU preference on the wire is its own
  typed variant and each took a wire phase, while a face is one more
  name in a `Vec<ThemeFace>` an existing variant already carries.
  Peer presence is unaffected and already washes other frontends'
  lines on both. **Absent means off, and it is absent in every bundled
  configuration**: the word `theme` occurs zero times under `builtin/`,
  so no shipped configuration defines `ui.current-line` or any other
  face, and a user reaches the wash only through `pmacs.theme.merge`
  with a name that appears in no user-facing document. (The only `ui.*`
  names under `builtin/` are config keys, command names, and one
  statusline segment naming `ui.modeline` as the face to render *in* —
  a reference, not a definition.) That is exactly the shape of the
  thirteen faces registered before this one, so it is not this row's
  defect; it is stated here because the audit's F12 complaint — the
  highlight is gone — stays true for a user who does not edit a theme,
  and a row being met is a different fact from a complaint being
  answered. Removed when the grid frontend paints the same wash from
  the same face, which needs no wire work — only a decoration the grid
  renderer synthesizes locally, as this one is.
- **Search-results preview (E4.4).** In `*search-results*`, `n` and
  `p` show the match under the cursor in the *other* document window
  --- split off the results when there is none --- and hand focus
  straight back to the results, Emacs's next-error-no-select. The
  daemon does this for both frontends identically; what differs is
  what each can show. The grid frontend paints every window in the
  layout, so the preview is visible beside the results. The GPU
  frontend paints one document window and the bottom panel (audit
  §3.1's blocker 9: `State.buffer` is single and the panel band is the
  only second region), so there the other window exists in the
  daemon's layout and is never drawn: `n` and `p` move the match under
  an invisible cursor, focus returns to the results, and the user sees
  the results alone until RET visits in place. It is the same
  invisibility `C-x 2` already has on the GPU (audit §6.1: "`C-x 2`
  already splits the GPU's view invisibly"), reached by a new route;
  nothing here makes it worse, and the preview asks for no chord the
  grid does not also have. Removed when E11 puts `WindowTree` and
  `WindowFacts` on the wire and the GPU paints more than one document
   window, at which point the preview is visible on both and this entry
   becomes a statement that the two frontends agree.
- **Parse containment by platform.** Every buffer's parse runs in a
  worker process (`syntax.isolation`, E7i, its one choice since 2.0.0),
  and what holds a worker depends on what the platform grants. A platform difference, not a
  frontend's, recorded here at the owner's direction because it changes
  what "contained" means. Time is the editor's everywhere:
  a parse past `syntax.parse-deadline-ms` is killed 100 ms after it. A
  crash ends only its worker everywhere. Memory is where they differ.
  On Linux each worker caps its own address space (`RLIMIT_AS`), so an
  allocation past `syntax.parse-memory-limit-mb` fails before the memory
  exists, and where the session's cgroup subtree is delegated (a systemd
  user session) a cgroup v2 `memory.max` holds every worker to
  `syntax.parse-memory-total-mb`, the kernel's OOM killer enforcing it:
  both preventive. macOS refuses `RLIMIT_AS` (`EINVAL`) and has no
  cgroups, so there each worker watches its own peak resident memory
  every millisecond while it parses and exits past its allowance, and
  the editor's watchdog sums the sizes the workers report every 10 ms
  and kills the largest past the total: both reactive, acting after the
  memory exists, by what a parse grows between two looks. A Linux
  session without a delegated subtree (CI's hosted runners: `mkdir`
  beside `/system.slice/hosted-compute-agent.service` is refused) gets
  the per-worker limit and the watchdog's total. Measured on #296's
  paragraph (E7i, 2026-10-03, `tests/e7i_parse_containment_acceptance.rs`
  printing each figure, the laptop and PR #309's run 37130407757): the
  watch stopped a worker 0.19 to 0.39 MB past a 64 MiB allowance on the
  laptop (the upper end E7i review 1's gate, 385,024 bytes), 0.07 to
  0.62 MB on CI's four Ubuntu legs and 0.52 to 1.33 MB on its two macOS
  legs; the watchdog held a 256 MiB total over three such workers at
  worst 7.1 MB over on the laptop, and over every total row of CI's legs,
  two a leg, 2.7 to 15.2 MB on Ubuntu and 7.9 to 41.4 MB on macOS (each
  range's lower end is a leg's smaller row, not its larger). #296 grows
  at about 1 GB/s, so the
  gap is that rate times the interval and the scheduling around it: small
  at these intervals, but a loaded machine or a starved watch thread
  widens it, where a limit has no gap at all.
  `PMACS_PARSE_UNIT_MEMORY=watch` and `PMACS_PARSE_UNIT_CGROUP=off` (test
  hooks, not settings) put a Linux machine on the reactive paths, so the
  gate witnesses them here. What would close it: a preventive limit on
  macOS, a per-process memory limit the kernel enforces (none is exposed
  to an unprivileged process there; a `posix_spawn` attribute or a
  sandbox profile that bounds memory would be one), or a worker
  allocator that counts its own bytes and refuses past the allowance,
  which tree-sitter's C allocator hooks would allow but which needs an
  `unsafe` call this codebase forbids; on Linux, a delegated cgroup in
  every session that runs the editor. Removed when macOS bounds a
  worker's memory before it exists.
- **Reconnect.** A `pmacs-gpu` window that loses its daemon's socket
  without a `Goodbye` keeps its document on screen, says so on the
  status band, drops the chrome of the session that is gone and every
  key until a session is back but `C-x C-c`, which closes the window,
  and reconnects on the backoff schedule the SSH attach uses
  (`pmacs_protocol::reconnect`, E9.2), presenting the token of its last
  session so the daemon starts the new socket on the view it retained
  (E9.1); after thirty failed attempts, about twelve minutes, it stops
  and the band says to close the window, and after three sessions in a
  row cut short before their token, the write bound's floor (E10r), it
  stops sooner and says that. An attempt succeeds only at the
  daemon's `SessionToken` on the new socket: until then nothing is sent
  on it and what the daemon writes is held. The daemon closes, with
  nothing written, a socket presenting the token of a session it still
  holds (its old socket not yet seen to close, or a copied token whose
  window lives), so the old socket's last input reaches the view first;
  a write to the old socket that fails stops the daemon writing to it
  and nothing else, so the session is held, its input dispatched to its
  view, until its EOF or two seconds (`WRITE_FAILURE_DRAIN`), and what
  it carries after those two seconds is lost (E9 fix round 4). The
  window counts the refused socket's close as a failed attempt, keeps
  its token, and says only that the daemon closed the connection before
  accepting the session, which is all it can see. A window closed by
  `C-x C-c` while lost is a loss to the daemon, which has no socket to
  hear its `Detach` on: the view stays retained for
  `session.view-retention-secs` and holds `daemon.idle-exit-secs`'s
  clock that long. The local grid attach (`pmacs --attach` on a socket)
  reconnects on the same schedule since E10r, with no `Goodbye` as what
  starts it, but never presents a token, since a grid session is minted
  none: it comes back on a fresh view and says so on its bottom row, and
  a daemon that is gone ends it, saying why. Over SSH the bridge exits 0
  when the daemon closes its socket, so what ends that route is a
  `Goodbye` or F12 and not the exit, and by what each failure costs the
  other frontends: a network that is down backs off with no limit,
  costing nothing; a session that worked and was lost reconnects, its
  one hold-up already paid; sessions in a row cut before their first
  frame, a link past the write bound's floor, cost the bound a try and
  stop at three. The bridge starts a daemon when it finds none, so a
  reconnect after a crash lands on a new daemon, which holds what
  autosave kept and nothing else. A `Hello` whose frontend number is not
  past the last is another daemon's for certain, and the notice says
  `[pmacs: new daemon; work not autosaved is gone; M-x recover-file]`.
  One past it says that only by `uptime_secs`, and cannot be told from a
  stalled link's: younger than the last daemon would be by now, or with
  that daemon's age inside the age's slack, it says
  `[pmacs reconnected: this may be a new daemon; C-x b shows what it holds]`.
  A pane too narrow for those reads `[new daemon; work not autosaved is
  gone]` or `[this may be a new daemon]`. The local route says the same
  if a new daemon answers there. A reconnect over SSH may be asked for a
  passphrase, since `ssh` runs with no `BatchMode`, so its wait for
  `Hello` lends the terminal, as a shell would give it, and reads no key:
  `C-c` is a signal there, which ends the route and `ssh` with it, status
  0; `F12` does nothing, its bytes going to whatever is reading the
  terminal, a prompt if there is one, and what nothing read goes with
  the wait. At 120 s `ssh` is killed and that is a failed attempt on the
  schedule, with no limit. The route stops after three new daemons in a
  row told for certain whose sessions each lived under 30 s on the
  client's clock, `autosave.interval-ms`'s default, saying so, naming the
  host and where the last one's stderr is: a daemon the bridge starts
  keeps it beside its socket, as the window's does, appended to under a
  line at each start saying when and by whom, so that one crash's words
  outlast the reconnect after it, and moved to `.stderr.1` past 1 MiB. The client does not
  know a remote socket's path, so it names the file under that host's
  `$XDG_RUNTIME_DIR`, or `/tmp/pmacs-<uid>` where that is unset, as the far
  side would resolve it, and the host with the user where the route was
  given one. Three sessions in a row closed before their first frame stop
  it too. On this route, where `ssh` exited 0, their sentence names the
  same file, if pmacs started the daemon, one that dies that young having
  likely left its reason there; where `ssh` exited otherwise no daemon was
  involved, and the sentence says how `ssh` ended and names no file. The
  local route starts no daemon, so its sentence names none, and a frame
  cut short says the bound. The protocol rides `ssh`'s stderr, so a frame's
  length past the cap is text from the far side: its words and how `ssh`
  ended are shown, control characters and bidirectional ones stripped, on a
  first attach and in a reconnect's countdown, measured there as a terminal
  draws them (U+FE0F not painted) and, past the pane, cut to their end,
  where the reason is, no punctuation in a path or a far side's text taken
  for a boundary, pmacs's own refusals losing their detail first (a mode
  and what it expects, or what to do), and an `ssh` that ends before
  a first frame leaves its last words in the sentence that stops it. A
  session of
  30 s or more starts the count again, and a `may be` neither counts nor
  starts it again, so a slow link cannot stop the route. A daemon stopped
  on purpose says `Goodbye`, which ends the route and starts nothing, but
  only a live TUI hears it. A TUI stopped past the bound, then `pmacs
  --daemon --stop`, then `fg`, finds its session lost with no `Goodbye`:
  over this route a new daemon starts and keeps running, and the notice
  says so; the local route finds no socket and ends. Accepted by the
  owner, 2026-11-06, since a missing socket does not prove a stop: by
  `logind`'s source, read and not run, a daemon the bridge started keeps
  its session's scope and so `$XDG_RUNTIME_DIR` alive while it lives, and
  at `KillUserProcesses=yes` that scope and the daemon go together, with
  no stop anyone asked for.
  A TUI's pump writes to neither route's transport itself: frames are
  encoded on it and written, in order, by one thread, so `F12` is read
  whatever the socket is doing, and what is typed at a daemon that has
  stopped answering is queued. A key, a paste or a click with no frame from
  the daemon read after it for 2 s makes the bottom row read `[pmacs: the
  daemon is not answering; F12 detaches]`, over a reconnect's notice, which
  comes back if it still stands when this goes at the next frame; a daemon
  busy past 2 s after a key reads the same. Past 16 MiB queued further input
  but a resize is dropped and it reads `[pmacs: the daemon is not answering;
  keys dropped; F12 detaches]` until the queue has drained; a pane too narrow
  for those reads `[not answering; F12 detaches]` or `[keys dropped; F12
  detaches]`. `F12`'s end
  closes the writer, kicks a write still blocked, and joins within the about
  5 s a deliberate end is held to.
  Removed when the token family reaches grid sessions, which is a wire
  question.
- **Restore, keyed by daemon and frontend kind (E10, D16).** A daemon
  keeps one desktop for each kind of window that attaches to it, under
  its own identity and the kind: `desktop::frontend_session_key`, the
  daemon's `session_key` (its `--socket NAME`, or else its working
  directory) with `.semantic` or `.grid` after it, in the state store's
  `desktop/`. It is written when a window of that kind detaches, by
  leaving or by losing its socket; for every attached window at
  shutdown, in attach order with the window that last gave input last;
  and by `desktop-save` in a window. The last written wins, and a window
  that leaves no file window clears its kind's. A GPU window that
  attaches naming no file, with no view retained for its token, opens on
  the semantic desktop (E10.2, `session.reopen-desktop`, on by default):
  a target wins over it, and a view retained for the window's token
  wins over both. The daemon's own `LOCAL` view is never a desktop, and
  the in-process editor's stays opt-in (`pmacs.session.desktop_mode`)
  under the bare key, which a kind's never meets. Two things diverge.
  The attached TUI's desktop (the grid kind) is written as the GPU's is
  and comes back with `desktop-restore` in the window, but not at the
  attach: `pmacs --daemon --stop` attaches a grid session of its own
  before it asks the daemon to stop, and nothing in an attach tells that
  session from a TUI, so a restore there would open files and run
  `buffer.after-load` (starting language servers) on the way to a stop;
  the stop's own session keeps no desktop. And a restored split comes
  back whole in the daemon while the GPU shows its focused window alone,
  as it shows any split until the window tree reaches the wire (E11).
  The key is a daemon identity plus a kind, not a project: two daemons
  under different names in one directory keep two desktops, and one
  daemon serving two projects keeps one. The workspace object
  (COHERENCE P2) re-cuts the key to the workspace when it lands (D16),
  and the grid kind reopens at the attach once a control session is told
  apart there; the entry goes when both have happened. Q#GA5's gate on
  the project sidebar is still in force: a sidebar root is a new root
  convention and waits on the workspace object, and only restore was
  released from that gate (D16).
- **The wheel over a terminal.** A press of any button in a terminal's
  content focuses its window on both frontends, and bare motion focuses
  it on neither (#556 brought the grid to the semantic routes' press).
  They differ on the wheel. A semantic frontend's wheel over its
  document terminal or a terminal panel focuses it, as every non-hover
  gesture there does (Q#BP16: the terminal router claims the PTY's
  controller on the wheel, and the panel was to activate where it
  claims). The grid scrolls a terminal under the wheel without focusing
  it, as it scrolls a document, so the next key goes where it went
  before the wheel; a key into a shell the user only scrolled to read is
  the surprise #556 removed, the other way round. The wheel still
  claims the PTY's controller in the grid, and the next tick releases
  it, as it releases any controller whose window is not the frontend's
  active one, so a terminal scrolled there keeps its size. Accepted at
  #556 (2026-12-03). Removed when the two agree, which is a
  ruling on one of them.
