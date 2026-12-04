-- builtin/runtime/lsp.lua --- T M4.12 default LSP integration.
--
-- Wires the LSP request/response surface into a usable editor UX:
--   * Declarative server config (`pmacs.lsp.config[language]`).
--   * Auto-attach + did_open / did_change / did_close on buffer events.
--   * `pmacs.lsp.go_to_definition` / `pmacs.lsp.format_buffer` /
--     `pmacs.lsp.hover_at_cursor` / `pmacs.lsp.signature_help_at_cursor`
--     / `pmacs.lsp.rename` / `pmacs.lsp.code_actions` /
--     `pmacs.lsp.inlay_hints` / `pmacs.lsp.semantic_tokens`, bound to
--     default chords below.
--
-- Scope: one server per language across all buffers; async-await
-- request/react (the editor never blocks). Landed: cross-file
-- go-to-definition (L1), multi-file rename / WorkspaceEdit applier
-- (L2) with `textDocument/prepareRename` gating when the server
-- supports it, code actions + `workspace/executeCommand` + server→client
-- `workspace/applyEdit` (L3), ordered resource-op edits
-- (create/rename/delete file) with buffer-registry reconciliation
-- (L4), inlay hints, and semantic tokens (each data + modeline;
-- wiring them into rendering is a separate rendering milestone),
-- incl. the server→client `workspace/inlayHint/refresh` and
-- `workspace/semanticTokens/refresh` requests, and dynamic
-- `workspace/didChangeWatchedFiles` registration backed by a
-- polling snapshot-diff watcher.

pmacs.lsp = pmacs.lsp or {}
-- Per-language server config. Each entry:
--   command       (string)  required — server binary
--   args          (list)    argv after command
--   env           (table)   extra environment
--   init_options  (table|function) `initializationOptions`; a
--                           `function(root) -> table` is called at
--                           spawn with the resolved project root (or
--                           nil), so one init.lua can configure each
--                           project differently (E7c.2)
--   settings      (table)   answered to `workspace/configuration`
--   check_sources (list)    diagnostic `source` values the server
--                           computes from the file on disk rather than
--                           from the text it holds (rust-analyzer's
--                           `rustc` and `clippy`, its check on a save);
--                           they are placed against the text last
--                           saved or opened and carried to the current
--                           text from there (E7c.3)
--   save_retry    (bool)    send `didSave` again behind a `didChange`
--                           that goes out while the save's check has
--                           not begun, up to three times: rust-analyzer
--                           drops the check a save asks for when a
--                           `didChange` reaches it while it is still
--                           deciding what to check, and never retries;
--                           the flycheck token's `$/progress` begin
--                           stands the watch down (E7c.1)
--   root  (string|function) optional explicit project root; overrides
--                           the `pmacs.project.detect` marker walk used
--                           to set `rootUri`/`cwd`. A `function(path) ->
--                           string|nil` is resolved per file and
--                           memoized per directory; returning nil
--                           declines and falls through to the marker
--                           walk (see project_root_for)
pmacs.lsp.config = pmacs.lsp.config or {}

-- Default rust-analyzer config. Users replace any field from init.lua
-- before any rust file opens.
--
-- The check rust-analyzer runs on every save (E7c.1 sends the save):
-- `cargo check` over the workspace with its default features, which is
-- what `cargo check` itself does and rust-analyzer's own default. Not
-- `cargo.allFeatures`, which the config shipped until E7c.2: a
-- workspace whose features exclude each other --- this one's Lua
-- bindings --- cannot be built with all of them on, so every check of
-- pmacs itself failed before it checked anything (#281). `checkOnSave`
-- is a boolean and the command lives under `check` since 2023; the
-- older `checkOnSave = { command }` shape is refused on every start.
--
-- A project that wants something else --- clippy, a feature set, one
-- target --- replaces the field from init.lua, or gives `init_options`
-- as a `function(root)` returning the table for that project root:
--
--   pmacs.lsp.config.rust.init_options = function(root)
--     local opts = { checkOnSave = true, check = { command = "check" },
--                    procMacro = { enable = true } }
--     if root and root:match("/pmacs$") then
--       opts.check.command = "clippy"
--       opts.cargo = { features = { "luajit", "crdt" } }
--     end
--     return opts
--   end
pmacs.lsp.config.rust = pmacs.lsp.config.rust or {
  command = "rust-analyzer",
  args = {},
  init_options = {
    checkOnSave = true,
    check = { command = "check" },
    procMacro = { enable = true },
  },
  -- The check's diagnostics describe the file on disk, not the text
  -- rust-analyzer holds (E7c.3).
  check_sources = { "rustc", "clippy" },
  -- A keystroke's `didChange` reaching rust-analyzer while it is
  -- still scheduling the check a save asked for cancels that
  -- schedule, and it is dropped without a retry; the save is sent
  -- again behind the `didChange` that goes out while no flycheck has
  -- begun on it (E7c.1).
  save_retry = true,
}

-- Default Python config: basedpyright (an MIT fork of pyright that
-- re-enables inlay hints / semantic tokens in the open-source server,
-- which upstream pyright withholds for Pylance). `--stdio` is the
-- LSP transport. `settings` is answered to basedpyright's
-- `workspace/configuration` pull (pmacs now advertises that
-- capability) — `basic` keeps the diagnostics gutter from being
-- flooded by the fork's stricter defaults. A project's
-- `pyrightconfig.json` / `[tool.pyright]` still wins where present.
-- Users override any field from init.lua before a .py opens;
-- swapping to upstream pyright is just `command = "pyright-langserver"`.
pmacs.lsp.config.python = pmacs.lsp.config.python or {
  command = "basedpyright-langserver",
  args = { "--stdio" },
  settings = {
    python = { analysis = { typeCheckingMode = "basic" } },
    basedpyright = { analysis = { typeCheckingMode = "basic" } },
  },
}

-- C / C++ via clangd. One clangd binary serves both; `config.c` and
-- `config.cpp` are separate entries only so the `language_id` sent in
-- `didOpen` is accurate (clangd respects it). clangd takes its
-- project model from `compile_commands.json` / `compile_flags.txt`
-- at the project root, not `workspace/configuration`, so no
-- `settings` here; `--background-index` enables cross-file features.
-- Users override from init.lua before a C/C++ file opens.
pmacs.lsp.config.c = pmacs.lsp.config.c or {
  command = "clangd",
  args = { "--background-index" },
}
pmacs.lsp.config.cpp = pmacs.lsp.config.cpp or {
  command = "clangd",
  args = { "--background-index" },
}

-- CUDA (`.cu`/`.cuh`) via clangd — the same binary serves it; `config.cuda`
-- is a separate entry so the `language_id` sent in `didOpen` is `cuda`.
-- clangd, however, picks the compiler *language* from the file extension,
-- NOT that `language_id`: it recognizes `.cu` (→ `-x cuda`) but not `.cuh`,
-- so a standalone header with no compile command otherwise fails to build
-- an AST (`fe_expected_compiler_job`). `initializationOptions.fallbackFlags
-- = { "-xcuda" }` supplies `-x cuda` for any file this server opens that
-- lacks a `compile_commands.json` entry, which fixes `.cuh` (and bare `.cu`)
-- headers; a real compile command still wins where present. This server
-- only ever serves `.cu`/`.cuh`, so the fallback can't mis-flag C/C++.
-- Like C/C++, clangd takes the project model from `compile_commands.json`
-- / `compile_flags.txt`, so no `settings` here. For real analysis clangd
-- must also locate a CUDA toolkit: it probes common install roots (e.g.
-- `/usr/local/cuda`), and a project can pin `--cuda-path=` / the GPU arch
-- through its compile flags; absent those, navigation and hover still work
-- but diagnostics may be noisy. Users override from init.lua before a CUDA
-- file opens.
pmacs.lsp.config.cuda = pmacs.lsp.config.cuda or {
  command = "clangd",
  args = { "--background-index" },
  init_options = { fallbackFlags = { "-xcuda" } },
}

-- Go via gopls. `gopls` with no args serves LSP over stdio. gopls
-- pulls its configuration via `workspace/configuration` (now
-- answered, #13) under the `gopls` section; an empty section means
-- "use defaults" — present, not null, which gopls prefers. Users
-- populate it (e.g. staticcheck, analyses) from init.lua.
pmacs.lsp.config.go = pmacs.lsp.config.go or {
  command = "gopls",
  args = {},
  settings = { gopls = {} },
}

-- TypeScript / JavaScript via typescript-language-server (the
-- tsserver wrapper). One binary serves the whole family; like
-- `c`/`cpp` these are separate config entries purely so the
-- `language_id` sent in `didOpen` is accurate — tsserver keys
-- diagnostics and some code actions off it (typescript /
-- typescriptreact / javascript / javascriptreact). `--stdio` is the
-- LSP transport. The project model comes from `tsconfig.json` /
-- `jsconfig.json` (no `workspace/configuration` pull). Users
-- override from init.lua before a TS/JS file opens; swapping to
-- `vtsls` is just `command = "vtsls"`.
for _, lid in ipairs({ "typescript", "typescriptreact", "javascript", "javascriptreact" }) do
  pmacs.lsp.config[lid] = pmacs.lsp.config[lid] or {
    command = "typescript-language-server",
    args = { "--stdio" },
  }
end

-- Lua via lua-language-server (sumneko). Speaks LSP over stdio with
-- no transport flag. It pulls configuration via
-- `workspace/configuration` under the `Lua` section; an empty table
-- is "use defaults" — present, not null (same rationale as gopls).
-- `.lua` is tree-sitter-grammar-backed, so `pmacs.parse` already
-- resolves the `lua` language and this is the config that attaches.
-- Users populate `settings.Lua` (runtime.version, workspace.library,
-- diagnostics.globals = { "pmacs" }, …) from init.lua.
pmacs.lsp.config.lua = pmacs.lsp.config.lua or {
  command = "lua-language-server",
  args = {},
  settings = { Lua = {} },
}

-- Bash / shell via bash-language-server. `start` is its
-- LSP-over-stdio subcommand. No project config; it shells out to
-- `shellcheck` (diagnostics) and `shfmt` (formatting) when those are
-- on PATH. Users override from init.lua before a shell file opens.
pmacs.lsp.config.bash = pmacs.lsp.config.bash or {
  command = "bash-language-server",
  args = { "start" },
}

-- Dockerfile via docker-langserver (dockerfile-language-server-nodejs).
-- `--stdio` is the LSP transport. No project config. The `dockerfile`
-- language id is set from the bundled grammar / filename map, so a file
-- named `Dockerfile` (no extension) attaches. Users override from
-- init.lua before a Dockerfile opens. Make has no language server, so
-- there is deliberately no `config.make`.
pmacs.lsp.config.dockerfile = pmacs.lsp.config.dockerfile or {
  command = "docker-langserver",
  args = { "--stdio" },
}

-- CMake via cmake-language-server (the Python server). It speaks LSP over
-- stdio with no transport flag. Unlike gopls/taplo it does NOT pull a
-- `workspace/configuration` section: it reads `buildDirectory` from the
-- `initialize` request's `initializationOptions`, and drives its project
-- model off CMake's File API under `<buildDirectory>/.cmake/api/` (not
-- `compile_commands.json`). So the config is an `init_options`, defaulting
-- to the conventional out-of-source `build/`; users override
-- `init_options.buildDirectory` from init.lua.
pmacs.lsp.config.cmake = pmacs.lsp.config.cmake or {
  command = "cmake-language-server",
  args = {},
  init_options = { buildDirectory = "build" },
}

-- TOML via taplo. `taplo lsp stdio` serves LSP over stdio. taplo
-- pulls configuration via `workspace/configuration` under the
-- `taplo` section (empty ⇒ defaults, present not null); a project
-- `.taplo.toml` still wins. Users populate it from init.lua.
pmacs.lsp.config.toml = pmacs.lsp.config.toml or {
  command = "taplo",
  args = { "lsp", "stdio" },
  settings = { taplo = {} },
}

-- Zig via zls. `zls` with no args serves LSP over stdio; it reads
-- `zls.json` / `build.zig` for the project model (no
-- `workspace/configuration` pull). Users override from init.lua
-- before a `.zig` / `.zon` file opens.
pmacs.lsp.config.zig = pmacs.lsp.config.zig or {
  command = "zls",
  args = {},
}

-- JSON via the VS Code JSON server, binary `vscode-json-language-server`.
-- It is a PUSH-model server: it reads config from
-- `workspace/didChangeConfiguration` (the daemon now sends one after
-- `initialized`) and does NOT issue `workspace/configuration` pulls, so
-- without that push these settings would be inert. `json.validate.enable`
-- is set explicitly true — the server treats a MISSING value as false, so
-- an empty `json = {}` would silently disable validation. Schema
-- retrieval performs NETWORK ACCESS for remote `$schema` URLs (left
-- enabled; `handledSchemaProtocols = {"file"}` would disable it but break
-- remote schemas without a `vscode/content` impl). Note: the server does
-- NOT auto-associate `package.json`/`tsconfig.json` — it starts with empty
-- contributions; explicit `$schema` refs or configured `json.schemas` /
-- a `json/schemaAssociations` push (not implemented) are required.
-- Provider: pin `@t1ckbase/vscode-langservers-extracted@2.0.2`
-- (`npm install -g @t1ckbase/vscode-langservers-extracted@2.0.2`).
-- Its published payload bundles the JSON server from VS Code 1.129.0,
-- preserves this command name, and was live-smoked through initialize →
-- config push → invalid-JSON diagnostic → shutdown. The older unscoped
-- package is stale and the current `@zed-industries` payload has a broken
-- JSON launcher; neither is the recommended provider.
-- `provideFormatter` (#558): without it the server answers
-- `textDocument/formatting` but advertises `documentFormattingProvider:
-- false`, offering its formatter only by a registration this client
-- does not declare, and pmacs asks only a server that says it formats.
pmacs.lsp.config.json = pmacs.lsp.config.json or {
  command = "vscode-json-language-server",
  args = { "--stdio" },
  init_options = { provideFormatter = true },
  settings = {
    json = { validate = { enable = true } },
    http = {},
  },
}

-- YAML via Red Hat `yaml-language-server`. On
-- `workspace/didChangeConfiguration` (now pushed after `initialized`) it
-- reads the `yaml`, `http`, `[yaml]`, `editor`, and `files` sections — all
-- ship present-not-null (empty ⇒ server defaults). SchemaStore / remote
-- schema retrieval performs NETWORK ACCESS by default. The standalone
-- server does not upload telemetry itself — it emits `telemetry/event`
-- notifications to its client, and pmacs has no telemetry uploader, so a
-- `redhat.telemetry` setting would be inert and is not shipped. Sections
-- live-observed with Red Hat `yaml-language-server@1.24.0`: its initial
-- pull requests exactly those five sections, and opening a YAML document
-- requests a second scoped `[yaml]` section. The standalone smoke reached
-- a real syntax diagnostic and clean shutdown. The PATH-gated pmacs
-- acceptance also proves auto-attach, initialization, config pulls, a
-- syntax diagnostic, and continued server liveness with both catalogs
-- disabled for network-free determinism.
pmacs.lsp.config.yaml = pmacs.lsp.config.yaml or {
  command = "yaml-language-server",
  args = { "--stdio" },
  settings = {
    -- #558: `format.enable` is what `yaml-language-server` 1.15.0
    -- needs to register its formatter (see `formatting_registrations`);
    -- 1.24.0 formats with or without it.
    yaml = { format = { enable = true } },
    http = {},
    ["[yaml]"] = {},
    editor = {},
    files = {},
  },
}

-- LaTeX via `texlab`. Framing:
-- `docs/archive/framings/lsp-language-coverage-framing.md` §3 (the root) and Q#LX1 (no
-- settings).
--
-- **No `pmacs.lsp.filetypes` entries ship for `.tex`/`.latex`/`.sty`/
-- `.cls`, deliberately.** The bundled grammar already declares exactly
-- those extensions (`src/syntax.rs`, `name: "latex"`), and grammar
-- extension detection sits AHEAD of this map in
-- `detect_buffer_language` (`syntax.lua`) — modeline → grammar
-- extension → LSP filetype map → filename → shebang. So a `.tex` buffer
-- already resolves to `latex` and a map entry would be dead weight that
-- a later reader could mistake for the thing that made attach work.
--
-- **No `settings` / `init_options` (Q#LX1).** texlab pulls its config
-- through `workspace/configuration` under a `texlab` section, which
-- pmacs answers; an absent section takes texlab's defaults. The two
-- candidates — build-on-save and forward-search — are both opinionated,
-- and forward-search additionally needs a configured viewer, so any
-- default would be wrong for most machines. Users override through the
-- same `init.lua` seam as every other entry here.
--
-- Q#LX2 — the root, and why it cannot be `pmacs.project.detect`.
--
-- **`.git` is deliberately NOT a marker.** texlab wants the *document*
-- root, not the repository root: a thesis inside a monorepo would
-- otherwise hand texlab the monorepo. This is the one entry where
-- copying the other fourteen's instinct is actively wrong — which is
-- also why this resolver must never return nil for a markerless file.
-- `project_root_for` falls through to `pmacs.project.detect` on a nil,
-- and that walk *does* include `.git`; returning the file's own
-- directory is what keeps the repository root out.
--
-- The marker set is texlab's own, established by observation against
-- texlab 5.25.1 rather than assumed — `crates/distro/src/language.rs`
-- at that tag maps `.texlabroot`/`texlabroot` → `Root`,
-- `Tectonic.toml` → `Tectonic`, `.latexmkrc`/`latexmkrc` → `Latexmkrc`,
-- and `ProjectRoot::walk_and_find` (`crates/base-db/src/deps/root.rs`)
-- tests all three per ancestor directory, innermost wins. Matching that
-- set means pmacs hands texlab the directory texlab would itself pick.
--
-- **texlab cannot pick it alone, which is what makes this resolver
-- load-bearing.** `walk_and_find` only sees markers belonging to
-- documents already in the workspace, and the workspace is built from
-- the folders the CLIENT supplies. Live LSP sessions confirmed it: with
-- `rootUri` at a `chapters/` subdirectory, no marker above it —
-- `.texlabroot` included — widened texlab's view, and its dependency
-- graph never reached the parent document; with `rootUri` at the marker
-- directory the parent resolved, marker or not. texlab honours the root
-- it is given and never corrects a too-narrow one, so whatever this
-- function returns *is* the project scope.
--
-- Intra-directory precedence is unobservable here on purpose: the walk
-- returns a DIRECTORY, so two markers side by side yield the same
-- answer in either order. Only the innermost-ancestor rule matters.
--
-- Scanning for `\documentclass` — the semantically correct notion of a
-- root document — is deliberately not done: it is a directory scan per
-- resolve with its own caching and invalidation questions. If the
-- marker walk proves insufficient in use, that is the next increment,
-- with evidence.
local LATEX_ROOT_MARKERS = {
  ".texlabroot", "texlabroot",
  "Tectonic.toml",
  ".latexmkrc", "latexmkrc",
}

-- Synchronous existence test. `pmacs.fs.stat` is unusable here: it
-- returns an awaitable handle, and this runs inside `ensure_server` <-
-- `attach_buffer` <- the `buffer.after-load` hook, where there is no
-- coroutine to await on. `io.open` is the only synchronous check, and
-- it is wrong in both directions on its own — it SUCCEEDS on a
-- directory, and requiring a non-nil read would reject an empty
-- `.texlabroot`, which is the normal way that marker is written. The
-- discriminator is `read`'s second return, exactly as `lean.lua`
-- establishes it: content -> no error; empty file -> nil, no error;
-- directory -> nil, "Is a directory"; missing -> `io.open` nil.
local function latex_marker_in(dir)
  -- Joining, not testing: `/` is the one directory that already ends in
  -- a separator, and `dir .. "/" .. name` would give `//name` — the
  -- exactly-two-leading-slashes spelling POSIX leaves implementation-
  -- defined. `/` became reachable here once the walk stopped treating
  -- the filesystem root as off-limits, so the join has to say so.
  local base = (dir == "/") and "" or dir
  for _, name in ipairs(LATEX_ROOT_MARKERS) do
    local f = io.open(base .. "/" .. name, "r")
    if f then
      local _, err = f:read(1)
      f:close()
      if err == nil then return true end
    end
  end
  return false
end

-- `/` is a directory like any other. The pattern below yields the EMPTY
-- string for a top-level directory (`/tmp` -> ``), and treating that as
-- "no parent" would make the filesystem root the one directory this walk
-- can never examine — the same root-is-special bug the boundary test
-- below had, from the other end. `/` itself matches nothing (no
-- non-separator component to strip), so the walk still terminates there.
-- This matches `walk_for_marker`'s use of `Path::ancestors`
-- (`src/project.rs`), which likewise ends at `/` inclusive.
local function latex_parent_of(dir)
  local up = dir:match("^(.*)/[^/]+$")
  if up == nil or up == dir then return nil end
  if up == "" then return "/" end
  return up
end

-- The walk stops at `pmacs.project.search_boundary()`. Not politeness:
-- `detect_project_within` (`src/project.rs`) exists so a stray marker
-- above a temp fixture cannot leak into detection, and a Lua walk that
-- ignored the boundary would break that contract — and make this
-- resolver's own acceptance fixtures non-hermetic against any
-- `latexmkrc` sitting above the test's tempdir (R8's shape exactly).
--
-- Containment is a question about PATH COMPONENTS, so it is answered by
-- comparing components. The previous string-prefix form
-- (`dir:sub(1, #boundary + 1) == boundary .. "/"`) silently disabled the
-- entire walk for a `/` boundary: the needle became `"//"`, which no
-- canonical path begins with, so every ancestor was judged out of
-- bounds, no marker was ever examined, and each chapter of a thesis got
-- its own server. Segment comparison makes the root boundary a boundary
-- with zero segments — containing everything, by construction rather
-- than by a special case — and absorbs a trailing separator for free.
--
-- Both arguments are canonical absolute paths (`latex_root_for`
-- canonicalizes `dir`; `set_search_boundary` canonicalizes the boundary
-- at set time), so a leading-separator mismatch cannot arise.
local function latex_path_segments(path)
  local segs = {}
  for seg in path:gmatch("[^/]+") do
    segs[#segs + 1] = seg
  end
  return segs
end

local function latex_within_boundary(dir, boundary)
  if not boundary then return true end
  local want = latex_path_segments(boundary)
  local have = latex_path_segments(dir)
  if #have < #want then return false end
  for i = 1, #want do
    if have[i] ~= want[i] then return false end
  end
  return true
end

-- E8d.5: the root walk's two helpers, exported for the resolvers that
-- load after this chunk (`lean.lua`). One walk, fixed here for the
-- filesystem root in both of its halves, rather than a copy per
-- resolver: lean's copy still returned nil for a top-level directory's
-- parent and compared string prefixes, so a `/` boundary silenced its
-- walk entirely.
pmacs.lsp.parent_of = latex_parent_of
pmacs.lsp.within_boundary = latex_within_boundary

-- Returns the INNERMOST ancestor holding a texlab root marker, or the
-- file's own directory when there is none.
--
-- **The result is canonical, and must be.** A configured root reaches
-- `file_uri_for` verbatim and that URI is the server-affinity key
-- (#161); one document tree opened through a symlink and through its
-- real path would otherwise spawn two texlab processes. Canonicalizing
-- once up front suffices — every ancestor of a canonical path is itself
-- canonical, because the walk only strips trailing components.
--
-- Declines (nil) only when there is no directory to vouch for: a
-- pathless buffer, or a canonicalize failure on a deleted file or
-- broken symlink.
local function latex_root_for(path)
  if type(path) ~= "string" then return nil end
  local dir = path:match("^(.*)/[^/]*$")
  if not dir then return nil end
  -- Same root-is-special trap as `latex_parent_of`: `/paper.tex` slices
  -- to an EMPTY directory, which canonicalizes to nothing and would make
  -- the resolver DECLINE — and a decline is the one path that reaches
  -- `pmacs.project.detect`, whose walk includes `.git`.
  if dir == "" then dir = "/" end
  dir = pmacs.fs.canonicalize(dir)
  if not dir then return nil end
  local boundary
  local ok, b = pcall(pmacs.project.search_boundary)
  if ok then boundary = b end
  -- The boundary is canonicalized at set time (`set_search_boundary`),
  -- so comparing it against a canonical `dir` is apples to apples.
  local cur = dir
  while cur and latex_within_boundary(cur, boundary) do
    if latex_marker_in(cur) then return cur end
    cur = latex_parent_of(cur)
  end
  return dir
end

pmacs.lsp.config.latex = pmacs.lsp.config.latex or {
  command = "texlab",
  args = {},
  root = latex_root_for,
}

-- Haskell via haskell-language-server, started through its wrapper
-- (aside E7e). `--lsp` is the stdio transport; without it the wrapper
-- type-checks the files it is given and exits. It sits here rather than
-- beside `lua` because its root walk reuses the two path helpers above.
--
-- What HLS needs to be useful is a component, and it takes it from the
-- root it is started in, not from the file: rooted where a `.cabal` file
-- or `cabal.project` is, it asks `cabal` (or `stack`) for the flags and
-- knows the package's dependencies; rooted anywhere else it falls back
-- to bare `ghc`. With `cabal init`'s layout (the module in `app/`, no
-- `.git`) the marker walk would hand it `app/`, and it did exactly that
-- fallback. So the root is the innermost ancestor holding `hie.yaml`,
-- `cabal.project`, `stack.yaml`, `package.yaml` or a `.cabal` file named
-- after its directory (a listing is not available synchronously here,
-- so `foo/bar.cabal` is not seen; a `.git` beside it still is, by the
-- marker walk this falls through to).
--
-- Outside a project it still attaches and the modeline reads
-- `LSP:ready`, but bare `ghc` knows only what ships with GHC: a
-- one-module file importing `base` or `containers` type-checks, and an
-- import of anything from Hackage is `Could not find module`. That is
-- the fix a `.cabal` file (or `cabal init`) makes, not a pmacs fault.
--
-- The server must also be built against the GHC the project compiles
-- with. When it is not, it attaches, the modeline reads `LSP:ready`, and
-- the one diagnostic is an error on the file's first line, `ghcide
-- compiled against GHC <x> but currently using <y>`; the fix is a
-- matching server, or a `with-compiler:` line in `cabal.project` naming
-- a GHC it was built against. No `settings`. Users override from
-- init.lua before a `.hs` file opens.
local HASKELL_ROOT_MARKERS = { "hie.yaml", "cabal.project", "stack.yaml", "package.yaml" }

-- The same existence test as `latex_marker_in`: a directory opens but
-- reads an error, an empty file reads nil with none.
local function haskell_file_in(base, name)
  local f = io.open(base .. "/" .. name, "r")
  if not f then return false end
  local _, err = f:read(1)
  f:close()
  return err == nil
end

local function haskell_marker_in(dir)
  local base = (dir == "/") and "" or dir
  for _, name in ipairs(HASKELL_ROOT_MARKERS) do
    if haskell_file_in(base, name) then return true end
  end
  local own = dir:match("([^/]+)$")
  return own ~= nil and haskell_file_in(base, own .. ".cabal")
end

-- Innermost marked ancestor, canonical (#161's affinity key), inside the
-- search boundary; nil to fall through to the marker walk.
local function haskell_root_for(path)
  if type(path) ~= "string" then return nil end
  local dir = path:match("^(.*)/[^/]*$")
  if not dir then return nil end
  if dir == "" then dir = "/" end
  dir = pmacs.fs.canonicalize(dir)
  if not dir then return nil end
  local boundary
  local ok, b = pcall(pmacs.project.search_boundary)
  if ok then boundary = b end
  local cur = dir
  while cur and latex_within_boundary(cur, boundary) do
    if haskell_marker_in(cur) then return cur end
    cur = latex_parent_of(cur)
  end
  return nil
end

pmacs.lsp.config.haskell = pmacs.lsp.config.haskell or {
  command = "haskell-language-server-wrapper",
  args = { "--lsp" },
  root = haskell_root_for,
}

-- LSP-side extension → language map, deliberately independent of the
-- tree-sitter detection in `pmacs.parse`. Consulted only when
-- `pmacs.parse.language_for_path` finds nothing (an extension with a
-- server but no bundled grammar), so grammar-backed languages keep their
-- existing detection. It keeps a language id stable when a grammar is
-- dropped, as E7g dropped four (the JavaScript family still has none),
-- and is the seam for user-added mappings. Extensible from init.lua:
-- `pmacs.lsp.filetypes.foo = "bar"`.
pmacs.lsp.filetypes = pmacs.lsp.filetypes or {}
pmacs.lsp.filetypes.py = pmacs.lsp.filetypes.py or "python"
pmacs.lsp.filetypes.pyi = pmacs.lsp.filetypes.pyi or "python"
-- C. `.h` is ambiguous C/C++; default it to C (clangd copes either
-- way, and users can remap `pmacs.lsp.filetypes.h = "cpp"`).
pmacs.lsp.filetypes.c = pmacs.lsp.filetypes.c or "c"
pmacs.lsp.filetypes.h = pmacs.lsp.filetypes.h or "c"
-- C++.
for _, ext in ipairs({ "cpp", "cc", "cxx", "hpp", "hh", "hxx", "ipp", "inl", "cppm" }) do
  pmacs.lsp.filetypes[ext] = pmacs.lsp.filetypes[ext] or "cpp"
end
-- CUDA. pmacs bundles a CUDA grammar, so `language_for_path` already
-- resolves `.cu`/`.cuh` to `cuda` and this map is never consulted for
-- them in practice; the entries are the LSP-only fallback that keeps
-- the language id stable if that grammar is ever dropped (same role as
-- the `lua` entry below).
pmacs.lsp.filetypes.cu = pmacs.lsp.filetypes.cu or "cuda"
pmacs.lsp.filetypes.cuh = pmacs.lsp.filetypes.cuh or "cuda"
-- Go.
pmacs.lsp.filetypes.go = pmacs.lsp.filetypes.go or "go"
-- Tier 1 single-binary servers. TypeScript / JavaScript distinguish
-- the JSX variants so the server enables the JSX parser. No grammar ships
-- for any of the four since E7g (tree-sitter-javascript and -typescript
-- never return from a 24-byte file of unclosed brackets), so these
-- entries are what name the buffers and attach tsserver, uncolored.
for _, ext in ipairs({ "ts", "mts", "cts" }) do
  pmacs.lsp.filetypes[ext] = pmacs.lsp.filetypes[ext] or "typescript"
end
pmacs.lsp.filetypes.tsx = pmacs.lsp.filetypes.tsx or "typescriptreact"
for _, ext in ipairs({ "js", "mjs", "cjs" }) do
  pmacs.lsp.filetypes[ext] = pmacs.lsp.filetypes[ext] or "javascript"
end
pmacs.lsp.filetypes.jsx = pmacs.lsp.filetypes.jsx or "javascriptreact"
-- Lua (lua-language-server). pmacs bundles a Lua grammar, so
-- `language_for_path` resolves `.lua` first; this entry is the LSP
-- fallback and keeps the language id stable if that ever changes.
pmacs.lsp.filetypes.lua = pmacs.lsp.filetypes.lua or "lua"
-- Bash / shell (bash-language-server). pmacs bundles a bash grammar, so
-- `language_for_path` already resolves these to `bash`; this map is the
-- LSP-only fallback that keeps the language id stable if that grammar is
-- ever dropped (same role as the `lua`/`cuda` entries). The wider shell
-- family (`.zsh`/`.ksh`/`.ash`/`.bats`) rides the same server; shellcheck
-- declines zsh, so `.zsh` diagnostics may be sparse.
for _, ext in ipairs({ "sh", "bash", "zsh", "ksh", "ash", "bats" }) do
  pmacs.lsp.filetypes[ext] = pmacs.lsp.filetypes[ext] or "bash"
end
-- Dockerfile / Make / CMake. Bundled grammars resolve these via
-- `language_for_path` (and filename map for extensionless files); these
-- extension entries are the LSP-only fallback that keeps the id stable if
-- a grammar is dropped. `.mk`/`.make` map to `make`, which has no server
-- (grammar highlight only); `.dockerfile`/`.cmake` attach their servers.
pmacs.lsp.filetypes.dockerfile = pmacs.lsp.filetypes.dockerfile or "dockerfile"
pmacs.lsp.filetypes.containerfile = pmacs.lsp.filetypes.containerfile or "dockerfile"
pmacs.lsp.filetypes.cmake = pmacs.lsp.filetypes.cmake or "cmake"
for _, ext in ipairs({ "mk", "make" }) do
  pmacs.lsp.filetypes[ext] = pmacs.lsp.filetypes[ext] or "make"
end
-- TOML (taplo).
pmacs.lsp.filetypes.toml = pmacs.lsp.filetypes.toml or "toml"
-- Zig (zls). `.zon` is Zig Object Notation, handled by the same server.
pmacs.lsp.filetypes.zig = pmacs.lsp.filetypes.zig or "zig"
pmacs.lsp.filetypes.zon = pmacs.lsp.filetypes.zon or "zig"
-- JSON / YAML. Both ship grammars, so `language_for_path` already resolves
-- these and the map is the stable-id fallback (same role as `lua`/`cuda`).
pmacs.lsp.filetypes.json = pmacs.lsp.filetypes.json or "json"
pmacs.lsp.filetypes.yaml = pmacs.lsp.filetypes.yaml or "yaml"
pmacs.lsp.filetypes.yml = pmacs.lsp.filetypes.yml or "yaml"
-- Haskell (haskell-language-server). The grammar claims `.hs` again since
-- E7h, on the conforming `array.h` (tree-sitter-haskell 0.24.1 from
-- crates.io since E7h's fix round 2); this entry keeps a `.hs` buffer
-- `haskell`, and the server attached, if it is ever dropped again as E7g
-- dropped it.
pmacs.lsp.filetypes.hs = pmacs.lsp.filetypes.hs or "haskell"

-- Per-buffer attachment record: { language, server, uri, version }.
-- Keyed by `tostring(BufferIdLua)` because BufferIdLua hands out fresh
-- userdata each call (so two handles to the same buffer wouldn't hash
-- equal as raw keys).
local attachments = {}

-- E5.3: servers that are gone underneath something that still refers
-- to them. Keyed by `tostring(sid)`; each entry carries the label, the
-- last kind seen (`crashed` or `stopped`), the reason, and the attempt
-- it was reported for. `note_dead_server` reports through `pmacs.error`
-- once per (sid, attempt, kind), so a crash-looping server under
-- `OnCrash` reports each attempt and a stale attachment found on a
-- later attach reports once rather than on every open. The table feeds
-- the `*lsp*` panel's "Crashed" section and the modeline's `LSP:!`.
local dead_servers = {}

local function note_dead_server(sid, kind, reason)
  if not sid then return end
  local skey = tostring(sid)
  local label, attempt, stopped, crashes = skey, 0, false, 0
  local ok, rows = pcall(pmacs.lsp.list)
  if ok and rows then
    for _, info in ipairs(rows) do
      if tostring(info.id) == skey then
        label = info.label or label
        attempt = info.attempt or 0
        stopped = info.crash_stopped == true
        crashes = info.crashes or 0
        if reason == nil and info.state and info.state.reason then
          reason = info.state.reason
        end
      end
    end
  end
  local prior = dead_servers[skey]
  if prior and prior.kind == kind and prior.attempt == attempt then
    return
  end
  dead_servers[skey] = {
    label = label,
    kind = kind,
    reason = reason,
    attempt = attempt,
    at = pmacs.editor.monotonic_ms(),
  }
  local msg
  if kind == "crashed" and stopped then
    -- E10v.2: the crash that ends the restarts, said once (this latch
    -- is per attempt, and a stopped server makes no further attempt).
    msg = string.format(
      "LSP: %s crashed%s, %d times in a row, each within %d s of its start; " ..
      "not restarted until a file of its project is opened again, or M-x lsp.restart",
      label, reason and (": " .. tostring(reason)) or "", crashes,
      math.floor(pmacs.lsp.crash_count_window_ms / 1000))
  elseif kind == "crashed" then
    msg = string.format("LSP: %s crashed%s", label,
      reason and (": " .. tostring(reason)) or "")
  else
    msg = string.format("LSP: %s stopped underneath an attached buffer", label)
  end
  pmacs.error(msg)
end

-- A server that came back (a restart under `OnCrash`, or a fresh spawn
-- reusing nothing) leaves the dead list; the panel shows only what is
-- gone now.
local function clear_dead_server(sid)
  if sid then dead_servers[tostring(sid)] = nil end
end

-- Minimal file:// percent-encoder. Matches src/lsp.rs's policy: ASCII
-- alpha-num + a small set of path-safe punctuation pass through; every
-- other byte goes through %XX. Iterates per-byte (`gmatch(".")` is
-- byte-wise) so multibyte UTF-8 components encode cleanly.
local function file_uri_for(path)
  if not path then return nil end
  local out = "file://"
  for ch in path:gmatch(".") do
    local b = string.byte(ch)
    if (b >= 48 and b <= 57)         -- 0-9
        or (b >= 65 and b <= 90)     -- A-Z
        or (b >= 97 and b <= 122)    -- a-z
        or b == 47 or b == 45 or b == 95
        or b == 46 or b == 126 or b == 58 then
      out = out .. ch
    else
      out = out .. string.format("%%%02X", b)
    end
  end
  return out
end

local function active_buffer_text()
  local b = pmacs.window.buffer()
  if not b then return "" end
  return b:slice(0, b:len())
end

local function buffer_text(buf)
  if not buf then return "" end
  return buf:slice(0, buf:len())
end

-- E10v.6: whether `buf` is still a buffer of the editor (not killed).
local function buffer_alive(buf)
  if not buf then return false end
  local key = tostring(buf)
  for _, b in ipairs(pmacs.buffer.list()) do
    if tostring(b) == key then return true end
  end
  return false
end

-- didChange coalescing (typing perf) -----------------------------------------
--
-- A `textDocument/didChange` carries the edits since the last one as
-- ranges where the server negotiated incremental sync (E6d.1:
-- rust-analyzer, clangd, gopls all do), and the whole document where
-- it did not. The ranges come from the edit log the semantic-token
-- store already keeps per document (E6b.1's recorder on the buffer's
-- edit broadcast), so nothing O(file) crosses from Lua for them; the
-- full-text form is the fallback, and it costs three O(file) copies
-- plus an O(file) JSON write to the server pipe per send, which on a
-- 14k-line file was the dominant daemon-side typing cost when every
-- send was that form. Either way the sends are coalesced: the
-- after-edit hook only bumps the version, marks the cached render
-- families stale (cheap), and records the buffer as dirty; the
-- notification ships from the async tick once the buffer has been
-- quiet for DID_CHANGE_QUIET_MS, or unconditionally once the oldest
-- unsent edit is DID_CHANGE_MAX_LAG_MS old (so the server keeps
-- converging during continuous typing). Versions may skip values
-- across a coalesced burst; LSP only requires that they increase.
-- Anything that asks the server about a document flushes it first so
-- no request is answered against stale text.
local DID_CHANGE_QUIET_MS = 75
local DID_CHANGE_MAX_LAG_MS = 400

-- Dirty buffers: key (tostring(buf)) -> {
--   rec      = the attachment record the edits belong to,
--   first_ms = monotonic time of the oldest unsent edit,
--   last_ms  = monotonic time of the newest unsent edit,
-- }
local pending_did_change = {}

-- Forward declaration — defined below (needs helpers that follow);
-- `flush_did_change` re-pulls inlay hints after each coalesced send.
local pull_inlay_hints_quiet
-- Same, for semantic tokens (Arc 1c). They are pull-model too, and
-- nothing was pulling them.
local pull_semantic_tokens_quiet
-- And the save retry's resend behind a `didChange` (E7c.1), defined
-- with the watch it reads.
local resend_save_behind_change

local function flush_did_change(key)
  local pending = pending_did_change[key]
  if not pending then return end
  pending_did_change[key] = nil
  local rec = pending.rec
  -- The attachment may have been torn down or replaced (server
  -- crash -> re-attach) since the edit was recorded; only the live
  -- record's server should hear about the buffer.
  if attachments[key] ~= rec then return end
  -- Ranges first: the manager ships the log's edits since the last
  -- sync and says whether the server now holds the current text. It
  -- says no when the server wants whole documents, or when the log
  -- cannot account for the buffer's length, and then the document
  -- goes whole, which is always right.
  local ok_len, len = pcall(function() return rec.buffer:len() end)
  if not ok_len then return end
  local ok_inc, sent = pcall(pmacs.lsp.did_change_incremental,
    rec.server, rec.uri, rec.version, len)
  if not (ok_inc and sent) then
    local ok, text = pcall(buffer_text, rec.buffer)
    if not ok then return end
    pcall(pmacs.lsp.did_change, rec.server, rec.uri, rec.version, text)
  end
  -- E7c.1: a save whose check has not begun goes again behind this
  -- change (the watch and the reason are with `SAVE_RETRY_MAX`).
  resend_save_behind_change(rec)
  -- Inlay hints are pull-model: the store's stale flag (set per edit)
  -- only clears on a fresh `textDocument/inlayHint` response, and the
  -- server never volunteers one. Re-request at flush cadence so
  -- hints come back shortly after each pause instead of staying
  -- suppressed until the next attach/refresh. The request is
  -- supersede-keyed per (server, method, uri), so a burst of flushes
  -- cancels its own predecessors rather than piling up.
  pcall(pull_inlay_hints_quiet, rec)
  -- Semantic tokens are pull-model on exactly the same terms (Arc 1c).
  pcall(pull_semantic_tokens_quiet, rec)
end

local function flush_did_change_for(rec)
  if rec and rec.buffer then flush_did_change(tostring(rec.buffer)) end
end

local function flush_all_did_changes()
  for key in pairs(pending_did_change) do
    flush_did_change(key)
  end
end

local function flush_due_did_changes()
  if next(pending_did_change) == nil then return end
  local now = pmacs.editor.monotonic_ms()
  for key, pending in pairs(pending_did_change) do
    if now - pending.last_ms >= DID_CHANGE_QUIET_MS
        or now - pending.first_ms >= DID_CHANGE_MAX_LAG_MS then
      flush_did_change(key)
    end
  end
end

-- E7c.1: a save whose check never began is announced again. The
-- check a `didSave` asks for is rust-analyzer's to lose: its
-- `run_flycheck` (handlers/notification.rs:214, :356 at 9074e9b4c6)
-- spawns a worker task that runs salsa queries to decide what to
-- check before it restarts the flycheck; a `didChange` runs
-- `process_changes`, which cancels every query in flight
-- (global_state.rs:362); the task returns `Err(Cancelled)`, which
-- the spawn wrapper's `catch_unwind` (notification.rs:525) discards,
-- so no check runs and nothing retries. Reproduced directly on this
-- workspace: a `didChange` 0 or 50 ms after the save loses the check,
-- 120 ms or later keeps it; in the editor a keystroke at 350 ms lost
-- it and one at 2.9 s did not, the check's begin arriving 1.6--1.9 s
-- after a save.
--
-- The trigger is the mechanism's, not a clock's (the owner's ruling
-- at C7c fix round 3; until then a 1.5 s timer resent the save, and
-- on a server slow to begin its check the timer outran the server and
-- cost a second check, #285). The retry is per language
-- (`save_retry`), armed by the after-save hook when a `didSave` went
-- out, and fires from `flush_did_change`: when a `didChange` goes out
-- for the document while the watch is armed, the `didSave` is sent
-- again immediately behind it, with the text the manager kept at the
-- save, never the buffer's. rust-analyzer's main loop applies a
-- change at the end of its own turn, so the resent save's task can be
-- cancelled only by the next change --- which sends the save again,
-- `SAVE_RETRY_MAX` times in all. The watch stands down on the
-- flycheck token's `$/progress` begin (`FLYCHECK_TOKEN_PREFIX`), not
-- on any progress: a workspace reload's begin says nothing about the
-- check. A save nothing is typed after is sent once, however long the
-- server takes to begin.
local SAVE_RETRY_MAX = 3
local FLYCHECK_TOKEN_PREFIX = "rust-analyzer/flycheck/"
-- sid string -> whether the language's config asks for the retry.
local save_retry_servers = {}
-- attachment record -> { sent = n } while the save's check has not begun.
local save_watches = {}

local function arm_save_watch(rec)
  if not save_retry_servers[tostring(rec.server)] then return end
  save_watches[rec] = { sent = 1 }
end

-- A `didChange` for `rec` just went out: if the save's watch is
-- armed, the save goes again right behind it. Assigns the
-- forward-declared local above `flush_did_change`.
function resend_save_behind_change(rec)
  local watch = save_watches[rec]
  if not watch then return end
  if watch.sent > SAVE_RETRY_MAX then
    save_watches[rec] = nil
    return
  end
  local ok, sent = pcall(pmacs.lsp._resend_did_save, rec.server, rec.uri)
  if ok and sent then
    watch.sent = watch.sent + 1
  else
    save_watches[rec] = nil
  end
end

local function is_flycheck_token(token)
  return type(token) == "string"
    and token:sub(1, #FLYCHECK_TOKEN_PREFIX) == FLYCHECK_TOKEN_PREFIX
end

-- Exposed for tests: the watches in flight, as `{ [uri] = sent }`.
function pmacs.lsp._save_watches()
  local out = {}
  for rec, watch in pairs(save_watches) do out[rec.uri] = watch.sent end
  return out
end

-- Exposed for tests and for glue that must synchronize the server's
-- document view before an out-of-band operation (e.g. a save hook).
function pmacs.lsp._flush_did_changes()
  flush_all_did_changes()
end

local function document_end_position(text)
  local line, col = 0, 0
  for i = 1, #text do
    if text:byte(i) == 10 then
      line = line + 1
      col = 0
    else
      col = col + 1
    end
  end
  return line, col
end

local function active_buffer_path()
  return pmacs.editor.file_path()
end

local function buffer_language(buf)
  local ok, path = pcall(function() return buf and buf:path() end)
  if not ok or not path then return nil end
  -- Syntax owns the fresh-load inference and pin. LSP retains only its
  -- path-eligibility rule: without a backing path it cannot construct a URI or
  -- project root, even when syntax can infer a grammar from a buffer name.
  return pmacs.parse.buffer_language(buf)
end
-- Public: the pinned per-buffer language. Auto-pairing resolves relevance
-- against the buffer its typed-edit record names — which a context-switching
-- command may have left inactive by callback time — so the parameterized form
-- is the primitive and the active-buffer form delegates.
pmacs.lsp.buffer_language = buffer_language

local function active_buffer_language()
  return buffer_language(pmacs.window.buffer())
end
-- Public: comment-toggle and other language-aware Lua reuse the same pin.
pmacs.lsp.active_buffer_language = active_buffer_language

-- Directory component of a path, or nil if it has none.
local function dir_of(path)
  if not path then return nil end
  return path:match("^(.*)/[^/]*$")
end

-- The project root to send as `rootUri` / `cwd` in `initialize`, for
-- the file at `path`. Without this a server spawned by the auto-attach
-- hook gets the *editor's* cwd as its root (the `build_initialize`
-- fallback), which is wrong for project-model-strict servers: gopls
-- and rust-analyzer only analyze files under the module/workspace at
-- `rootUri`, so opening a file from outside the launch directory
-- yields zero diagnostics/hover/definition. Resolution order:
--   1. explicit `pmacs.lsp.config[language].root` override,
--   2. `pmacs.project.detect` marker walk (go.mod / Cargo.toml /
--      pyproject.toml / package.json / .git …) — the same detector
--      the rest of the editor uses, honoring set_search_boundary,
--   3. the file's own directory (a lone file still gets a sane root
--      rather than leaking the editor cwd).
-- Returns `root, source`, where `source` is "config", "detected", or
-- "fallback" — and nil alongside a nil root. The source matters because
-- only the first two mean a root was actually *found*; `ensure_server`
-- keys server affinity on those and treats the fallback as rootless.
--
-- `config[language].root` may be a `function(path) -> string|nil` as
-- well as a plain string, for languages whose root rule the shared
-- marker walk cannot express (an innermost-wins walk cannot find an
-- *outermost* marker). A resolver that returns nil declines, and
-- resolution falls through to the marker walk.
--
-- **A configured root — string or resolver return — MUST be a canonical
-- absolute path.** The `"detected"` arm is canonicalized for free
-- (`pmacs.project.detect` canonicalizes before walking), but a
-- configured one is fed to `file_uri_for` exactly as written, and the
-- affinity key is that URI. On macOS a resolver returning `/var/…` and
-- a detected `/private/var/…` are different keys for the same
-- directory, which silently yields two servers for one project. There
-- is no Lua-side canonicalizer to normalize this for you.
--
-- Resolver results are memoized per directory, because `ensure_server`
-- resolves the root on the *reuse* path as well as the spawn path — so
-- an unmemoized filesystem-walking resolver would re-walk on every
-- attach rather than once per project. The memo is keyed by the
-- resolver function itself, weakly: replacing `config[lang].root`
-- installs a new key and the old memo is collected, so a swapped
-- resolver can never serve a root the previous one computed.
local root_resolver_memo = setmetatable({}, { __mode = "k" })

local function resolve_root_fn(language, resolver, path)
  local dir = dir_of(path)
  if not dir then return nil end
  local memo = root_resolver_memo[resolver]
  if not memo then
    memo = {}
    root_resolver_memo[resolver] = memo
  end
  local hit = memo[dir]
  -- `false` is the memoized form of "this resolver declined"; nil means
  -- "not yet asked", so the two must stay distinguishable.
  if hit ~= nil then
    return hit or nil
  end
  local ok, resolved = pcall(resolver, path)
  -- COHERENCE §1.2: background wiring must not DISCARD a failure. A
  -- resolver that raises, or that returns something other than a string
  -- or nil, is a config bug — and the memo below would otherwise bury
  -- it permanently for this directory, so it is never observed again.
  -- Returning nil is the documented decline and stays silent.
  local failure
  if not ok then
    failure = "raised: " .. tostring(resolved)
  elseif resolved ~= nil and type(resolved) ~= "string" then
    failure = "returned a " .. type(resolved) .. "; want string or nil"
  end
  if failure then
    local msg = string.format(
      "LSP: %s root resolver for %s %s", language, dir, failure)
    -- Both channels: the status line, which lsp.lua uses for every
    -- other LSP error, and `pmacs.error` (E5.1), which keeps the trace
    -- in `*errors*` after the next status message replaces this one.
    -- The status report is pcall'd: a broken reporting channel must not
    -- turn a declined root into a failed attach.
    pcall(pmacs.editor.set_status, msg)
    pmacs.error(msg)
    resolved = nil
  end
  if type(resolved) ~= "string" then resolved = nil end
  memo[dir] = resolved or false
  return resolved
end

local function project_root_for(language, path)
  local cfg = pmacs.lsp.config[language]
  local configured = cfg and cfg.root
  -- Truthiness, not `~= nil`: `root = false` has always read as "unset",
  -- and a `false` leaking through as a root would reach `file_uri_for`.
  if configured and type(configured) ~= "function" then
    return configured, "config"
  end
  if not path then return nil, nil end
  if configured then
    local resolved = resolve_root_fn(language, configured, path)
    if resolved then return resolved, "config" end
  end
  local ok, det = pcall(pmacs.project.detect, path)
  if ok and det and det.root then return det.root, "detected" end
  return dir_of(path), "fallback"
end

-- Servers created by the automatic config-driven path. This is the
-- ownership fact a caller-supplied `label` cannot provide: labels are
-- public, unreserved display strings, while entries here are written
-- only after this module itself successfully spawns a server.
local default_servers = {}

-- ---------------------------------------------------------------------
-- Spawn-failure reporting (journey Stage 1b-2; COHERENCE §1.2)
-- ---------------------------------------------------------------------
--
-- `ensure_server`'s spawn `pcall` used to end in a bare `return nil`:
-- the canonical background failure — a preconfigured server that is not
-- installed — produced no status message, no record, and no modeline
-- marker, while tree-sitter highlighting kept working and masked it.
--
-- The reporting SHAPE is not new here. `root_resolver_for` and
-- `report_subscriber_error` in this same file already report through
-- `pmacs.editor.set_status` with the `pmacs.error` arm riding along;
-- this finishes that adoption at the site that matters most.

-- Lua strings are 8-bit clean, so \0 is a separator no language id,
-- URI, or command can contain.
--
-- The `u` / `n` discriminator is what makes the markerless case
-- expressible at all. `ensure_server`'s affinity key is `key_uri`, which
-- is deliberately **nil** for a file with no project marker (so loose
-- files share one server per language) — and `t[nil]` raises "table
-- index is nil". A bare `key_uri or ""` would instead collide with an
-- empty URI. One function for both tables, so the two encodings cannot
-- drift apart.
local function affinity_key(language, key_uri)
  return language .. "\0" .. (key_uri and ("u" .. key_uri) or "n")
end

local function reported_key(language, key_uri, command)
  return affinity_key(language, key_uri) .. "\0" .. tostring(command)
end

-- Session-scoped and NEVER cleared: has this exact (language, root,
-- command) triple already been named on the status line? The command is
-- part of the key so repointing config at a *different* missing
-- executable is a new failure and reports again.
local reported = {}

-- Current failure state per affinity key, CLEARED when a spawn for that
-- key succeeds. This is what `lsp.status` renders, so recovery makes it
-- go quiet. Separate from `reported` because one table cannot both
-- dedupe forever and forget on recovery.
local failures = {}

-- Per-buffer projection of `failures`, keyed by `tostring(buffer)`.
--
-- It exists so the modeline provider stays a PURE per-buffer lookup:
-- that provider runs for every window on every paint, and deriving an
-- affinity key inside it would invoke `project_root_for` — user root
-- resolvers and project detection — during painting.
--
-- Each entry carries the affinity key that produced it, so a success can
-- sweep every buffer sharing that key rather than only the one that
-- succeeded, and the path it was recorded against, so a rename or delete
-- can find it the way `attachments_under` finds attachments.
local failed_attachments = {}

-- Drop one buffer's projection, releasing its removal callback. Safe to
-- call for a buffer that has none.
local function clear_failed_buffer(bkey)
  local entry = failed_attachments[bkey]
  if not entry then return end
  if entry.on_removed then
    pcall(function() entry.on_removed:remove() end)
  end
  failed_attachments[bkey] = nil
end

-- A spawn for `key` succeeded: forget the failure and every buffer
-- projecting it.
--
-- Assigning nil to the CURRENT key during `pairs` is explicitly allowed
-- by Lua's `next` contract; adding a key would not be.
local function clear_failure(key)
  failures[key] = nil
  for bkey, entry in pairs(failed_attachments) do
    if entry.key == key then clear_failed_buffer(bkey) end
  end
end

-- Record and (at most once per identity) announce a spawn failure.
-- Returns the affinity key so the caller can project it onto a buffer.
local function report_spawn_failure(language, key_uri, command, err)
  local key = affinity_key(language, key_uri)
  failures[key] = {
    language = language,
    command = tostring(command),
    error = tostring(err),
    root_uri = key_uri,
  }
  local rkey = reported_key(language, key_uri, command)
  if reported[rkey] then return key end
  reported[rkey] = true
  -- The underlying error names NEITHER the program nor the language:
  -- `Command::spawn`'s io::Error becomes "spawn: No such file or
  -- directory (os error 2)". So the guidance is composed here, where
  -- both are still in scope, in the spirit of `src/main.rs`'s GPU
  -- missing-binary message. The errno is passed through verbatim rather
  -- than classified — EACCES is not "not installed".
  local msg = string.format(
    "LSP: %s for %s did not start (%s) — install it or set " ..
    "pmacs.lsp.config.%s.command in init.lua. M-x lsp.status for detail.",
    tostring(command), language, tostring(err), language)
  pcall(pmacs.editor.set_status, msg)
  pmacs.error(msg)
  return key
end

-- Project a failure onto the buffer that hit it, registering the
-- teardown ONCE. `attach_buffer` is reachable more than once for the
-- same buffer, so registering per failed attempt would stack callbacks
-- on one buffer — the same unbounded-registrar leak, moved rather than
-- fixed.
--
-- Without this registration the table would be bounded by nothing: a
-- killed buffer's entry would outlive it for the session, and no
-- existing cleanup could reach it, because `attachments_under` iterates
-- `attachments` and a failed buffer has no attachment by construction.
local function project_failure(buf, key, path)
  local bkey = tostring(buf)
  local existing = failed_attachments[bkey]
  if existing then
    existing.key = key
    existing.path = path
    return
  end
  local handle
  local ok, h = pcall(pmacs.buffer.on_removed, buf, function()
    -- The registry does `callbacks.take(id)` and then iterates an owned
    -- list, so the entry is already gone: clear the projection, and do
    -- NOT call `remove()` on our own handle from in here.
    failed_attachments[bkey] = nil
  end)
  if ok then handle = h end
  failed_attachments[bkey] = { key = key, path = path, on_removed = handle }
end

--- Current LSP spawn failures, newest-first is not meaningful here so
--- they are returned sorted by language for a stable render. Public
--- getter (per API conventions).
function pmacs.lsp.spawn_failures()
  local out = {}
  for _, f in pairs(failures) do
    out[#out + 1] = {
      language = f.language,
      command = f.command,
      error = f.error,
      root_uri = f.root_uri,
    }
  end
  table.sort(out, function(a, b)
    if a.language ~= b.language then return a.language < b.language end
    return tostring(a.root_uri) < tostring(b.root_uri)
  end)
  return out
end

local function ensure_server(language, path, renew)
  local cfg = pmacs.lsp.config[language]
  if not cfg or not cfg.command then return nil end
  -- Reuse an existing same-language server *serving the same root*.
  -- One server per project root: `lake serve` is bound to one Lake
  -- package and rust-analyzer/gopls to one workspace, so handing the
  -- second project's files to the first project's server yields
  -- unresolvable imports and empty diagnostics.
  --
  -- The affinity key is the root only when a root was actually FOUND
  -- (config override or marker walk). `project_root_for` never returns
  -- nil for a file that has a path — its last resort is the file's own
  -- directory — so keying on the fallback would give every directory
  -- of loose scratch files its own server, for every language: two
  -- stray .py files in different directories would spawn two pyrights
  -- where today they share one. The fallback therefore keys on nil.
  --
  -- Matching is on the spawned spec's `root_uri`, nil matching nil, so
  -- the fallback spawn must pass `root_uri = nil` for the key and the
  -- stored spec to agree. `cwd` still carries the directory and
  -- `build_initialize` derives the identical `rootUri` from it when the
  -- field is None (src/lsp.rs), so the initialize payload is unchanged
  -- for that case — only what this loop matches on changes.
  --
  -- Consequence, deliberate: a server hand-spawned from `init.lua` with
  -- only `cwd` set also reads back nil, so a root-bearing attach will
  -- not adopt it. We cannot know which root it was meant to serve, and
  -- guessing wrongly routes a project's files to the wrong server.
  local root, source = project_root_for(language, path)
  local key_uri = nil
  if source == "config" or source == "detected" then
    key_uri = file_uri_for(root)
  end
  for _, info in ipairs(pmacs.lsp.list()) do
    if info.language_id == language and info.state
        and info.root_uri == key_uri then
      local kind = info.state.kind
      if kind ~= "crashed" and kind ~= "stopped" then
        -- A live server for this key means there is no failure for it.
        clear_failure(affinity_key(language, key_uri))
        return info.id
      end
      -- E10v.2: a server backing off comes back under its own id, so a
      -- buffer attaches to it; one the bound stopped is replaced only
      -- for a buffer opened again (`renew`), so its count cannot be
      -- started over by a command, a switch or a second buffer's
      -- request.
      if (kind == "crashed" or kind == "stopped") and info.restart_pending then
        return info.id
      end
      if kind == "crashed" and info.crash_stopped then
        if not renew then return nil end
        pcall(pmacs.lsp.forget, info.id)
        clear_dead_server(info.id)
      else
        -- E5.3: a dead server for this key is reported, not skipped in
        -- silence; a replacement is spawned below.
        note_dead_server(info.id, kind)
      end
    end
  end
  -- E7c.2: `init_options` may be a function of the project root, so
  -- one init.lua configures each project it opens differently (the
  -- features to check, the check command). Called once per spawn.
  local init_options = cfg.init_options
  if type(init_options) == "function" then
    local ok_opts, resolved = pcall(init_options, root)
    if ok_opts then
      init_options = resolved
    else
      pmacs.error(string.format("LSP: init_options for %s raised: %s",
        language, tostring(resolved)), "lsp")
      init_options = nil
    end
  end
  local ok, sid = pcall(pmacs.lsp.spawn, {
    label = "default-" .. language,
    language_id = language,
    command = cfg.command,
    args = cfg.args or {},
    env = cfg.env,
    -- E5.3: forwarded so a config may say `restart = "never"`; nil keeps
    -- the spawner's default.
    restart = cfg.restart,
    init_options = init_options,
    settings = cfg.settings,
    check_sources = cfg.check_sources,
    cwd = root,
    root_uri = key_uri,
  })
  if ok then
    default_servers[tostring(sid)] = language
    save_retry_servers[tostring(sid)] = cfg.save_retry == true
    clear_failure(affinity_key(language, key_uri))
    return sid
  end
  -- `sid` holds the error on the failing branch. Second return value is
  -- the affinity key, so `attach_buffer` can project it onto the buffer
  -- without recomputing a root.
  return nil, report_spawn_failure(language, key_uri, cfg.command, sid)
end

-- Internal ownership seam for builtins whose lifecycle follows the
-- config-driven server set (currently Lean's one-shot fallback). A
-- user-managed server may deliberately use the same language id, label,
-- command, and root; none of those make it ours.
function pmacs.lsp._is_default_server(sid, language)
  local owned_language = default_servers[tostring(sid)]
  return owned_language ~= nil
    and (language == nil or owned_language == language)
end

local function server_state_kind(sid)
  if not sid then return nil end
  for _, info in ipairs(pmacs.lsp.list()) do
    if tostring(info.id) == tostring(sid) then
      return info.state and info.state.kind
    end
  end
  return nil
end

-- True iff `sid` is still registered with the manager and isn't dead.
-- Stale attachments — left behind by a server that crashed, was
-- forgotten, or was spawned against a now-replaced `pmacs.lsp.config`
-- entry — get rebuilt on the next attach attempt.
local function server_is_live(sid)
  local kind = server_state_kind(sid)
  return kind ~= nil and kind ~= "crashed" and kind ~= "stopped"
end

-- E10v.2: the list row of a crashed server the restart bound holds,
-- else nil. Held is backing off (`restart_pending`: the manager starts
-- it again under the same id) or stopped (`crash_stopped`: it crashed
-- three times in a row, each soon after its start). A held server
-- is not replaced under a new id by a command, which would start its
-- count again. What renews it is the user's act: a file of its project
-- (its language, under its root) opened, by any route that loads one
-- (`attach_buffer` with `renew`; E10v review 1's Low 1), or
-- `M-x lsp.restart`; a revert does not.
local function held_info(sid)
  if not sid then return nil end
  local ok, rows = pcall(pmacs.lsp.list)
  if not ok or not rows then return nil end
  for _, info in ipairs(rows) do
    if tostring(info.id) == tostring(sid) then
      local kind = info.state and info.state.kind
      -- A restart the user asked for (`lsp.restart`) passes through
      -- `stopped` with its restart armed.
      if (kind == "crashed" and (info.restart_pending or info.crash_stopped))
          or (kind == "stopped" and info.restart_pending) then
        return info
      end
      return nil
    end
  end
  return nil
end

-- What a command says when the active buffer has no server to ask: the
-- bound's state when its server is held (E10v.2), else that it has none.
local function no_server_status()
  local buf = pmacs.window.buffer()
  local rec = buf and attachments[tostring(buf)]
  local info = rec and held_info(rec.server)
  if info and info.crash_stopped then
    return string.format(
      "LSP: %s stopped after %d crashes in a row; open a file of its project, " ..
        "or M-x lsp.restart, to start it again",
      info.label or tostring(info.id), info.crashes or 0)
  elseif info then
    return string.format("LSP: %s crashed; restarting", info.label or tostring(info.id))
  end
  return "LSP: no server for active buffer"
end

local function server_is_initialized(sid)
  local ok, state = pcall(pmacs.lsp.status, sid)
  return ok and state and state.kind == "initialized"
end

local function server_supports_inlay_hints(sid)
  local ok, caps = pcall(pmacs.lsp.capabilities, sid)
  if not ok or not caps then return false end
  return caps.inlayHintProvider ~= nil and caps.inlayHintProvider ~= false
end

-- Assigns the forward-declared local above (so `flush_did_change`
-- can re-pull); a fresh `local function` here would shadow it.
function pull_inlay_hints_quiet(rec)
  if not rec or not server_is_initialized(rec.server) then return end
  if not server_supports_inlay_hints(rec.server) then return end
  -- The server must see the current text before being asked to
  -- compute positions against it (didChange is debounced). A no-op
  -- when called from `flush_did_change` itself (the pending entry is
  -- removed before the send), so this cannot recurse.
  flush_did_change_for(rec)
  local end_line, end_col = document_end_position(buffer_text(rec.buffer))
  pmacs.async(function()
    pcall(function()
      pmacs.lsp.request_inlay_hint(
        rec.server, rec.uri, 0, 0, end_line, end_col):await()
    end)
  end)
end

-- LSP defines `semanticTokensProvider.full` and `.range` as optional,
-- INDEPENDENT capabilities: a provider may be range-only, and sending
-- it /full gets a rejection the pull path would swallow. Gate each
-- request kind on its own capability.
local function semantic_provider(sid)
  local ok, caps = pcall(pmacs.lsp.capabilities, sid)
  if not ok or not caps then return nil end
  local p = caps.semanticTokensProvider
  if p == nil or p == false then return nil end
  return p
end

local function server_supports_semantic_full(sid)
  local p = semantic_provider(sid)
  if type(p) ~= "table" then return false end
  return p.full == true or type(p.full) == "table"
end

local function server_supports_semantic_range(sid)
  local p = semantic_provider(sid)
  if type(p) ~= "table" then return false end
  return p.range == true or type(p.range) == "table"
end

-- Arc 1c. Semantic tokens are pull-model, exactly like inlay hints: the
-- server never volunteers them, and the store only fills from a
-- `textDocument/semanticTokens/*` response. Until now the ONLY automatic
-- pull was in reply to a server-initiated `workspace/semanticTokens
-- /refresh` --- which most servers never send --- so semantic styling
-- silently never appeared unless the user ran `M-x lsp.semantic-tokens`
-- by hand. Attach and edit-flush now pull it, the same two points that
-- already pull inlay hints.
--
-- Assigns the forward-declared local above (a fresh `local function`
-- here would shadow it, leaving `flush_did_change`'s upvalue nil).
-- Whether the server negotiated DELTA semantic-token support:
-- `semanticTokensProvider.full` must be a table with `delta == true`.
-- Holding a `resultId` does NOT imply delta capability — servers may
-- return one from /full regardless — and a conforming full-only server
-- rejects /full/delta. The pull path swallows request errors, so
-- requesting delta without the capability would leave styling silently
-- stale after the first edit.
local function server_supports_semantic_delta(sid)
  local p = semantic_provider(sid)
  if type(p) ~= "table" then return false end
  return type(p.full) == "table" and p.full.delta == true
end

-- E6b.4: how many lines beyond the visible ones the range pull asks
-- for on each side, so a scroll of a few lines lands on tokens the
-- last pull already refreshed.
local SEMANTIC_RANGE_MARGIN = 40

function pull_semantic_tokens_quiet(rec)
  if not rec or not server_is_initialized(rec.server) then return end
  local has_full = server_supports_semantic_full(rec.server)
  local has_range = server_supports_semantic_range(rec.server)
  if not has_full and not has_range then return end
  -- The server must see the current text before computing token
  -- positions against it. A no-op when called from `flush_did_change`
  -- itself (the pending entry is removed before the send).
  flush_did_change_for(rec)
  -- /full when negotiated (delta only when full.delta == true and a
  -- prior resultId is held); a RANGE-ONLY provider gets a
  -- whole-document /range request instead — never an unsupported
  -- /full. Never clear the store first: a delta splices against the
  -- retained raw stream.
  local prev = nil
  if has_full and server_supports_semantic_delta(rec.server) then
    prev = pmacs.semantic_tokens.result_id(rec.server, rec.uri)
  end
  local end_line, end_col
  if not has_full then
    end_line, end_col = document_end_position(buffer_text(rec.buffer))
  end
  -- E6b.4: when the server tokenizes a range and some frontend has
  -- lines of this buffer on screen, ask for those lines (with a
  -- margin) FIRST, so the tokens the user is looking at come back
  -- ahead of the whole document's; the whole-document pull below
  -- follows and replaces everything when it lands. The store merges
  -- a range answer into the lines it covers and keeps the rest.
  --
  -- Not debounced, on a measurement (E6d.2, 2026-09-16, the tip's
  -- daemon on src/editor.rs with rust-analyzer, the dispatcher loop
  -- traced): the `buffer.after-edit` fan-out that carries the
  -- coalesced didChange flush and this request's send cost n=526,
  -- p50 0.09 ms, p90 0.33, max 3.07 per keystroke, and the ticks'
  -- per-keystroke cost was the /full answer's absorption --- the LSP
  -- tick p50 25 ms, max 125, over the 432 loops above 1.5 ms, the
  -- async tick p50 17.6, max 105, over 465 --- which is the pull that
  -- stays behind this one. Debouncing the range pull would delay the
  -- visible lines' colors for no daemon-side saving; the /full
  -- answer's cost is the scheduled item. The trace is retained beside
  -- the phase's other runs (E6d fixes 1).
  local visible = nil
  if has_range and has_full then
    local ok, lines = pcall(pmacs.lsp._visible_lines, rec.buffer)
    if ok and type(lines) == "table" then
      local start = math.max(0, lines.start - SEMANTIC_RANGE_MARGIN)
      local stop = lines.stop + SEMANTIC_RANGE_MARGIN
      -- The end is the start of the line after `stop`, or the document
      -- end when `stop` reaches it: a position past the last line is
      -- one a server may refuse.
      if stop >= lines.last_line then
        visible = { start = start, stop_line = lines.last_line, stop_col = lines.last_col }
      else
        visible = { start = start, stop_line = stop + 1, stop_col = 0 }
      end
    end
  end
  if visible then
    pmacs.async(function()
      pcall(function()
        pmacs.lsp.request_semantic_tokens_range(
          rec.server, rec.uri, visible.start, 0, visible.stop_line, visible.stop_col):await()
      end)
    end)
  end
  pmacs.async(function()
    pcall(function()
      if prev then
        pmacs.lsp.request_semantic_tokens_delta(rec.server, rec.uri, prev):await()
      elseif has_full then
        pmacs.lsp.request_semantic_tokens(rec.server, rec.uri):await()
      else
        pmacs.lsp.request_semantic_tokens_range(
          rec.server, rec.uri, 0, 0, end_line, end_col):await()
      end
    end)
  end)
end

-- M_B1: buffers that already had an `LspStyleView` overlay pushed,
-- so the after-load / on-demand attach paths don't stack duplicate
-- overlays. Mirrors `highlighted_buffers` in `syntax.lua`; the entry
-- is keyed by the same `tostring(buf)` the attachments table uses.
local styled_buffers = {}

-- M4.6 (task #23): buffers that already had a `DiagnosticView`
-- overlay pushed. Same dedup discipline as `styled_buffers` —
-- `pmacs.diag._attach_view` stacks a fresh overlay on every call,
-- so the after-load path must gate itself.
local diag_viewed_buffers = {}

local function attach_buffer(buf, renew)
  if not buf then return nil end
  local key = tostring(buf)
  local existing = attachments[key]
  if existing and server_is_live(existing.server) then return existing end
  -- E10v.2: a held server keeps its attachment and is not replaced; a
  -- command finds no server to ask and says why (`no_server_status`).
  local held = existing and held_info(existing.server)
  if held and (held.restart_pending or not renew) then return nil end
  if existing then
    local kind = server_state_kind(existing.server)
    if kind == "crashed" or kind == "stopped" then
      -- E5.3: the buffer's server is gone; say so before rebuilding.
      note_dead_server(existing.server, kind)
      -- A terminal OnCrash client may still have `next_restart_at`
      -- armed. Spawning beside it creates two same-root servers when
      -- the old id restarts. `forget` is the terminal-state operation:
      -- it removes the client and cancels that pending restart before
      -- the replacement is created.
      pcall(pmacs.lsp.forget, existing.server)
      -- The forgotten ID is replaced below: its crash is history kept
      -- in the error log, not current state for `*lsp*`. Retire it now
      -- so a successful replacement cannot leave a stale `Crashed`
      -- entry beside a ready server. An actually dead server stays
      -- listed until forgotten or restarted under the same ID.
      clear_dead_server(existing.server)
    end
    attachments[key] = nil
    -- Unsent edits targeted the dead attachment; the did_open below
    -- carries the full current text, superseding them.
    pending_did_change[key] = nil
  end
  local language = buffer_language(buf)
  if not language then return nil end
  -- Path resolved before spawn so the server's `rootUri` can be
  -- derived from the file's project (see `project_root_for`).
  local path = active_buffer_path()
  local sid, failure_key = ensure_server(language, path, renew)
  if not sid then
    -- Journey Stage 1b-2: remember WHY there is no attachment, so the
    -- modeline can say "failed" instead of rendering nothing — which is
    -- indistinguishable from "this file type has no server".
    if failure_key then project_failure(buf, failure_key, path) end
    return nil
  end
  -- Any successful resolution clears this buffer's stale projection;
  -- `clear_failure` has already swept peers sharing the affinity.
  clear_failed_buffer(key)
  local uri = file_uri_for(path)
  if not uri then return nil end
  local rec = {
    buffer = buf,
    language = language,
    server = sid,
    uri = uri,
    version = 1,
  }
  attachments[key] = rec
  -- E6b.1: record every edit the buffer takes into the semantic-token
  -- store's log BEFORE the document is sent, so the text `did_open`
  -- carries is the log's edit zero and a token answer for it shifts by
  -- exactly what was typed after. The recorder is a buffer view, not a
  -- window overlay: it hears the optimistic keystrokes of a GPU peer
  -- and the intercept-skipping Lua writes that the after-edit hook
  -- below sees only as "the revision moved".
  pcall(pmacs.lsp._track_edits, buf, uri)
  -- did_open is a notification; the manager queues it cleanly even
  -- while the server is in `starting` / `initializing`. It answers the
  -- version it sent: a file opened again on the same server is numbered
  -- past every version that server has seen for it (E10v fix round 1),
  -- and this buffer's changes are numbered on from there.
  local ok_open, opened = pcall(pmacs.lsp.did_open, sid, uri, rec.version, active_buffer_text())
  if ok_open and type(opened) == "number" then rec.version = opened end
  -- E7c.3: `did_open` keeps the text it sent as the file's text, which
  -- a check reports against; a buffer already modified when its server
  -- attached (a re-attach after a crash, a file typed into before the
  -- server was ready) holds something else, said here so the check's
  -- diagnostics fall back to the text last sent until the next save.
  local ok_mod, modified = pcall(function() return buf:is_modified() end)
  if ok_mod and modified then
    pcall(pmacs.lsp._document_off_disk, sid, uri)
  end
  -- M_B3: dual-authority styling. Always push the LSP style overlay
  -- when an LSP server is up — whether or not the buffer has a
  -- bundled tree-sitter grammar. When the grammar exists too,
  -- `SyntaxHighlightView` paints first (lexical: keywords, strings,
  -- operators) and `LspStyleView` paints after (semantic: function /
  -- type / macro / namespace identifiers from clangd's tokens); their
  -- styles compose via `crate::overlay::merge_styles`, so the final
  -- cell carries both authorities' contributions. This replaces
  -- M_B1's policy-A exclusivity, which left grammar-backed languages
  -- (Rust, C, C++) without LSP semantic refinement.
  if not styled_buffers[key] then
    local ok, attached = pcall(pmacs.lsp._attach_style, buf)
    if ok and attached then styled_buffers[key] = true end
  end
  -- M4.6 (task #23): attach the DiagnosticView so the TUI grid
  -- renderer underlines bytes covered by published diagnostics.
  -- Keyed by `uri` to match the diag store; the view re-reads the
  -- store on every render, so no further wiring is needed when
  -- diagnostics update.
  if not diag_viewed_buffers[key] then
    local ok, attached = pcall(pmacs.diag._attach_view, buf, uri)
    if ok and attached then diag_viewed_buffers[key] = true end
  end
  pull_inlay_hints_quiet(rec)
  -- Arc 1c: the LspStyleView was just attached above, but nothing ever
  -- filled the semantic-token store it reads. Pull once on attach.
  pull_semantic_tokens_quiet(rec)
  return rec
end

local function attached_for_active()
  local buf = pmacs.window.buffer()
  if not buf then return nil end
  local key = tostring(buf)
  local rec = attachments[key]
  -- A record whose server is dead is worse than no record: every
  -- command below issues requests against it and gets silence. Rebuild
  -- instead, which is what `attach_buffer` does for a stale attachment
  -- anyway — this just stops the dead record short-circuiting that.
  --
  -- Load-bearing for anything that retires a server out from under open
  -- buffers (Arc 8 Stage 3b's fallback latch retires every Lean server
  -- at once). Buffers in OTHER frontends get no `buffer.after-switch`
  -- in this one, so an eager repair sweep keyed on the ambient active
  -- buffer cannot reach them; healing at the point of USE is
  -- frontend-agnostic, because whichever frontend runs the command is
  -- the active one while it runs.
  if rec and not server_is_live(rec.server) then
    rec = nil
  end
  if rec then
    -- Every interactive command resolves its attachment here before
    -- issuing requests; flushing now means the server answers those
    -- requests against the current text (didChange is debounced).
    flush_did_change(key)
    return rec
  end
  return attach_buffer(buf)
end

-- Internal command-path resolver for builtin request producers outside
-- this module. Unlike `active_attachment` it may replace a dead record;
-- unlike `attachment_for_request` it is called only from an explicit
-- user command, where attach-on-use is the intended policy.
function pmacs.lsp._attachment_for_command()
  return attached_for_active()
end

-- Pure, side-effect-free attachment lookup for the active buffer:
-- returns the live record (with `.uri`) when a server is already
-- attached, else nil. Unlike `attached_for_active`, it never *triggers*
-- an attach --- the context menu (Q#CM3) calls it to decide whether to
-- show symbol/diagnostic items, and must not perturb LSP state just by
-- opening.
function pmacs.lsp.active_attachment()
  local buf = pmacs.window.buffer()
  if not buf then return nil end
  return attachments[tostring(buf)]
end

-- Re-run the attach for the ACTIVE buffer, rebuilding it against the
-- current `pmacs.lsp.config`.
--
-- Exists for the Arc 8 Stage 3b fallback latch (Q#LN7): after that latch
-- stops a server that failed to start and rewrites `config.lean4`,
-- something has to actually spawn the replacement and re-point the
-- buffer at it. Nothing else does — `attach_buffer` early-returns for a
-- live attachment, and no hook re-fires on a config change, so without
-- this the buffer stays bound to the stopped server and the "fallback"
-- is a config edit with no effect.
--
-- Deliberately keyed on the active buffer, matching `attach_buffer`'s
-- own use of `active_buffer_path()`; it is not a general re-attach for
-- arbitrary buffers and must not be used as one.
function pmacs.lsp._attach_buffer()
  return attach_buffer(pmacs.window.buffer())
end

-- Arc 4 stage 3: pure modeline projection.  This reads the private
-- per-buffer attachment map directly so passive split windows report their
-- own buffer instead of the focused window.  It never attaches, flushes
-- didChange, or issues a request.
--
-- C7c fix round 3 (the owner's ruling): the busy suffix E7b.1 puts on
-- `ready` (`ready·check` while a flycheck runs) takes a fixed slot, so
-- the segment is as wide with the suffix as without it and its left
-- edge does not move when a check begins or ends --- the mode line's
-- right group is laid out from the right, so a segment that grows
-- moves its own label leftward on every check. The slot is `ready`,
-- the dot and an eight-character suffix, the suffix's own cap;
-- `idx`, `degraded` and `!` are state changes and take their own
-- width.
local READY_SLOT_CELLS = 14

local function lsp_label_cells(s)
  local _, n = s:gsub("[^\128-\191]", "")
  return n
end

pmacs.statusline.register {
  name = "lsp",
  side = "right",
  priority = 0,
  face = "ui.modeline.lsp",
  fn = function(ctx)
    local bkey = tostring(ctx.buffer)
    local rec = attachments[bkey]
    if rec then
      -- E5.3: a crashed server is `LSP:!`, the same mark a server that
      -- never started gets, rather than the state's own label.
      if server_state_kind(rec.server) == "crashed" then return "LSP:!" end
      local label = pmacs.lsp.modeline_label(rec.server)
      if label:sub(1, 5) == "ready" then
        local n = lsp_label_cells(label)
        if n < READY_SLOT_CELLS then
          label = label .. string.rep(" ", READY_SLOT_CELLS - n)
        end
      end
      return "LSP:" .. label
    end
    -- Journey Stage 1b-2. A plain map lookup, deliberately: deriving an
    -- affinity key here would run root resolvers and project detection
    -- once per window per paint.
    if failed_attachments[bkey] then return "LSP:!" end
    return nil
  end,
}

-- Flushing variant for request-issuing callers outside this file
-- (Q#C8): when the active buffer already has a server attached,
-- flush any debounced didChange first and return the record, so the
-- caller's request is answered against the current text. Unlike the
-- local `attached_for_active`, this NEVER triggers an attach: the
-- in-buffer completion driver calls it on ordinary typing, and
-- spawning language servers as a typing side effect is wrong (and,
-- concretely, wedged the m4 suite with per-keystroke spawn attempts
-- across parallel tests). Attachment remains buffer-open policy.
function pmacs.lsp.attachment_for_request()
  local buf = pmacs.window.buffer()
  if not buf then return nil end
  local key = tostring(buf)
  local rec = attachments[key]
  if not rec then return nil end
  -- Same liveness rule as `attached_for_active`: a record naming a dead
  -- server is worse than none, because the caller issues a request
  -- against it and waits for a reply that cannot come. Unlike that
  -- function this one is deliberately non-attaching (it must not
  -- perturb LSP state), so a dead record reads as "no attachment"
  -- rather than triggering a rebuild.
  if not server_is_live(rec.server) then
    -- Preserve the record. A crashed OnCrash server may restart under
    -- the SAME id; clearing the map here would orphan that recovered
    -- server, while this non-attaching lookup has no authority to
    -- cancel the restart or create a replacement.
    return nil
  end
  flush_did_change(key)
  return rec
end

-- Hooks --------------------------------------------------------------------

pmacs.hook.add("buffer.after-load", function()
  -- E10v.2: a buffer opened (or read again) renews a server the restart
  -- bound stopped: the user asked for the file again.
  pcall(attach_buffer, pmacs.window.buffer(), true)
end)

pmacs.hook.add("buffer.after-switch", function()
  -- Arc 1b: switching buffers clears the window's overlays, and
  -- `attach_buffer` early-returns for a live attachment without
  -- touching views — so a switch back to an attached buffer must
  -- re-push the LSP style + diagnostic views itself. The just-
  -- cleared window makes this exactly-once per switch; the dedup
  -- tables keep gating the after-load path only. Without this,
  -- navigating between attached buffers looked like "the LSP
  -- deactivated" (no semantic color, no underlines).
  local buf = pmacs.window.buffer()
  if not buf then return end
  local key = tostring(buf)
  local rec = attachments[key]
  if not rec then return end
  local ok_s, attached_s = pcall(pmacs.lsp._attach_style, buf)
  if ok_s and attached_s then styled_buffers[key] = true end
  local ok_d, attached_d = pcall(pmacs.diag._attach_view, buf, rec.uri)
  if ok_d and attached_d then diag_viewed_buffers[key] = true end
end)

-- Arc 1d: signature-help auto-trigger ----------------------------------
--
-- A *typed character* is recognized by the input-origin signal, not by
-- cursor-delta inference: inside `buffer.after-edit`,
-- `pmacs.editor.this_command() == "buffer.self-insert"` names an edit
-- produced by typing — on either frontend (the daemon classifies
-- single-codepoint optimistic inserts the same way), per-frontend (no
-- cross-frontend misclassification), with no prior-edit snapshot (the
-- first character typed in a buffer triggers). Paste, undo, kill,
-- pointer, and every other input leave `this_command` as something
-- else — a one-byte paste of "(" can never trigger.

-- The last full UTF-8 codepoint ending at `cursor`, as a string. LSP
-- trigger characters are strings, not ASCII bytes, so this must be
-- codepoint-aware: read up to 4 bytes back and take the suffix from
-- the last non-continuation byte.
local function char_before(buf, cursor)
  if cursor <= 0 then return nil end
  local from = cursor - 4
  if from < 0 then from = 0 end
  local ok, s = pcall(function() return buf:slice(from, cursor) end)
  if not ok or type(s) ~= "string" or #s == 0 then return nil end
  for i = #s, 1, -1 do
    local b = s:byte(i)
    if b < 0x80 or b >= 0xC0 then return s:sub(i) end
  end
  return nil
end

-- The set of characters that should (re)open signature help, as the
-- server declares them. `retriggerCharacters` (usually `,`) refreshes an
-- open call's active parameter. A provider that declares neither still
-- gets the universal pair, which is what `(` auto-trigger means in
-- practice; no provider means no auto-trigger at all.
local function signature_trigger_chars(sid)
  local ok, caps = pcall(pmacs.lsp.capabilities, sid)
  if not ok or not caps then return nil end
  local p = caps.signatureHelpProvider
  if not p or p == false then return nil end
  local chars = {}
  for _, c in ipairs(p.triggerCharacters or {}) do chars[c] = true end
  for _, c in ipairs(p.retriggerCharacters or {}) do chars[c] = true end
  if next(chars) == nil then
    chars["("] = true
    chars[","] = true
  end
  return chars
end

-- E8: every popup request (hover or signature, asked for or automatic)
-- takes the next generation, and only the latest may open the popup or
-- say anything. A second `C-c h` while the first is in flight supersedes
-- it --- the manager cancels the first awaiter --- and that cancellation
-- is not "server unavailable": it is the user's own newer question. The
-- answer that lands first for an older request, should one land, is
-- dropped the same way.
local popup_generation = 0
local function next_popup_generation()
  popup_generation = popup_generation + 1
  return popup_generation
end

-- E8 fix round 1 (review 1's Low 1): the generation of the asked-for
-- request in flight (`C-c h`, `C-c s`), or nil. An asked request always
-- wins: dwell fires nothing while one is in flight, so a quiet request
-- never supersedes it and swallows the answer the user asked for. Each
-- request clears it when its own answer, error or supersession lands.
local asked_generation = nil
local function popup_request_done(generation)
  if asked_generation == generation then asked_generation = nil end
end

-- Like `pmacs.lsp.signature_help_at_cursor`, but silent: an auto-trigger
-- that announced "no signature help" on every `(` in a comment would be
-- unusable. Only a real signature opens the popup (E8.2); an empty
-- answer leaves an open one as it is.
local function signature_help_quiet(rec)
  if not server_is_initialized(rec.server) then return end
  -- The server must see the character we just typed before it can tell
  -- us which parameter we are inside of.
  flush_did_change_for(rec)
  local target = pmacs.lsp._popup_target()
  if not target then return end
  local generation = next_popup_generation()
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.signature.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok = pcall(function()
      pmacs.lsp.request_signature_help(rec.server, rec.uri, line, col):await()
    end)
    if not ok or generation ~= popup_generation then return end
    -- A frontend that cannot show the popup is told the signature, as
    -- it was before E8; quiet means no "no signature help", not silence.
    local _, _, told = pmacs.lsp._popup_signature(rec.server, rec.uri, target, true)
    if told then pmacs.editor.set_status(told) end
  end)
end

-- E7c.1: `textDocument/didSave` after every save of an attached
-- buffer. The pending didChange goes first, so the document the server
-- holds is the one just written; the manager sends the notification
-- only when the server asked for it (`textDocumentSync.save`) and
-- carries the text only when it asked for that too. rust-analyzer runs
-- its check on this notification and on nothing else pmacs sends, so
-- until it was sent no save ever produced a cargo-check diagnostic.
pmacs.hook.add("buffer.after-save", function()
  local buf = pmacs.window.buffer()
  if not buf then return end
  local key = tostring(buf)
  local rec = attachments[key]
  if not rec or not server_is_live(rec.server) then return end
  flush_did_change(key)
  local ok, text = pcall(buffer_text, buf)
  if not ok then return end
  local ok_send, sent = pcall(pmacs.lsp.did_save, rec.server, rec.uri, text)
  save_watches[rec] = nil
  if ok_send and sent then
    arm_save_watch(rec)
  end
end)


pmacs.hook.add("buffer.after-edit", function()
  local buf = pmacs.window.buffer()
  if not buf then return end
  local key = tostring(buf)
  local rec = attachments[key]
  if not rec then return end
  rec.version = rec.version + 1
  -- Stale suppression must stay keystroke-accurate even though the
  -- O(file) didChange send below is coalesced: render families
  -- anchored to pre-edit positions are hidden from this edit on.
  pcall(pmacs.lsp._mark_document_stale, rec.server, rec.uri)
  -- Arc 1d: was this edit a typed character? The input-origin signal
  -- (see the trigger block below).
  local typed = pmacs.editor.this_command
    and pmacs.editor.this_command() == "buffer.self-insert"
  local now = pmacs.editor.monotonic_ms()
  local pending = pending_did_change[key]
  if pending and pending.rec == rec then
    pending.last_ms = now
  else
    pending_did_change[key] = { rec = rec, first_ms = now, last_ms = now }
  end
  -- Fire *after* queuing the pending didChange: `signature_help_quiet`
  -- flushes it, so the server sees the character we are asking about.
  if not typed then return end
  local ch = char_before(buf, pmacs.editor.cursor())
  if not ch then return end
  -- E8.5: the signature popup survives typing inside its call. A typed
  -- `)` dismisses it; any other typed character carries it to the new
  -- text (the edit would otherwise close it at the next frame), and a
  -- trigger character then asks again, so `,` moves the active
  -- parameter. Anything that is not a typed character --- a paste, an
  -- undo, a kill --- carries nothing and closes it.
  if pmacs.lsp.popup_kind() == "signature" then
    if ch == ")" then
      pmacs.lsp.popup_close()
      return
    end
    pmacs.lsp._popup_carry()
  end
  local triggers = signature_trigger_chars(rec.server)
  if not (triggers and triggers[ch]) then return end
  pcall(signature_help_quiet, rec)
end)

-- Async request surface (T M4.5 async bridge). The Rust manager
-- registers each `textDocument/*` request with the async runtime and
-- returns a job id; the JSON-RPC response (or a server-teardown
-- drain) settles it. `_request_*_raw` is the raw job-id-returning
-- binding (mirrors `pmacs.mcp._send_request_raw`); the wrappers below
-- hand back a `pmacs.workers` Handle whose `:await()` resumes the
-- caller when the response lands. The pre-v1.0 `poll_until` tick-loop
-- this replaced blocked the editor for the whole request; awaiting
-- yields the coroutine instead.
local workers_mod = pmacs.workers
assert(workers_mod and workers_mod._new_handle,
  "pmacs.workers._new_handle missing; did async.lua load before lsp.lua?")
assert(pmacs.lsp._request_completion_raw,
  "pmacs.lsp._request_completion_raw missing; lua_bindings::install_lsp not run?")
local new_handle = workers_mod._new_handle

local function wrap_request(raw)
  -- Raises on dispatch failure (e.g. "server not ready"), matching
  -- `mcp.lua`'s wrapper; callers pcall the `request():await()` chain.
  return function(...)
    return new_handle(raw(...))
  end
end

pmacs.lsp.request_completion = wrap_request(pmacs.lsp._request_completion_raw)
pmacs.lsp.request_hover = wrap_request(pmacs.lsp._request_hover_raw)
pmacs.lsp.request_signature_help = wrap_request(pmacs.lsp._request_signature_help_raw)
pmacs.lsp.request_definition = wrap_request(pmacs.lsp._request_definition_raw)
pmacs.lsp.request_formatting = wrap_request(pmacs.lsp._request_formatting_raw)
pmacs.lsp.request_references = wrap_request(pmacs.lsp._request_references_raw)
pmacs.lsp.request_declaration = wrap_request(pmacs.lsp._request_declaration_raw)
pmacs.lsp.request_type_definition = wrap_request(pmacs.lsp._request_type_definition_raw)
pmacs.lsp.request_implementation = wrap_request(pmacs.lsp._request_implementation_raw)
pmacs.lsp.request_document_symbol = wrap_request(pmacs.lsp._request_document_symbol_raw)
pmacs.lsp.request_workspace_symbol = wrap_request(pmacs.lsp._request_workspace_symbol_raw)
pmacs.lsp.request_document_highlight = wrap_request(pmacs.lsp._request_document_highlight_raw)
pmacs.lsp.request_rename = wrap_request(pmacs.lsp._request_rename_raw)
pmacs.lsp.request_prepare_rename = wrap_request(pmacs.lsp._request_prepare_rename_raw)
pmacs.lsp.request_code_action = wrap_request(pmacs.lsp._request_code_action_raw)
pmacs.lsp.request_execute_command = wrap_request(pmacs.lsp._request_execute_command_raw)
pmacs.lsp.request_inlay_hint = wrap_request(pmacs.lsp._request_inlay_hint_raw)
pmacs.lsp.request_semantic_tokens = wrap_request(pmacs.lsp._request_semantic_tokens_raw)
pmacs.lsp.request_semantic_tokens_range =
  wrap_request(pmacs.lsp._request_semantic_tokens_range_raw)
pmacs.lsp.request_semantic_tokens_delta =
  wrap_request(pmacs.lsp._request_semantic_tokens_delta_raw)

-- Render an `:await()` failure into a modeline-friendly reason.
-- `Handle:await()` raises `{ tag = "cancelled", ... }` when the
-- server went away mid-request (drain in `lsp.rs`) and
-- `{ tag = "failed", message = ... }` for a JSON-RPC error response;
-- a raw dispatch failure surfaces as a plain string.
-- E10v review 1's Low 2: servers the user restarted (`lsp.restart`),
-- keyed by `tostring(sid)`, until the new generation is initialized or
-- crashes. A request in flight at the restart is cancelled by it, and
-- that cancellation is the user's own act, not "server unavailable": it
-- says nothing, so the echo line keeps the restart's word.
local user_restarts = {}

local function lsp_await_error(err, sid)
  if type(err) == "table" then
    if err.tag == "cancelled" then
      if sid and user_restarts[tostring(sid)] then return nil end
      return "server unavailable (request cancelled)"
    elseif err.tag == "failed" then
      return err.message or "server error"
    end
    return tostring(err.tag or "error")
  end
  return tostring(err)
end

-- Say an `:await()` failure on the echo line, behind `prefix` ("LSP: "
-- unless given), unless it is a cancellation by the user's own restart.
local function say_await_error(sid, err, prefix)
  local why = lsp_await_error(err, sid)
  if why then pmacs.editor.set_status((prefix or "LSP: ") .. why) end
end

-- Cursor positioning ------------------------------------------------------
--
-- LSP positions are 0-based (line, character). The `character` field
-- crossing the wire is already converted to/from a pmacs byte offset
-- by the transport layer (`PositionEncoding` negotiation +
-- `char_to_byte`/`byte_to_char` in src/lsp.rs), so `col` here is a
-- byte offset, not a UTF-16 unit. The one residual: the walk below
-- steps `col` times with `move_right` (one codepoint per step), which
-- equals the byte offset only for single-byte-per-codepoint text —
-- multi-byte lines land the cursor short. Byte-accurate cursor
-- placement is the remaining position-encoding follow-up.

local function move_active_cursor_to(line, col)
  -- Walk via primitives so all overlay observers see the navigation.
  pmacs.editor.move_line_start()
  -- Move to row 0 first, then step down `line` rows.
  while pmacs.editor.cursor_line() > 0 do
    pmacs.editor.move_up()
  end
  for _ = 1, line do pmacs.editor.move_down() end
  -- E10v.5: `col` is a byte column (the manager converted it from the
  -- server's encoding), so it is placed as one, not walked as that many
  -- characters, which put the caret past every multi-byte character
  -- before it; clamped to the line's end, as LSP clamps a column.
  pmacs.editor.move_line_start()
  local start = pmacs.editor.cursor()
  pmacs.editor.move_line_end()
  local stop = pmacs.editor.cursor()
  pmacs.editor.goto_byte(start + math.min(col, stop - start))
end

-- Compute the byte offset of (line, col) within `text` where lines are
-- separated by `\n`. Used by `apply_text_edits` to map LSP coordinates
-- to byte positions on the rope.
local function byte_offset_for(text, line, col)
  if line == 0 then return col end
  local pos = 0
  local current_line = 0
  while current_line < line do
    local nl = text:find("\n", pos + 1, true)
    if not nl then return #text end
    pos = nl
    current_line = current_line + 1
  end
  return pos + col
end

-- Where a caret at byte `pos` stands once `resolved` has been applied
-- (E10a.3). The edits are ranges of the text the caret was read in and
-- do not overlap. One that ends at or before the caret moves it by what
-- the edit added or took, an insertion at the caret itself included, so
-- the caret follows its text as it does behind a typed letter. One that
-- holds the caret inside it --- a rename of the symbol the caret is on
-- --- keeps the caret's offset into the replacement, as far as the
-- replacement reaches. One that begins at the caret or after it leaves
-- it where it is.
local function carried_caret(pos, resolved)
  local at, shift = pos, 0
  for _, e in ipairs(resolved) do
    if e.stop <= pos then
      shift = shift + #e.text - (e.stop - e.start)
    elseif e.start < pos then
      at = e.start + math.min(pos - e.start, #e.text)
    end
  end
  return at + shift
end

-- Apply `resolved` (byte ranges of one text, sorted by start descending)
-- to `buf`, last first, so each leaves the offsets before it valid.
local function apply_resolved(buf, resolved)
  for _, e in ipairs(resolved) do
    if e.start == e.stop then
      buf:insert(e.start, e.text)
    elseif e.text == "" then
      buf:delete(e.start, e.stop)
    else
      buf:replace(e.start, e.stop, e.text)
    end
  end
end

-- E10v.6 (#535): `target`, when given, is the buffer the edits were
-- asked for. Shown in the window, it is edited there and the caret
-- carried as below; not shown, it is edited where it is and no window's
-- caret or view moves. Without it the edits are the shown buffer's, as a
-- workspace edit's are once `find_or_open` has shown the file.
local function apply_text_edits(edits, target)
  if not edits or #edits == 0 then return 0 end
  local shown = pmacs.window.buffer()
  local buf = target or shown
  if not buf then return 0 end
  if not shown or tostring(buf) ~= tostring(shown) then
    local text = buffer_text(buf)
    local resolved = {}
    for _, e in ipairs(edits) do
      table.insert(resolved, {
        start = byte_offset_for(text, e.start_line, e.start_col),
        stop  = byte_offset_for(text, e.end_line, e.end_col),
        text  = e.new_text,
      })
    end
    table.sort(resolved, function(a, b) return a.start > b.start end)
    -- E10v.7 (#536): one undo takes back all of them.
    buf:edit_group(function() apply_resolved(buf, resolved) end)
    return #resolved
  end
  local text = active_buffer_text()
  -- E10a.3: the caret of the window these edits are made in, and the
  -- row of that window it is on. A buffer edit moves no window's caret
  -- (the core clamps it to the buffer and no more), so without this an
  -- edit above the caret left it on other text: by the length of every
  -- edit before it after a format, and at the top after a rename.
  local caret = pmacs.editor.cursor()
  local row = math.max(0, pmacs.editor.cursor_line() - pmacs.editor.view_top())
  -- Resolve every edit against the *original* text, then sort by start
  -- byte descending so each replacement leaves earlier offsets valid.
  local resolved = {}
  for _, e in ipairs(edits) do
    table.insert(resolved, {
      start = byte_offset_for(text, e.start_line, e.start_col),
      stop  = byte_offset_for(text, e.end_line, e.end_col),
      text  = e.new_text,
    })
  end
  local landed = carried_caret(caret, resolved)
  table.sort(resolved, function(a, b) return a.start > b.start end)
  -- E10v.7 (#536): one undo takes back all of this buffer's edits, and
  -- puts the caret and the view back where they were before them.
  buf:edit_group(function() apply_resolved(buf, resolved) end,
    caret, pmacs.editor.view_top())
  -- The caret on its text, and on the row of the window it was on, so
  -- lines an edit added or took above it do not move what is read.
  pmacs.editor.goto_byte(landed)
  pmacs.editor.set_view_top(math.max(0, pmacs.editor.cursor_line() - row))
  return #resolved
end

-- T M4.5 L2/L4 — apply a parsed LSP `WorkspaceEdit` given as the
-- ordered op list `pmacs.rename.ops` / `code_action.edit` /
-- `_parse_workspace_edit` hand back: each entry is tagged `op` =
-- "edit" | "create" | "rename" | "delete". Order is the server's and
-- is honoured exactly, because the spec sequences ops (a `create`
-- must precede the `edit` that fills the new file).
--
-- Atomicity: a true cross-buffer/disk transaction is out of scope, so
-- the applier refuses to mutate *anything* unless every URI it
-- touches resolves to a real file path first (`path_for_uri`). An op
-- naming an `untitled:`/non-file document aborts the whole edit
-- cleanly, origin buffer untouched, rather than half-applying.
--
-- Text edits go through `apply_text_edits` (offsets resolved against
-- that buffer's *original* text, applied reverse-start) after
-- `find_or_open` makes the target active. Resource ops go through
-- `pmacs.buffer.apply_resource_op` (filesystem + buffer-registry
-- reconciliation). The buffer the user invoked from is restored last
-- (best-effort: it may itself have been renamed/deleted), on the
-- failure path as well as the success path. Returns
-- `edit_count, file_count, resource_op_count` on success, or
-- `nil, message, applied_op_count, execution_started` if the preflight
-- rejected the edit OR any op failed while executing. No exception
-- escapes this function (Q#RD7) — the three callers all handle
-- `nil, message` already, and a raise reaching them meant an unattended
-- server request went unanswered.
--
-- The third failure value is load-bearing, not decoration: Q#RD3
-- permits partial application, so `applied_op_count > 0` means earlier
-- plan items ARE still applied and no caller may say otherwise.
-- `execution_started` is independently load-bearing: a plan item can
-- mutate before it fails (multiple text edits are sequential, and a
-- resource primitive may have intermediate filesystem effects), so
-- zero fully-applied items does NOT prove that nothing was mutated.

-- True when `a` and `b` name the same path, or one lies beneath the
-- other. Component-aware, like the Rust side's `Path::starts_with`: a
-- raw string prefix would make `/tree` an ancestor of `/tree-sibling`.
--
-- Compare on the buffer registry's lexical canonical form, not the raw
-- decoded URI spelling. `file:///tree/./x` and `file:///tree/x` reach
-- the same filesystem entry; treating them as unrelated would judge a
-- later delete against the initial filesystem and fabricate NotFound
-- for an earlier create. This is deliberately lexical — resolving
-- symlinks would change filesystem identity and fail for a new path.
local function paths_related(a, b)
  a, b = pmacs.path.canonicalize(a), pmacs.path.canonicalize(b)
  if a == b then return true end
  if #a < #b then a, b = b, a end
  return a:sub(1, #b) == b and (b == "/" or a:sub(#b + 1, #b + 1) == "/")
end

local function apply_workspace_edit(ops)
  local plan = {}
  -- Paths an EARLIER op in this same batch creates, renames onto,
  -- renames away from, or removes. A delete whose target is related to
  -- one of them cannot be judged from the filesystem's *initial*
  -- state, which is the only state the plan loop can see.
  --
  -- Why defer rather than simulate. Q#RD3 already calls this check a
  -- FILTER, not a transaction, so declining to judge an op is within
  -- its contract; refusing a legal batch is not. Simulating instead
  -- would mean modelling filesystem presence AND the buffer registry's
  -- path bindings across create/rename/edit — the transaction Q#RD3
  -- declines to build — and a simulation that got it wrong would
  -- produce false `clear` verdicts, which is the dangerous direction.
  -- Deferring only forgoes the early, cheap report; the primitive's
  -- own four-phase guard is untouched and is what actually stands
  -- between a server and unsaved work.
  --
  -- `edit` ops are deliberately NOT in this set. An edit changes no
  -- path's existence; it can only dirty a buffer, i.e. only turn a
  -- plan-time `clear` into a primitive-time refusal. That is the
  -- under-refusal Q#RD3 documents and accepts, and adding edits here
  -- would merely delay a refusal that is already certain.
  local batch_changes = {}
  local function batch_will_change(path)
    for _, other in ipairs(batch_changes) do
      if paths_related(path, other) then return true end
    end
    return false
  end
  for _, op in ipairs(ops or {}) do
    if op.op == "edit" then
      if op.edits and #op.edits > 0 then
        local path = pmacs.lsp.path_for_uri(op.uri)
        if not path then
          return nil, "cannot resolve " .. tostring(op.uri), 0, false
        end
        plan[#plan + 1] = { kind = "edit", path = path, edits = op.edits }
      end
    elseif op.op == "create" then
      local path = pmacs.lsp.path_for_uri(op.uri)
      if not path then
        return nil, "cannot resolve " .. tostring(op.uri), 0, false
      end
      plan[#plan + 1] = {
        kind = "create", path = path,
        overwrite = op.overwrite, ignore_if_exists = op.ignore_if_exists,
      }
      batch_changes[#batch_changes + 1] = path
    elseif op.op == "rename" then
      local from = pmacs.lsp.path_for_uri(op.old_uri)
      local to = pmacs.lsp.path_for_uri(op.new_uri)
      if not from or not to then
        return nil, "cannot resolve rename " ..
          tostring(op.old_uri) .. " -> " .. tostring(op.new_uri), 0, false
      end
      plan[#plan + 1] = {
        kind = "rename", old_path = from, new_path = to,
        overwrite = op.overwrite, ignore_if_exists = op.ignore_if_exists,
      }
      batch_changes[#batch_changes + 1] = from
      batch_changes[#batch_changes + 1] = to
    elseif op.op == "delete" then
      local path = pmacs.lsp.path_for_uri(op.uri)
      if not path then
        return nil, "cannot resolve " .. tostring(op.uri), 0, false
      end
      -- Delete precondition check (Q#RD3). This is a FILTER, not a
      -- transaction. It catches, before anything in the batch is
      -- mutated: a plan-time modified or mid-edit buffer, a known
      -- missing target without `ignore_if_not_exists`, and a stat we
      -- could not answer.
      --
      -- What it deliberately does not catch: `documentChanges` are
      -- sequential, so an earlier text edit can dirty a clean buffer
      -- and an earlier rename can move a modified buffer into a later
      -- delete's subtree, both after this snapshot. The primitive then
      -- refuses mid-batch, leaving earlier ops applied. Reporting that
      -- honestly is Q#RD7's job, not this check's to prevent.
      --
      -- The verdict comes from the same Rust helper the primitive
      -- uses, so the two layers cannot disagree. `no-op` and `clear`
      -- both pass: rejecting `no-op` would refuse an op the primitive
      -- treats as doing nothing.
      --
      -- Skipped entirely when an earlier op in this batch can change
      -- this target (see `batch_changes`). Judging `delete X` against
      -- the initial filesystem when an earlier `create X` or
      -- `rename A -> X` has not run yet reports a NotFound that the
      -- batch itself was about to fix, and refuses a legal edit.
      if not batch_will_change(path) then
        local verdict = pmacs.buffer._delete_verdict {
          path = path,
          recursive = op.recursive,
          ignore_if_not_exists = op.ignore_if_not_exists,
        }
        if verdict.kind == "refuse" then
          return nil, verdict.message, 0, false
        end
      end
      plan[#plan + 1] = {
        kind = "delete", path = path,
        recursive = op.recursive, ignore_if_not_exists = op.ignore_if_not_exists,
      }
      batch_changes[#batch_changes + 1] = path
    end
  end
  if #plan == 0 then return 0, 0, 0 end
  -- G1 — capture the origin BUFFER, not its path. A path captured here
  -- is a plain Lua local, and no amount of reconciliation can reach an
  -- already-captured local: once the batch renames or deletes the active
  -- file, that string names something that is no longer there. The
  -- handle follows a rename for free, because the buffer is what moved.
  --
  -- The framing's G1 described the failure as a "phantom buffer" created
  -- by `resolve_target_buffer`'s NotFound arm. **That is not what
  -- happens on this path, and the wrong explanation is recorded here
  -- rather than left to be rediscovered.** `pmacs.buffer.find_or_open`
  -- calls `crate::file_io::load_file` directly and maps the error, so a
  -- missing path RAISES; the NotFound arm belongs to
  -- `EditorCore::resolve_target_buffer`, which serves
  -- `pmacs.window.display_file` and the startup/daemon target, not this
  -- binding. The real defect is quieter: `restore_origin` runs under a
  -- `pcall`, so the raise is swallowed and the user is left in whatever
  -- buffer the last applied op made active. And when the old path DOES
  -- still resolve -- a batch that deletes and then recreates it -- the
  -- fallback silently opens a file the user asked to delete.
  local origin_buf = pmacs.window.buffer()
  -- E10a.3: the caret's place in the window the edit was asked from.
  -- Every edit item below goes through `find_or_open`, which switches
  -- the window to the item's buffer, and a switch puts the caret and
  -- the view at the top even when the window already shows that
  -- buffer (`switch_active_buffer_for`); `restore_origin` switches
  -- again. So a rename left the caret at L1:C1 whichever file it
  -- edited. The place is carried here instead: seated again after each
  -- switch to the origin's buffer, moved by `apply_text_edits` across
  -- the edits made to that buffer, and read back.
  local origin_key = origin_buf and tostring(origin_buf)
  local origin = origin_buf and {
    caret = pmacs.editor.cursor(),
    row = math.max(0, pmacs.editor.cursor_line() - pmacs.editor.view_top()),
  }
  local function shows_origin()
    local now = pmacs.window.buffer()
    return origin ~= nil and now ~= nil and tostring(now) == origin_key
  end
  local function seat_origin_caret()
    if not shows_origin() then return end
    pmacs.editor.goto_byte(origin.caret)
    pmacs.editor.set_view_top(math.max(0, pmacs.editor.cursor_line() - origin.row))
  end
  local edit_total, files, res_ops = 0, 0, 0
  -- Plan items fully applied before a failure. Q#RD3 permits partial
  -- application, so this is what stops a caller claiming "nothing was
  -- mutated" when something was.
  local applied_ops = 0
  -- Return the user to where they invoked from. Runs on the FAILURE
  -- path too (Q#RD7): previously this ran only after a successful loop,
  -- so a mid-batch refusal stranded the user in whatever buffer the last
  -- applied op left active.
  --
  -- **No path fallback (G1).** If the origin buffer is gone — the batch
  -- deleted its file and reconciliation killed it — restore NOTHING.
  -- "Return the user somewhere plausible" is not worth re-opening a path
  -- the batch just destroyed, and when that path has been recreated the
  -- fallback would drop the user into a file they asked to delete.
  local function restore_origin()
    if not origin_buf then return end
    pcall(pmacs.window.switch_buffer, origin_buf)
    pcall(seat_origin_caret)
  end
  for _, item in ipairs(plan) do
    local ok, err
    if item.kind == "edit" then
      ok, err = pcall(function()
        pmacs.buffer.find_or_open(item.path)
        local in_origin = shows_origin()
        if in_origin then seat_origin_caret() end
        edit_total = edit_total + apply_text_edits(item.edits)
        if in_origin then origin.caret = pmacs.editor.cursor() end
        files = files + 1
      end)
    else
      -- Every failure becomes a value. The primitive raises for a
      -- refusal or an I/O error; converting here is what lets all
      -- three callers keep using the existing `nil, message` shape
      -- instead of each growing its own pcall.
      ok, err = pcall(pmacs.buffer.apply_resource_op, item)
      if ok then res_ops = res_ops + 1 end
    end
    if not ok then
      restore_origin()
      return nil, tostring(err), applied_ops, true
    end
    applied_ops = applied_ops + 1
  end
  restore_origin()
  return edit_total, files, res_ops
end

-- Render an `apply_workspace_edit` failure for a human or for a
-- server's `failureReason`. One renderer for both, so the two cannot
-- disagree about what happened.
--
-- Q#RD3 explicitly permits partial application: an earlier text edit
-- can apply and dirty a buffer before a later delete refuses. So
-- "nothing was mutated" is reserved for failures before execution.
-- `applied == 0` after execution began proves only that no whole plan
-- item finished; a multi-edit item or resource primitive can still
-- have changed state before its error.
local function workspace_edit_failure(message, applied, execution_started)
  applied = applied or 0
  if applied > 0 then
    return string.format(
      "failed after %d operation%s completed — those earlier changes remain " ..
      "applied; the failing operation may also have changed state: %s",
      applied, (applied == 1 and "" or "s"), tostring(message))
  end
  if execution_started then
    return "failed during the first operation — it may have changed state " ..
      "before failing: " .. tostring(message)
  end
  return "aborted, nothing was mutated: " .. tostring(message)
end

-- Re-pull a per-`(server, uri)` store for every buffer attached to
-- `sid`. Fire-and-forget: the response absorbs into its store via the
-- request's route, exactly like the explicit command path — no await
-- needed. `request_fn(sid, uri)` issues the re-pull.
-- E10v.3 (#355): a restarted generation is sent every document attached
-- to its server, with each buffer's current text, unsaved edits and all.
-- `start_generation` dropped the dead generation's documents and
-- `attach_buffer` returns a live server's attachment as it is, so nothing
-- else sends them. Called on the `restarting` event, while the new process
-- is starting: the manager holds each `didOpen` and replays it right after
-- `initialized`, before it will send any request, so no request about a
-- document reaches the new server ahead of the document. A killed buffer's
-- record (nothing detaches one at a kill) reads no text and is skipped.
-- Whether to reopen into a server the document crashed is the restart
-- bound's answer: it is, and three crashes in a row stop it (E10v.2).
local function reopen_attachments(sid)
  for key, rec in pairs(attachments) do
    if rec.server == sid and rec.uri then
      local ok_t, text = pcall(buffer_text, rec.buffer)
      if ok_t and type(text) == "string" then
        -- The didOpen carries the whole text; changes not yet sent are in it.
        pending_did_change[key] = nil
        -- Numbered past the versions the server's earlier generations
        -- were sent (E10v fix round 1), the number the manager answers.
        local ok_open, opened = pcall(pmacs.lsp.did_open, sid, rec.uri, 1, text)
        if ok_open and type(opened) == "number" then rec.version = opened end
        local ok_mod, modified = pcall(function() return rec.buffer:is_modified() end)
        if ok_mod and modified then
          pcall(pmacs.lsp._document_off_disk, sid, rec.uri)
        end
      end
    end
  end
end

local function repull_for_attachments(sid, request_fn)
  for _, rec in pairs(attachments) do
    if rec.server == sid and rec.uri then
      -- Server-initiated repulls (diagnostics refresh, semantic
      -- tokens refresh) must also see the latest text first.
      flush_did_change_for(rec)
      pcall(request_fn, sid, rec.uri, rec)
    end
  end
end

-- T M4.5 / issue #233 D3 — workspace file watching
-- (workspace/didChangeWatchedFiles).
--
-- Servers register watchers dynamically via client/registerCapability.
-- pmacs has no kernel file-watch, so watching is a polling
-- snapshot-diff — but scheduled, not slept (D3 framing, approved
-- 2026-08-11): one SCAN GROUP per (server, base) owns a retained
-- { relpath = sig } snapshot, and a single `process.after-tick`
-- subscription drives every group's cadence off
-- `pmacs.editor.monotonic_ms` (autosave's Q#AS2 idiom). Waiting
-- allocates no job and holds no pool thread; a due group runs ONE
-- `pmacs.fs.walk_tree` job for the whole tree (less `.git` and
-- `target`, quiet on the indicator; #279), diffs in Lua, and
-- routes per-file created/changed/deleted FileEvents through each
-- member watcher's glob and WatchKind mask, deduped into one
-- notification. Quiet scans back the interval off to a cap; any
-- change resets it. Groups retire when their last member leaves or
-- their server dies, cancelling an in-flight walk cooperatively.

local FILE_WATCH_INTERVAL_MS = 250
local FILE_WATCH_BACKOFF_CAP_MS = 4000

-- #279: the walk lists these directories and does not enter them,
-- wherever they sit under the base. `.git` was two thirds of what the
-- walk visited on this repository (1012 of 1578 entries) and `target/`
-- is cargo's build output, unbounded and never a watched subject;
-- rust-analyzer's globs (`**/*.rs`, `**/Cargo.toml`, `**/Cargo.lock`)
-- ask about neither. The walk is also dispatched `quiet`, so the
-- activity indicator does not announce the editor's own cadence as
-- the user's work. A kernel watch is the issue's next step.
local FILE_WATCH_PRUNE = { ".git", "target" }

-- file_watchers[tostring(sid)][registrationId] = list of watch records
-- ({ cancelled, form = "relative"|"absolute", kind_mask, match_subject,
--    baseline_epoch, group }), one per glob watcher. `baseline_epoch`
-- is nil until the first snapshot whose WALK STARTED after the record
-- joined its group — the registration-epoch rule that keeps a joiner
-- from receiving events for files that predate it.
local file_watchers = {}

-- WatchKind is a bitmask (Create=1, Change=2, Delete=4); test it
-- arithmetically so this stays valid under luajit (no 5.3 `&`).
local function kind_has(mask, bit)
  return mask % (bit * 2) >= bit
end

-- Expand `{a,b}` alternations into brace-free globs (nested handled
-- by recursing the remainder; unbalanced braces left literal).
local function expand_braces(glob)
  local open = glob:find("{", 1, true)
  if not open then return { glob } end
  local depth, close = 0, nil
  for i = open, #glob do
    local c = glob:sub(i, i)
    if c == "{" then
      depth = depth + 1
    elseif c == "}" then
      depth = depth - 1
      if depth == 0 then
        close = i
        break
      end
    end
  end
  if not close then return { glob } end
  local prefix, body, suffix =
    glob:sub(1, open - 1), glob:sub(open + 1, close - 1), glob:sub(close + 1)
  local parts, d2, start = {}, 0, 1
  for i = 1, #body do
    local c = body:sub(i, i)
    if c == "{" then
      d2 = d2 + 1
    elseif c == "}" then
      d2 = d2 - 1
    elseif c == "," and d2 == 0 then
      parts[#parts + 1] = body:sub(start, i - 1)
      start = i + 1
    end
  end
  parts[#parts + 1] = body:sub(start)
  local out = {}
  for _, alt in ipairs(parts) do
    for _, tail in ipairs(expand_braces(suffix)) do
      out[#out + 1] = prefix .. alt .. tail
    end
  end
  return out
end

-- Translate one brace-free glob to an anchored Lua pattern.
local function glob_one_to_pattern(glob)
  local p, i, n = "^", 1, #glob
  while i <= n do
    local c = glob:sub(i, i)
    if c == "*" then
      if glob:sub(i + 1, i + 1) == "*" then
        -- Lua patterns can't quantify a group, so `**/` (zero+ path
        -- segments) becomes the lazy `.-` (`.` spans `/`); a bare
        -- `**` becomes `.*`.
        if glob:sub(i + 2, i + 2) == "/" then
          p, i = p .. ".-", i + 3
        else
          p, i = p .. ".*", i + 2
        end
      else
        p, i = p .. "[^/]*", i + 1
      end
    elseif c == "?" then
      p, i = p .. "[^/]", i + 1
    elseif c == "[" then
      local j = i + 1
      if glob:sub(j, j) == "!" then j = j + 1 end
      if glob:sub(j, j) == "]" then j = j + 1 end
      while j <= n and glob:sub(j, j) ~= "]" do j = j + 1 end
      local cls = glob:sub(i + 1, j - 1):gsub("^!", "^")
      p, i = p .. "[" .. cls .. "]", j + 1
    else
      if c:match("[%(%)%.%%%+%-%^%$%[%]%*%?]") then
        p = p .. "%" .. c
      else
        p = p .. c
      end
      i = i + 1
    end
  end
  return p .. "$"
end

local function glob_matcher(glob)
  local pats = {}
  for _, g in ipairs(expand_braces(glob)) do
    pats[#pats + 1] = glob_one_to_pattern(g)
  end
  return function(rel)
    for _, pat in ipairs(pats) do
      if rel:match(pat) then return true end
    end
    return false
  end
end

local FC_CREATED, FC_CHANGED, FC_DELETED = 1, 2, 3

-- Join a base-relative path under its base. The filesystem root is
-- special-cased the way `dired`'s handler already spells it (the
-- `(dir == "/") and "" or dir` idiom): a naive `base .. "/" .. rel`
-- at `/` yields `//path` — the implementation-defined POSIX spelling
-- — and `file:////path` once a URI wraps it.
local function join_under(base, rel)
  if base == "/" then return "/" .. rel end
  return base .. "/" .. rel
end

-- Build a record's match predicate over a base-RELATIVE path. Per LSP
-- (and #234's P1 review), a plain-string glob matches the file's
-- ABSOLUTE path while a RelativePattern's pattern is relative to its
-- base — the record's `form` picks the subject; the walk itself is
-- always relative.
local function make_matcher(base, pat, form)
  local match_glob = glob_matcher(pat)
  if form == "absolute" then
    return function(rel)
      return match_glob(join_under(base, rel))
    end
  end
  return match_glob
end

-- The event URI for one change, as `finish_group_scan` emits it. A
-- named function rather than an inline concat so the root-boundary
-- witness can drive the PRODUCTION construction at base "/" — a base
-- no fixture can walk for real.
local function watch_change_uri(base, rel)
  return file_uri_for(join_under(base, rel))
end

-- Exposed for the root-boundary witness (the `_deliver_status`
-- pattern): the exact functions the watcher matches subjects and
-- builds URIs with. Test-only by convention; production never reads
-- them back.
pmacs.lsp._watch_matcher_for_tests = make_matcher
pmacs.lsp._watch_change_uri_for_tests = watch_change_uri

-- scan_groups[skey .. "\0" .. base] = one scan group per
-- (server, base): the shared snapshot, the members it serves, and the
-- D3 state machine — single-flight (`in_flight`), completion-advanced
-- deadlines (`next_scan_at`), a scan `generation` that rejects stale
-- completions, `rescan_queued` for joins landing mid-walk, the
-- backoff `interval`, and the `failure_reported` dedup latch.
local scan_groups = {}

local function group_key(skey, base)
  return skey .. "\0" .. base
end

-- Retire a group: forget it and cancel any in-flight walk
-- cooperatively. The walk's completion is then rejected by the
-- identity/generation check in `finish_group_scan`, so a retired
-- group's state can never be written again.
local function retire_group(group)
  scan_groups[group.key] = nil
  if group.in_flight and group.in_flight.handle then
    pcall(function()
      group.in_flight.handle:cancel()
    end)
  end
end

-- One scan's completion. `scan_members` is the membership captured at
-- scan START — a watcher joining mid-walk is not in it and waits for
-- its queued baseline scan. Three disjoint arms (framing round 3):
-- stale/retired, live non-success, success.
local function finish_group_scan(group, gen, scan_members, ok, result)
  -- Stale/retired arm: the group was retired (or superseded under the
  -- same key) while the walk was parked. Nothing here may touch a
  -- successor's state — #234's P2 recheck, applied at group scope.
  if scan_groups[group.key] ~= group then return end
  if not group.in_flight or group.in_flight.generation ~= gen then return end
  group.in_flight = nil
  local now = pmacs.editor.monotonic_ms()

  if not ok then
    -- Live non-success arm: no snapshot, no epoch, no emit; the prior
    -- snapshot and backoff interval survive. A queued join still gets
    -- its immediate baseline attempt; otherwise reschedule normally.
    -- `Handle:await()` raises { tag = "cancelled" } (R45) for the
    -- intentional `workers.cancel-at-point` outcome, which stays
    -- quiet; a failure is reported once per distinct message until a
    -- success clears the latch.
    local tag = type(result) == "table" and result.tag or nil
    if tag ~= "cancelled" then
      local msg = type(result) == "table"
          and tostring(result.message or result.tag)
        or tostring(result)
      if group.failure_reported ~= msg then
        group.failure_reported = msg
        local report = "lsp: file watch scan failed for " .. group.base .. ": " .. msg
        pmacs.error(report)
        pcall(pmacs.editor.set_status, report)
      end
    end
    if group.rescan_queued then
      group.rescan_queued = false
      group.next_scan_at = now
    else
      group.next_scan_at = now + group.interval
    end
    return
  end

  -- Success arm.
  group.failure_reported = nil
  local cur = {}
  for _, e in ipairs(result) do
    if e.kind ~= "dir" then
      cur[e.name] = table.concat({
        tostring(e.size), tostring(e.mtime),
        tostring(e.mtime_nsec), tostring(e.kind),
      }, "|")
    end
  end

  -- The seam that makes cancel-during-scan WITNESSABLE (#234's P2
  -- device, per member): the race is a cancel landing while the walk
  -- job is out, which no arrangement of real timing produces on
  -- demand. Unset in production. Handed the snapshot so a test can
  -- cancel on THE SCAN THAT OBSERVED a given change; the delivery
  -- loop below rechecks `cancelled` per member.
  if pmacs.lsp._after_scan_for_tests then
    for _, m in ipairs(scan_members) do
      pcall(pmacs.lsp._after_scan_for_tests, m, cur)
    end
  end

  local changes = {}
  local prev = group.snapshot
  if prev then
    -- Diff once; route per member. `bit` is the WatchKind the event
    -- needs (Create=1, Change=2, Delete=4).
    local diff = {}
    for rel, sig in pairs(cur) do
      local was = prev[rel]
      if was == nil then
        diff[#diff + 1] = { rel = rel, type = FC_CREATED, bit = 1 }
      elseif was ~= sig then
        diff[#diff + 1] = { rel = rel, type = FC_CHANGED, bit = 2 }
      end
    end
    for rel in pairs(prev) do
      if cur[rel] == nil then
        diff[#diff + 1] = { rel = rel, type = FC_DELETED, bit = 4 }
      end
    end
    -- A member delivers only with a baseline (the registration-epoch
    -- rule: no events for files that predate the join) and only while
    -- uncancelled. Changes are deduped by (path, type) into the
    -- server's single notification.
    local emitted = {}
    for _, m in ipairs(scan_members) do
      if not m.cancelled and m.baseline_epoch ~= nil then
        for _, d in ipairs(diff) do
          if kind_has(m.kind_mask, d.bit) and m.match_subject(d.rel) then
            local key = d.type .. " " .. d.rel
            if not emitted[key] then
              emitted[key] = true
              changes[#changes + 1] = {
                uri = watch_change_uri(group.base, d.rel),
                type = d.type,
              }
            end
          end
        end
      end
    end
  end

  group.snapshot = cur
  group.epoch = group.epoch + 1
  -- Baseline assignment: exactly the members captured at scan start
  -- with no baseline yet — for them this walk is the first one that
  -- STARTED after their join.
  for _, m in ipairs(scan_members) do
    if not m.cancelled and m.baseline_epoch == nil then
      m.baseline_epoch = group.epoch
    end
  end

  if #changes > 0 then
    pcall(pmacs.lsp.did_change_watched_files, group.sid, changes)
    group.interval = FILE_WATCH_INTERVAL_MS
  else
    -- A quiet scan backs off toward the cap; waiting costs nothing
    -- under the after-tick cadence, so this bounds scan frequency,
    -- not sleep-job length (there are no sleeps).
    group.interval = math.min(group.interval * 2, FILE_WATCH_BACKOFF_CAP_MS)
  end

  -- Sweep members cancelled outside cancel_watch_records (the seam,
  -- or a supersede that raced the walk); an empty group retires.
  local live = {}
  for _, m in ipairs(group.members) do
    if not m.cancelled then live[#live + 1] = m end
  end
  group.members = live
  if #group.members == 0 then
    retire_group(group)
    return
  end

  if group.rescan_queued then
    group.rescan_queued = false
    group.next_scan_at = now
  else
    group.next_scan_at = now + group.interval
  end
end

-- Start one walk for `group`. Single-flight is the caller's contract
-- (the tick skips in-flight groups; joins queue instead) — this only
-- stamps the generation and captures the delivery membership.
local function start_group_scan(group)
  group.generation = group.generation + 1
  local gen = group.generation
  local scan_members = {}
  for i, m in ipairs(group.members) do
    scan_members[i] = m
  end
  local handle = pmacs.fs.walk_tree(group.base,
    { prune = FILE_WATCH_PRUNE, quiet = true })
  group.in_flight = {
    generation = gen,
    started_at = pmacs.editor.monotonic_ms(),
    handle = handle,
  }
  pmacs.async(function()
    local ok, result = pcall(function()
      return handle:await()
    end)
    finish_group_scan(group, gen, scan_members, ok, result)
  end)
end

-- The cadence (D3 framing; autosave's Q#AS2 idiom). One after-tick
-- subscription drives every group: a clock read and a compare per
-- frame, no job and no pool thread while waiting. Installed once and
-- guarded rather than removed, because `pmacs.hook.remove` does not
-- exist (the P3 gap).
local watch_tick_installed = false
local function ensure_watch_tick()
  if watch_tick_installed then return end
  watch_tick_installed = true
  pmacs.hook.add("process.after-tick", function()
    if next(scan_groups) == nil then return end
    local now = pmacs.editor.monotonic_ms()
    for _, group in pairs(scan_groups) do
      if not server_is_live(group.sid) then
        retire_group(group)
      elseif not group.in_flight and now >= group.next_scan_at then
        start_group_scan(group)
      end
    end
  end)
end

-- Join `record` to its (server, base) group, creating the group on
-- first use. Joins WAKE the group (framing round 2): the deadline
-- pulls to now, or — mid-walk — exactly one immediate follow-up scan
-- is queued, so a joiner's baseline is at most the current walk's
-- remainder plus one walk away, never a backoff cap. The
-- join-triggered scan does not reset the backoff curve; only observed
-- changes do.
local function join_group(sid, skey, base, record)
  ensure_watch_tick()
  local key = group_key(skey, base)
  local group = scan_groups[key]
  if not group then
    group = {
      key = key,
      sid = sid,
      skey = skey,
      base = base,
      members = {},
      snapshot = nil,
      epoch = 0,
      generation = 0,
      in_flight = nil,
      rescan_queued = false,
      next_scan_at = 0,
      interval = FILE_WATCH_INTERVAL_MS,
      failure_reported = nil,
    }
    scan_groups[key] = group
  end
  group.members[#group.members + 1] = record
  record.group = group
  if group.in_flight then
    group.rescan_queued = true
  else
    group.next_scan_at = 0
  end
end

-- The workspace directory the registering server actually serves
-- (Q#D3-3): its spec `root_uri` — verbatim, nil when the server never
-- asked for a root — then its `cwd`. Configured roots and custom
-- resolvers (texlab's Q#LX2) are already folded into the spec, which
-- is why this must NOT be a fresh `pmacs.project.detect`.
local function server_workspace_dir(sid)
  local skey = tostring(sid)
  local ok, rows = pcall(pmacs.lsp.list)
  if not ok then return nil end
  for _, row in ipairs(rows) do
    if tostring(row.id) == skey then
      if row.root_uri then
        local p = pmacs.lsp.path_for_uri(row.root_uri)
        if p then return p end
      end
      if row.cwd then return row.cwd end
      return nil
    end
  end
  return nil
end

-- Resolve a GlobPattern (string | { baseUri, pattern }) to
-- (base_dir, pattern, form). The form must travel with the pair: a
-- RelativePattern's pattern is relative to its baseUri, and dropping
-- that distinction is what made absolute server globs unable to match
-- anything. A bare string with no base falls back to the directory of
-- an attached file on `sid` (best effort).
--
-- THE FORM COMES FROM THE PATTERN, NOT FROM THE UNION ARM (review P1).
-- The first fix for #233 returned `"absolute"` for every string, which
-- is a different bug wearing the same shape: LSP 3.17 defines `Pattern`
-- relative to a base path, and VS Code treats a string watcher as
-- applying across workspace folders, so a bare `*.txt` is a VALID
-- relative pattern. Classifying it absolute matched it against
-- `<base>/foo.txt`, which `^[^/]*%.txt$` can never match --- so that
-- fix silently broke a case that worked before it. A leading `/` is
-- what makes a pattern absolute; the arm it arrived in is not.
local function resolve_watcher(sid, gp)
  if type(gp) == "table" and gp.baseUri then
    return pmacs.lsp.path_for_uri(gp.baseUri), gp.pattern or "**", "relative"
  end
  if type(gp) == "string" then
    local form = (gp:sub(1, 1) == "/") and "absolute" or "relative"
    -- Q#D3-3: the server's own workspace first. The
    -- attachment-directory guess remains only for a server with
    -- neither root_uri nor cwd — and even there it must be
    -- DETERMINISTIC (review blocker): `pairs` order is hash order, so
    -- the fallback takes the lexicographically smallest attachment
    -- directory rather than whichever record iteration yields first.
    -- REACHABLE, not defensive (review round 2 corrected round 1's
    -- "unreachable" claim here): `pmacs.lsp.spawn` accepts a spec
    -- with neither field, and for a MARKERLESS file `ensure_server`
    -- adopts such a live server because its `root_uri` and the
    -- attach's `key_uri` are both nil — after which any number of
    -- buffers in different directories can attach to it.
    local dir = server_workspace_dir(sid)
    if dir then return dir, gp, form end
    local fallback = nil
    for _, rec in pairs(attachments) do
      if rec.server == sid and rec.uri then
        local p = pmacs.lsp.path_for_uri(rec.uri)
        local d = p and p:match("^(.*)/[^/]*$")
        -- A file at the filesystem root leaves the capture empty.
        if d == "" then d = "/" end
        if d and (fallback == nil or d < fallback) then fallback = d end
      end
    end
    if fallback then return fallback, gp, form end
  end
  return nil, nil, nil
end

-- Cancel records and leave their groups; a group losing its last
-- member retires (its in-flight walk cancelled cooperatively).
local function cancel_watch_records(recs)
  for _, r in ipairs(recs or {}) do
    r.cancelled = true
    local group = r.group
    if group then
      r.group = nil
      for i, m in ipairs(group.members) do
        if m == r then
          table.remove(group.members, i)
          break
        end
      end
      if #group.members == 0 then retire_group(group) end
    end
  end
end

local function register_file_watchers(sid, registrations)
  local skey = tostring(sid)
  file_watchers[skey] = file_watchers[skey] or {}
  for _, reg in ipairs(registrations or {}) do
    if reg.method == "workspace/didChangeWatchedFiles" then
      local outgoing = file_watchers[skey][reg.id]
      local recs = {}
      for _, w in ipairs((reg.registerOptions or {}).watchers or {}) do
        local base, pat, form = resolve_watcher(sid, w.globPattern)
        if base and pat then
          local r = {
            cancelled = false,
            form = form,
            kind_mask = w.kind or 7,
            match_subject = make_matcher(base, pat, form),
            baseline_epoch = nil,
          }
          recs[#recs + 1] = r
          join_group(sid, skey, base, r)
        end
      end
      -- Re-registering a live id supersedes it (rust-analyzer does
      -- this, #234's D2). The successors joined FIRST, so a same-base
      -- group stays alive across the hand-over — its in-flight walk
      -- is not torn down, and the joiners already queued their
      -- baseline. An id whose successors watch a different base still
      -- retires the old group when its last member leaves here.
      cancel_watch_records(outgoing)
      file_watchers[skey][reg.id] = recs
    end
  end
end

local function unregister_file_watchers(sid, unregs)
  local byid = file_watchers[tostring(sid)]
  if not byid then return end
  for _, u in ipairs(unregs or {}) do
    if u.method == "workspace/didChangeWatchedFiles" and byid[u.id] then
      cancel_watch_records(byid[u.id])
      byid[u.id] = nil
    end
  end
end

-- #558: a server is asked to format only if it says it formats, in its
-- `initialize` answer (`documentFormattingProvider`) or by a later
-- `client/registerCapability` for `textDocument/formatting`. The client
-- declares `formatting.dynamicRegistration = false` (src/lsp.rs), so a
-- server that follows the spec does not register; one that does anyway
-- is believed. The declaration stays false on purpose: Red Hat's
-- `yaml-language-server` 1.24.0 advertises formatting statically only
-- to a client that cannot register it. Its 1.15.0 (CI's pin) never
-- advertises it, and registers it only for a client declaring
-- `rangeFormatting.dynamicRegistration` (src/lsp.rs declares it) with
-- `yaml.format.enable` set, which the default YAML config sets below.
--
-- formatting_registrations[tostring(sid)][registration id] = the
-- registration's `documentSelector`, or false for none. A generation's
-- registrations end with it: the table is cleared at `initialized` and
-- at `crashed`.
local formatting_registrations = {}

local function register_formatting(sid, registrations)
  for _, reg in ipairs(registrations or {}) do
    if reg.method == "textDocument/formatting" then
      local skey = tostring(sid)
      formatting_registrations[skey] = formatting_registrations[skey] or {}
      local sel = reg.registerOptions and reg.registerOptions.documentSelector
      formatting_registrations[skey][tostring(reg.id)] = sel or false
    end
  end
end

local function unregister_formatting(sid, unregs)
  local byid = formatting_registrations[tostring(sid)]
  if not byid then return end
  for _, u in ipairs(unregs or {}) do
    if u.method == "textDocument/formatting" then
      byid[tostring(u.id)] = nil
    end
  end
end

-- Whether a registration's `documentSelector` takes the attachment's
-- document: a filter's `language` against the buffer's language, its
-- `scheme` against `file`, its `pattern` (a glob string) against the
-- buffer's path. A pattern in another shape is taken as matching: the
-- server said it formats something, and asking costs one answer.
local function selector_admits(sel, rec)
  if type(sel) ~= "table" then return true end
  for _, f in ipairs(sel) do
    if type(f) == "string" then
      if f == rec.language then return true end
    elseif type(f) == "table" then
      local ok = (f.language == nil or f.language == rec.language)
        and (f.scheme == nil or f.scheme == "file")
      if ok and type(f.pattern) == "string" then
        local got, path = pcall(function() return rec.buffer:path() end)
        ok = got and type(path) == "string" and glob_matcher(f.pattern)(path)
      end
      if ok then return true end
    end
  end
  return false
end

-- Whether the server behind `rec` formats `rec`'s document: true or
-- false, or nil while it has not answered `initialize`, when what it
-- offers is not known and a request takes the path it always took (the
-- manager refuses it, "not ready for requests", and that is said).
local function server_formats(rec)
  local ok, caps = pcall(pmacs.lsp.capabilities, rec.server)
  if not ok or type(caps) ~= "table" then return nil end
  local p = caps.documentFormattingProvider
  if p ~= nil and p ~= false then return true end
  for _, sel in pairs(formatting_registrations[tostring(rec.server)] or {}) do
    if selector_admits(sel, rec) then return true end
  end
  return false
end

-- A server's label as `pmacs.lsp.list()` gives it (`default-python`).
local function server_label(sid)
  local ok, rows = pcall(pmacs.lsp.list)
  if ok and rows then
    for _, info in ipairs(rows) do
      if tostring(info.id) == tostring(sid) then return info.label or tostring(sid) end
    end
  end
  return tostring(sid)
end

-- T M4.5 — server→client request pump.
--
-- Some server→client *requests* are surfaced by the manager as a
-- `request` event on the server's event stream (the same "expose the
-- request to the consumer" path as `workspace/configuration`, minus a
-- built-in answer). Each async tick we drain attachment servers'
-- events and handle:
--
--   * `workspace/applyEdit` (L3) — apply the edit through the shared
--     applier, reply `{ applied }`. After a code action's
--     `executeCommand`, servers (rust-analyzer, gopls, …) deliver the
--     actual change this way.
--   * `workspace/inlayHint/refresh` /
--     `workspace/semanticTokens/refresh` — the server signals its
--     cached hints/tokens are stale; reply `null` and re-pull that
--     family for every attached document so the matching store
--     (`pmacs.inlay_hint` / `pmacs.semantic_tokens`) stays fresh.
--   * `client/registerCapability` / `client/unregisterCapability` —
--     join/leave the file-watch scan groups for any
--     `workspace/didChangeWatchedFiles` registration; reply `null`.
--
-- Only servers in `attachments` are drained, so a test (or package)
-- that owns its own directly-spawned server and reads its events
-- itself is unaffected. Server ids are snapshotted before the loop
-- because `apply_workspace_edit` → `find_or_open` can attach a new
-- buffer mid-iteration (mutating `attachments`).
-- Server-originated notification / response seams (framing Q#LN9) -------
--
-- Before this, `handle_server_requests` handled five `request` methods
-- and `initialized`, and dropped every `notification` and `response` on
-- the floor. Dropping responses made `pmacs.lsp.send_request` a
-- write-only API from Lua: the reply was drained and discarded, so
-- nothing outside Rust's typed stores could ever consume one.
--
-- Both seams route through the *existing* drain. A second
-- `events_take` caller would steal events from this one — `take_events`
-- removes the queue — so any new consumer must extend this loop rather
-- than open its own.
--
-- method -> array of subscriber fns. Persistent; `pmacs.hook` has no
-- `remove` and neither does this, deliberately matching it.
local notification_subs = {}
-- tostring(sid) -> { [request_id] = { fn = fn, attempt = n } }. One-shot.
local pending_responses = {}

local function report_subscriber_error(what, err)
  local msg = string.format("LSP: %s subscriber failed: %s", what,
    tostring(err))
  -- COHERENCE §1.2: a pcall around background wiring must report, not
  -- discard. Both channels: the status line for the moment, and
  -- `pmacs.error` (E5.1) for the durable trace in `*errors*`.
  pcall(pmacs.editor.set_status, msg)
  pmacs.error(msg)
end

-- Current spawn attempt for `sid`, or nil if the manager has forgotten
-- it. A restart reuses the sid but bumps the attempt, which is how a
-- pending one-shot tells "my server is still here" from "my server died
-- and a new generation took its id".
local function server_attempt(sid)
  local skey = tostring(sid)
  for _, info in ipairs(pmacs.lsp.list()) do
    if tostring(info.id) == skey then
      return info.attempt or 0
    end
  end
  return nil
end

-- fn(sid, params); persistent, fires for every server.
function pmacs.lsp.on_notification(method, fn)
  if type(method) ~= "string" or type(fn) ~= "function" then
    error("pmacs.lsp.on_notification(method, fn): want string, function")
  end
  local subs = notification_subs[method]
  if not subs then
    subs = {}
    notification_subs[method] = subs
  end
  subs[#subs + 1] = fn
end

-- E7c.4: `window/showMessage` is the server asking for the user's
-- eyes (a refused config, a failed build script); an error or a
-- warning goes on the status line with the server's label, and every
-- level is in `*lsp*` from the tracker. Until now it reached nothing.
pmacs.lsp.on_notification("window/showMessage", function(sid, params)
  if type(params) ~= "table" or type(params.message) ~= "string" then return end
  local kind = params.type
  if kind ~= 1 and kind ~= 2 then return end
  local label = tostring(sid)
  local ok, rows = pcall(pmacs.lsp.list)
  if ok and rows then
    for _, info in ipairs(rows) do
      if tostring(info.id) == label then label = info.label or label end
    end
  end
  local first = params.message:match("^[^\n]*")
  pmacs.editor.set_status(string.format("LSP: %s says: %s", tostring(label), first))
end)

-- E7c.1: a `$/progress` begin on the flycheck token from a server
-- after a save is the check the save asked for; the retry stands down
-- for that server's attachments. A begin on any other token --- a
-- workspace reload, cache priming --- leaves the watch armed (the
-- owner's ruling at C7c fix round 3).
pmacs.lsp.on_notification("$/progress", function(sid, params)
  if type(params) ~= "table" then return end
  local value = params.value
  if type(value) ~= "table" or value.kind ~= "begin" then return end
  if not is_flycheck_token(params.token) then return end
  for rec in pairs(save_watches) do
    if rec.server == sid then save_watches[rec] = nil end
  end
end)

-- fn(result, err); ONE-SHOT, keyed to the exact request.
-- `request_id` is what `pmacs.lsp.send_request` returned.
--
-- **Register only against a server with an attached buffer.** The drain
-- that delivers replies visits only sids present in `attachments`, so a
-- one-shot on an unattached server will not fire on its reply — the
-- reply sits in that server's queue and the handler is invoked only when
-- the purge below decides the server is gone. That is fire-on-death, not
-- fire-on-reply, and it looks exactly like a hung request while
-- debugging. The attach path is the ordinary way to get a sid; a
-- hand-spawned one from `init.lua` is the case to watch.
function pmacs.lsp.on_response(sid, request_id, fn)
  if not sid or type(request_id) ~= "number" or type(fn) ~= "function" then
    error("pmacs.lsp.on_response(sid, request_id, fn): want sid, number, function")
  end
  local skey = tostring(sid)
  local pend = pending_responses[skey]
  if not pend then
    pend = {}
    pending_responses[skey] = pend
  end
  -- The attempt is captured at registration so a restart under the same
  -- sid purges this entry rather than leaving it waiting on a reply the
  -- dead generation was going to send.
  pend[request_id] = { fn = fn, attempt = server_attempt(sid) or 0 }
end

local function dispatch_notification(sid, ev)
  local subs = notification_subs[ev.method]
  if not subs then return end
  -- Length captured up front: a subscriber that registers another one
  -- must not be able to extend the list being walked.
  local n = #subs
  for i = 1, n do
    local ok, err = pcall(subs[i], sid, ev.params)
    if not ok then
      report_subscriber_error("notification " .. tostring(ev.method), err)
    end
  end
end

-- The codes that mean pmacs sent something the server could not take
-- (JSON-RPC 2.0's client-side errors), by the owner's ruling at C7b
-- fix round 1 --- "Degraded means the server failed". The tracker in
-- `src/lsp_status.rs` moves the kind only on `-32603` and the server
-- range `-32099..-32000`; these three are the client's own mistake and
-- are reported through `pmacs.error` into `*errors*`, with the method
-- and the code, so a wrong request is seen where every other pmacs
-- error is seen and the modeline says nothing about it. The retry
-- codes (`-32800`, `-32801`) stay silent (E6d.2); every other code
-- lists in `*lsp*` alone.
local CLIENT_ERROR_NAMES = {
  [-32600] = "InvalidRequest",
  [-32601] = "MethodNotFound",
  [-32602] = "InvalidParams",
}

local function report_client_error(sid, ev)
  local err = ev.error
  local name = err and CLIENT_ERROR_NAMES[err.code]
  if not name then return end
  local label = tostring(sid)
  local ok, rows = pcall(pmacs.lsp.list)
  if ok and rows then
    for _, info in ipairs(rows) do
      if tostring(info.id) == label then label = info.label or label end
    end
  end
  -- An explicit label: this runs under the drain's `pcall`, and the
  -- default label would name that C frame rather than this file.
  pmacs.error(string.format(
    "LSP: %s refused %s as a client error, %d %s: %s",
    label, tostring(ev.method), err.code, name, tostring(err.message)),
    "lsp")
end

local function deliver_response(sid, ev)
  local skey = tostring(sid)
  local pend = pending_responses[skey]
  if not pend then return end
  local entry = pend[ev.request_id]
  if not entry then return end
  -- Removed UNCONDITIONALLY, so a handler that raises is still retired
  -- and cannot be invoked a second time by the purge. Removing first is
  -- the defensive order and costs nothing, but it is not what defends
  -- against re-invocation: `pcall` catches the raise either way, so
  -- before-vs-after is unobservable without a re-entrant drain. The
  -- reachable bug is gating removal on a clean return, which acceptance
  -- 32 bites (2 != 1).
  pend[ev.request_id] = nil
  if next(pend) == nil then pending_responses[skey] = nil end
  local ok, err = pcall(entry.fn, ev.result, ev.error)
  if not ok then
    report_subscriber_error("response " .. tostring(ev.method), err)
  end
end

-- Settle every one-shot whose server can no longer answer it.
--
-- Deliberately driven off `pmacs.lsp.list()` and NOT off a death event
-- observed in the drain, because the drain cannot be relied on to reach
-- the server in question: `handle_server_requests` builds its sid list
-- from `attachments`, and a sid leaves that table whenever
-- `attach_buffer` finds it dead and rebuilds the attachment against a
-- fresh server. So the very event that should trigger the purge —
-- `crashed` / `stopped` — is the one most likely to go undrained. A
-- one-shot settled only by the drain would leak exactly when it matters.
--
-- `pmacs.lsp.list()` enumerates the manager directly and is unaffected
-- by attachment bookkeeping, which is what makes it the right authority.
local function purge_dead_pending()
  if next(pending_responses) == nil then return end
  local ok, rows = pcall(pmacs.lsp.list)
  -- A failed enumeration is not evidence that every server died; leaving
  -- the registrations alone is the safe read of "we don't know".
  if not ok or not rows then return end
  local alive = {}
  for _, info in ipairs(rows) do
    local kind = info.state and info.state.kind
    if kind ~= "crashed" and kind ~= "stopped" then
      alive[tostring(info.id)] = info.attempt or 0
    end
  end
  for skey, pend in pairs(pending_responses) do
    local attempt = alive[skey]
    local dead = {}
    for rid, entry in pairs(pend) do
      -- Absent or terminal, or the same sid running a NEW generation:
      -- in every case the request this entry awaits is unanswerable.
      --
      -- The generation half is **defensive and not covered by the
      -- acceptance suite**, stated plainly rather than left to look
      -- tested. Reaching it requires a crash and its restart to both
      -- fall inside a gap with no `_async.tick` — the crash backoff is
      -- 500ms (`src/lsp.rs:1007`), so any tick during that window sees
      -- `crashed` and the absent-or-terminal test above fires first. A
      -- stalled or idle editor can produce such a gap, and then this is
      -- the only thing standing between a one-shot and waiting forever
      -- on a reply the dead generation owed. Every attempt to stage it
      -- deterministically ended up exercising the `crashed` path
      -- instead, so it is kept as insurance and labelled as such.
      if attempt == nil or attempt ~= entry.attempt then
        dead[#dead + 1] = rid
      end
    end
    for _, rid in ipairs(dead) do
      local entry = pend[rid]
      pend[rid] = nil
      local ok_h, err = pcall(entry.fn, nil,
        { message = "server gone before response" })
      if not ok_h then
        report_subscriber_error("response purge", err)
      end
    end
    if next(pend) == nil then pending_responses[skey] = nil end
  end
end

local function handle_server_requests()
  local sids, seen = {}, {}
  for _, rec in pairs(attachments) do
    local sid = rec.server
    if sid then
      local k = tostring(sid)
      if not seen[k] then
        seen[k] = true
        sids[#sids + 1] = sid
      end
    end
  end
  for _, sid in ipairs(sids) do
    local ok, evs = pcall(pmacs.lsp.events_take, sid)
    if ok and evs then
      for _, ev in ipairs(evs) do
        if ev.kind == "request" and ev.method == "workspace/applyEdit" then
          local edit = ev.params and ev.params.edit
          local applied, reason = false, nil
          if edit then
            -- Wrap parse AND apply, not apply alone (Q#RD7).
            -- `_parse_workspace_edit` sits one line above the applier
            -- and is itself fallible, so a parse failure escaped the
            -- old wrap entirely, was swallowed by the
            -- `pcall(handle_server_requests)` at the bottom of this
            -- file, and left the server unanswered — the exact defect
            -- being fixed, one line out of scope. The wrap costs
            -- nothing and makes the boundary uniform regardless of
            -- which call fails.
            local ok, a, b, c, d = pcall(function()
              -- E10v.5 (#533): with the server, so its columns are
              -- converted from its encoding, each against its own file.
              local parsed = pmacs.lsp._parse_workspace_edit(edit, sid)
              return apply_workspace_edit(parsed.ops)
            end)
            if not ok then
              -- A raise from the parse: nothing in the batch ran.
              reason = workspace_edit_failure(a, 0)
            elseif a then
              applied = true
            else
              -- `c` is the count of plan items already applied; `d`
              -- says execution began at all. The server needs both,
              -- because a failing plan item can itself mutate before
              -- returning an error.
              reason = workspace_edit_failure(b, c, d)
            end
          else
            reason = "missing edit"
          end
          local result = { applied = applied }
          if not applied then
            result.failureReason = tostring(reason)
            -- The durable trace (Q#RD7): one call site, one label,
            -- written at the layer that actually knows the outcome. A
            -- Lua preflight rejection never reaches the Rust
            -- primitive, so logging there would miss the common
            -- unattended case entirely.
            pcall(pmacs.buffer._append_error_record,
              "lsp:workspace/applyEdit", tostring(reason))
          end
          -- Always ATTEMPT a response while the response channel
          -- remains live. `send_response` is itself under an ignored
          -- pcall, so whether it lands is the transport's business and
          -- is not observable from here.
          pcall(pmacs.lsp.send_response, sid, ev.request_id, result)
        elseif ev.kind == "request"
            and ev.method == "workspace/inlayHint/refresh" then
          -- Result is `null` on success per the LSP spec; then
          -- re-pull so the store reflects the server's new state.
          pcall(pmacs.lsp.send_response, sid, ev.request_id, nil)
          repull_for_attachments(sid, function(_, _, rec)
            pull_inlay_hints_quiet(rec)
          end)
        elseif ev.kind == "request"
            and ev.method == "workspace/semanticTokens/refresh" then
          pcall(pmacs.lsp.send_response, sid, ev.request_id, nil)
          -- E6d.5: through the quiet pull, which awaits its handle in
          -- a coroutine, and not the bare request. The bare request
          -- returned a handle nobody awaited, so every answer --- a
          -- whole document's tokens, some 25 MB of JSON value on a
          -- 14k-line file, and rust-analyzer asks for this refresh
          -- after nearly every edit --- stayed in the async runtime's
          -- job table forever: the daemon grew by about 3 MB per
          -- keystroke, to gigabytes in a session. The quiet pull also
          -- asks for the visible range first and a delta where it can.
          repull_for_attachments(sid, function(_, _, rec)
            pull_semantic_tokens_quiet(rec)
          end)
        elseif ev.kind == "request"
            and ev.method == "window/workDoneProgress/create" then
          -- E7b.1: the server announces a progress token before its
          -- first `$/progress` on it. The tracker keys on the token
          -- itself, so there is nothing to record here; answered so
          -- the server's request table does not hold it forever.
          pcall(pmacs.lsp.send_response, sid, ev.request_id, nil)
        elseif ev.kind == "request"
            and ev.method == "client/registerCapability" then
          pcall(pmacs.lsp.send_response, sid, ev.request_id, nil)
          pcall(register_file_watchers, sid,
            ev.params and ev.params.registrations)
          pcall(register_formatting, sid,
            ev.params and ev.params.registrations)
        elseif ev.kind == "request"
            and ev.method == "client/unregisterCapability" then
          pcall(pmacs.lsp.send_response, sid, ev.request_id, nil)
          -- LSP spells the field "unregisterations".
          pcall(unregister_file_watchers, sid,
            ev.params and ev.params.unregisterations)
          pcall(unregister_formatting, sid,
            ev.params and ev.params.unregisterations)
        elseif ev.kind == "notification" then
          dispatch_notification(sid, ev)
        elseif ev.kind == "response" then
          -- Before the awaiter, so the durable trace exists whether or
          -- not a handler is still waiting for this answer.
          pcall(report_client_error, sid, ev)
          deliver_response(sid, ev)
        elseif ev.kind == "restarting" then
          reopen_attachments(sid)
        elseif ev.kind == "crashed" then
          user_restarts[tostring(sid)] = nil
          formatting_registrations[tostring(sid)] = nil
          -- E5.3: a crash was consumed silently here; it is reported
          -- through `pmacs.error`, marks the modeline `LSP:!` for every
          -- buffer attached to the server, and lists in `*lsp*`.
          note_dead_server(sid, "crashed", ev.reason)
        elseif ev.kind == "initialized" then
          clear_dead_server(sid)
          user_restarts[tostring(sid)] = nil
          -- #558: a new generation registers formatting afresh, after
          -- this event (the event is queued with the `initialize`
          -- answer, before the server has read `initialized`).
          formatting_registrations[tostring(sid)] = nil
          -- Buffers attach before the server finishes initializing, so
          -- the pulls in `attach_buffer` are no-ops for the FIRST file
          -- (their `server_is_initialized` guard is false). This is the
          -- site that actually lands them. Inlay hints were pulled here;
          -- semantic tokens were not, which is why semantic styling never
          -- appeared on the file that started the server (Arc 1c).
          repull_for_attachments(sid, function(_, _, rec)
            pull_inlay_hints_quiet(rec)
            pull_semantic_tokens_quiet(rec)
          end)
        end
      end
    end
  end
end

if pmacs._async and pmacs._async.tick then
  local _prior_async_tick = pmacs._async.tick
  pmacs._async.tick = function(...)
    local ret = _prior_async_tick(...)
    pcall(handle_server_requests)
    -- After the drain, so a response delivered this tick settles its
    -- one-shot normally rather than being purged as "server gone" in the
    -- same pass when the server died right after answering.
    pcall(purge_dead_pending)
    pcall(flush_due_did_changes)
    return ret
  end
end

-- Commands ----------------------------------------------------------------

-- Each command captures the cursor/target at invocation time, then
-- spawns a coroutine that awaits the request and reacts. The editor
-- never blocks: the command function returns immediately and the
-- modeline updates when the response lands (or the await fails).
-- `:await()` sequences the work and surfaces server-gone / server-
-- error as structured errors; the normalized typed store (hybrid
-- model) is still the read path, so LSP result-shape variance
-- (Location | Location[] | LocationLink[], MarkupContent, …) stays
-- parsed in one place in Rust rather than re-derived here.

function pmacs.lsp.go_to_definition()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.definition.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_definition(rec.server, rec.uri, line, col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local locs = pmacs.definition.locations(rec.server, rec.uri)
    if not locs or #locs == 0 then
      pmacs.editor.set_status("LSP: no definition found")
      return
    end
    local first = locs[1]
    -- E10v.6: the answer is the requested buffer's. Asked in one buffer
    -- and answered once the window shows another, the same-file branch
    -- moved the other's caret; it goes through the cross-file branch
    -- instead, which shows the requested buffer, and a buffer killed
    -- meanwhile has nothing to receive it.
    local shown = pmacs.window.buffer()
    local same_shown = first.uri == rec.uri and shown ~= nil
      and tostring(shown) == tostring(rec.buffer)
    if first.uri == rec.uri and not same_shown and not buffer_alive(rec.buffer) then
      pmacs.editor.set_status(
        "LSP: the definition was dropped: its buffer was closed before the answer")
      return
    end
    if same_shown then
      -- Same file: record the origin so M-, returns here, then move.
      pmacs.editor.push_jump()
      move_active_cursor_to(first.line, first.col)
      pmacs.editor.set_status(string.format(
        "LSP: definition at %d:%d", first.line + 1, first.col + 1))
    else
      -- Cross-file (SP-4): decode the URI, record the jump origin
      -- *before* switching away, open-or-reuse the target buffer,
      -- then position the cursor. `find_or_open` switches the active
      -- buffer and fires `buffer.after-load`, which attaches an LSP
      -- to the newly opened file.
      local path = pmacs.lsp.path_for_uri(first.uri)
      if not path then
        pmacs.editor.set_status(
          "LSP: cannot open non-file definition " .. first.uri)
        return
      end
      pmacs.editor.push_jump()
      -- Bottom-panel arc (Q#BP11b): the target-aware load. `find_or_open`
      -- switches the ACTIVE window, which would replace a focused panel;
      -- `display_file` resolves the DOCUMENT target first and fires the
      -- load/switch hook with that window active.
      local ok2, oerr = pcall(pmacs.window.display_file, path, { select = true })
      if not ok2 then
        -- Open failed: drop the origin we just pushed so M-, isn't
        -- left pointing at a jump that never happened.
        pmacs.editor.jump_back()
        pmacs.editor.set_status(
          "LSP: failed to open " .. path .. ": " .. tostring(oerr))
        return
      end
      move_active_cursor_to(first.line, first.col)
      pmacs.editor.set_status(string.format(
        "LSP: definition at %s:%d:%d",
        path, first.line + 1, first.col + 1))
    end
  end)
end

-- LSP SymbolKind (1..=26) -> short outline tag (Arc 1b phase 2).
local SYMBOL_KIND_TAGS = {
  "file", "module", "namespace", "package", "class", "method",
  "property", "field", "constructor", "enum", "interface", "function",
  "variable", "constant", "string", "number", "boolean", "array",
  "object", "key", "null", "enum-member", "struct", "event",
  "operator", "type-parameter",
}

-- Visit one LSP location (Arc 1b): the SP-4 cross-file template ---
-- jump ring, find-or-open, cursor walk. Same-buffer hits skip the
-- open. Shared by the references panel (and the outline in phase 2).
local function visit_location(loc)
  local path = pmacs.lsp.path_for_uri(loc.uri)
  if not path then
    pmacs.editor.set_status("LSP: cannot decode target uri " .. tostring(loc.uri))
    return
  end
  pmacs.editor.push_jump()
  -- Bottom-panel arc (Q#BP11b): a visit FROM a panel must land in the
  -- document target and leave the panel intact.
  local ok, err = pcall(pmacs.window.display_file, path, { select = true })
  if not ok then
    -- Open failed: drop the origin we just pushed so M-, isn't left
    -- pointing at a jump that never happened.
    pmacs.editor.jump_back()
    pmacs.editor.set_status("LSP: failed to open " .. path .. ": " .. tostring(err))
    return
  end
  move_active_cursor_to(loc.line, loc.col)
end

-- Shorten `path` against the project root of `relative_to` (a path in
-- the same project) for panel display; falls back to the full path.
local function display_path(path, relative_to)
  local ok, proj = pcall(pmacs.project.detect, relative_to or path)
  if ok and proj and proj.root then
    local root = proj.root
    if root:sub(-1) ~= "/" then root = root .. "/" end
    if path:sub(1, #root) == root then
      return path:sub(#root + 1)
    end
  end
  return path
end

function pmacs.lsp.find_references()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.references.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_references(rec.server, rec.uri, line, col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local locs = pmacs.references.locations(rec.server, rec.uri)
    if not locs or #locs == 0 then
      pmacs.editor.set_status("LSP: no references found")
      return
    end
    -- Arc 1b: a browsable *references* panel. RET visits (jump ring
    -- included, so M-, returns); q restores this buffer.
    local here = pmacs.lsp.path_for_uri(rec.uri)
    local rows = {}
    for _, loc in ipairs(locs) do
      local path = pmacs.lsp.path_for_uri(loc.uri) or loc.uri
      rows[#rows + 1] = {
        text = string.format("%s:%d:%d", display_path(path, here), loc.line + 1, loc.col + 1),
        item = loc,
      }
    end
    pmacs.listview.open {
      name = "*references*",
      header = string.format(
        "%d reference%s   RET visit  n/p move  q quit",
        #locs, (#locs == 1 and "" or "s")),
      rows = rows,
      on_visit = visit_location,
    }
    pmacs.editor.set_status(string.format(
      "LSP: %d reference%s", #locs, (#locs == 1 and "" or "s")))
  end)
end

function pmacs.lsp.document_symbols()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  pmacs.document_symbol.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_document_symbol(rec.server, rec.uri):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local syms = pmacs.document_symbol.symbols(rec.server, rec.uri)
    if not syms or #syms == 0 then
      pmacs.editor.set_status("LSP: no symbols")
      return
    end
    -- Arc 1b phase 2: a browsable *outline* panel. Symbols arrive
    -- FLAT with a `depth` field --- indent, don't recurse. RET
    -- visits (jump ring: M-, returns to the outline row); q restores.
    local source_buf = rec.buffer
    local rows = {}
    for _, sym in ipairs(syms) do
      local tag = SYMBOL_KIND_TAGS[sym.kind] or "symbol"
      rows[#rows + 1] = {
        -- Tree primitive (docs/archive/framings/tree-primitive-framing.md): `depth` is
        -- STRUCTURAL and `text` stays rendered here (Q#TR4). Collapse
        -- only hides rows and never changes a surviving row's depth, so
        -- the indentation below remains correct without the primitive
        -- re-formatting anything.
        --
        -- `id` is line:col (Q#TR3) — unique per document and stable
        -- across a re-render. The `::` parent chain was rejected: it
        -- collides on overloads and same-named siblings, which is
        -- exactly where a stale expansion would reattach to the wrong
        -- node.
        text = string.format(
          "%s%s  [%s]", string.rep("  ", sym.depth or 0), sym.name, tag),
        item = sym,
        depth = sym.depth or 0,
        id = string.format("%d:%d", sym.line, sym.col),
      }
    end
    pmacs.listview.open {
      name = "*outline*",
      header = string.format(
        "%d symbol%s   RET visit  TAB fold  n/p move  q quit",
        #syms, (#syms == 1 and "" or "s")),
      rows = rows,
      on_visit = function(sym)
        pmacs.editor.push_jump()
        -- Bottom-panel arc (Q#BP11b), completed in Stage 3: a visit FROM
        -- a panel must land in the DOCUMENT target and leave the panel
        -- intact — the same rule `visit_location` above already follows
        -- via `display_file`.
        --
        -- This path used `pmacs.window.switch_buffer`, the RAW switch,
        -- which replaces the buffer in the ACTIVE window. That was
        -- harmless while the outline opened into a document window: the
        -- switch simply reused it. Once Stage 3 made the panel the
        -- default, the active window IS the outline panel, so RET
        -- clobbered the panel with the source and left nothing for `M-,`
        -- to return to. The references panel was migrated when the arc
        -- landed; the outline was missed because nothing exercised it
        -- from a panel until the default flipped.
        local okv = pcall(pmacs.window.display, source_buf, { select = true })
        if not okv then
          pmacs.editor.jump_back()
          pmacs.editor.set_status("LSP: outline source buffer is gone")
          return
        end
        move_active_cursor_to(sym.line, sym.col)
      end,
    }
    pmacs.editor.set_status(string.format(
      "LSP: %d symbol%s", #syms, (#syms == 1 and "" or "s")))
  end)
end

-- E4.3 --- workspace symbols. A query prompt, then the server's answer
-- as a `*workspace-symbols*` listview whose RET visits the symbol
-- through the same jump-ring path the references and outline panels
-- use. The server is the active buffer's, because that is the one whose
-- workspace the user is in; a buffer with no server gets the same
-- status every other LSP command gives. `pmacs.lsp.workspace_symbols(q)`
-- skips the prompt, for scripts and tests.
function pmacs.lsp.workspace_symbols(query)
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  if type(query) ~= "string" then
    pmacs.minibuffer.read {
      prompt = "Workspace symbol: ",
      history = "workspace-symbols",
      on_accept = function(q)
        if q == nil then return end
        pmacs.lsp.workspace_symbols(q)
      end,
    }
    return
  end
  pmacs.workspace_symbol.clear(rec.server, query)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_workspace_symbol(rec.server, query):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local syms = pmacs.workspace_symbol.symbols(rec.server, query)
    if not syms or #syms == 0 then
      pmacs.editor.set_status("LSP: no workspace symbols for '" .. query .. "'")
      return
    end
    local here = pmacs.lsp.path_for_uri(rec.uri)
    local rows = {}
    for _, sym in ipairs(syms) do
      local tag = SYMBOL_KIND_TAGS[sym.kind] or "symbol"
      local path = pmacs.lsp.path_for_uri(sym.uri) or sym.uri
      local container = sym.container and (sym.container .. "  ") or ""
      rows[#rows + 1] = {
        text = string.format(
          "%s  [%s]  %s%s:%d",
          sym.name, tag, container, display_path(path, here), (sym.line or 0) + 1),
        item = sym,
      }
    end
    pmacs.listview.open {
      name = "*workspace-symbols*",
      header = string.format(
        "%d symbol%s for '%s'   RET visit  n/p move  q quit",
        #syms, (#syms == 1 and "" or "s"), query),
      rows = rows,
      on_visit = function(sym)
        visit_location({ uri = sym.uri, line = sym.line, col = sym.col })
      end,
    }
    pmacs.editor.set_status(string.format(
      "LSP: %d workspace symbol%s", #syms, (#syms == 1 and "" or "s")))
  end)
end

-- T M4.5 — inlay hints for the whole buffer. Requests over a range
-- spanning the document, stores the parsed hints, and surfaces a
-- modeline summary (count + first). Inline virtual-text rendering is
-- a separate milestone (the cell-overlay model does not yet reflow
-- real glyphs around inserted columns); a render layer subscribes to
-- the same `pmacs.inlay_hint` store when it lands — same staged
-- approach as the references list / hover panel.
function pmacs.lsp.inlay_hints()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  -- Whole-document range: (0,0) .. exact document end. Some servers,
  -- including rust-analyzer, reject one-past or otherwise over-wide
  -- line numbers instead of clamping.
  local text = active_buffer_text()
  local end_line, end_col = document_end_position(text)
  pmacs.inlay_hint.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_inlay_hint(
        rec.server, rec.uri, 0, 0, end_line, end_col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local hints = pmacs.inlay_hint.hints(rec.server, rec.uri)
    if not hints or #hints == 0 then
      pmacs.editor.set_status("LSP: no inlay hints")
      return
    end
    local first = hints[1]
    pmacs.editor.set_status(string.format(
      "LSP: %d inlay hint%s; first '%s' at %d:%d",
      #hints, (#hints == 1 and "" or "s"),
      first.label, first.line + 1, first.col + 1))
  end)
end

-- T M4.5 — semantic tokens for the whole buffer. Incremental: if a
-- prior result id exists for this buffer, request a
-- `/full/delta` against it (the store keeps the raw int stream to
-- splice on); otherwise a `/full` pull. Either way the store ends
-- with the complete token set + a fresh result id, and a modeline
-- summary (count + first token's type, resolved through the legend)
-- is shown. Data only: wiring LSP tokens into styling (a second
-- authority alongside tree-sitter) is a separate rendering
-- milestone — a render layer subscribes to the same
-- `pmacs.semantic_tokens` store when it lands.
--
-- `pmacs.lsp.request_semantic_tokens_range` is also exposed (no
-- default command) for a future viewport-aware caller: the bundle
-- has no on-screen-range source, so a "range" command here would
-- just duplicate `/full`.
function pmacs.lsp.semantic_tokens()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  -- Don't clear: a delta splices against the retained raw stream.
  -- Same gating as the auto-pull path: /full only when negotiated
  -- (delta only under full.delta); a range-only provider gets a
  -- whole-document /range request.
  local has_full = server_supports_semantic_full(rec.server)
  local has_range = server_supports_semantic_range(rec.server)
  if not has_full and not has_range then
    pmacs.editor.set_status("LSP: server has no semantic-token support")
    return
  end
  local prev = nil
  if has_full and server_supports_semantic_delta(rec.server) then
    prev = pmacs.semantic_tokens.result_id(rec.server, rec.uri)
  end
  local end_line, end_col
  if not has_full then
    end_line, end_col = document_end_position(buffer_text(rec.buffer))
  end
  pmacs.async(function()
    local ok, err = pcall(function()
      if prev then
        pmacs.lsp.request_semantic_tokens_delta(
          rec.server, rec.uri, prev):await()
      elseif has_full then
        pmacs.lsp.request_semantic_tokens(rec.server, rec.uri):await()
      else
        pmacs.lsp.request_semantic_tokens_range(
          rec.server, rec.uri, 0, 0, end_line, end_col):await()
      end
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local toks = pmacs.semantic_tokens.tokens(rec.server, rec.uri)
    if not toks or #toks == 0 then
      pmacs.editor.set_status("LSP: no semantic tokens")
      return
    end
    local first = toks[1]
    -- Resolve the type index through the legend (0-based index ->
    -- 1-based Lua array); fall back to the raw index if no legend.
    local legend = pmacs.semantic_tokens.legend(rec.server)
    local tname = legend and legend.token_types
      and legend.token_types[first.token_type + 1]
      or tostring(first.token_type)
    pmacs.editor.set_status(string.format(
      "LSP: %d semantic token%s%s; first '%s' at %d:%d",
      #toks, (#toks == 1 and "" or "s"),
      (prev and " (delta)" or ""),
      tname, first.line + 1, first.start + 1))
  end)
end

function pmacs.lsp.format_buffer()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  -- #558: a server that does not say it formats is not asked.
  if server_formats(rec) == false then
    pmacs.editor.set_status(string.format(
      "LSP: %s cannot format this buffer (it offers no formatting)",
      server_label(rec.server)))
    return
  end
  pmacs.formatting.clear(rec.server, rec.uri)
  -- E10v.6 (#535): the answer belongs to this buffer, shown or not when it
  -- lands; a buffer killed meanwhile (the same file opened again is
  -- another buffer) has nothing to receive it.
  local buf = rec.buffer
  local name = pmacs.describe.buffer(buf).name
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_formatting(rec.server, rec.uri, 4, true):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local edits = pmacs.formatting.edits(rec.server, rec.uri)
    if not edits or #edits == 0 then
      pmacs.editor.set_status("LSP: no formatting edits")
      return
    end
    if not buffer_alive(buf) then
      pmacs.editor.set_status(string.format(
        "LSP: the format of %s was dropped: its buffer was closed before the answer", name))
      return
    end
    local n = apply_text_edits(edits, buf)
    pmacs.editor.set_status(string.format("LSP: applied %d edits", n))
  end)
end

--- Format the active buffer synchronously, waiting at most
--- `timeout_ms` for the server's answer (E7.3, the mechanism under
--- `lsp.format-on-save`). Returns one of:
---
---   "applied", n   the server's edits were applied to the buffer
---   "clean"        the server answered with no edits
---   "no-server"    no live attachment for the buffer
---   "unsupported", label
---                  the buffer's server does not say it formats
---                  (#558), so nothing was sent; `label` names it
---   "timeout"      no answer within `timeout_ms`; nothing applied, and
---                  the request is cancelled so a late answer is never
---                  applied either
---   "failed", why  the server answered with an error, or went away
---
--- The request goes out only after the pending `didChange` has been
--- flushed (`attachment_for_request`), so the server formats the text
--- the buffer holds. The wait pumps the supervisor and the server's
--- frames and nothing else; see `LspManager::wait_for_formatting`.
-- For tests (#558): whether the server of the buffer a save would
-- format says it formats it: true, false, or nil while it initializes
-- (no attachment: nil). A registration arrives after `initialized`.
function pmacs.lsp._formats_for_tests()
  local rec = pmacs.lsp.attachment_for_request()
  if not rec then return nil end
  return server_formats(rec)
end

function pmacs.lsp.format_buffer_sync(timeout_ms)
  local rec = pmacs.lsp.attachment_for_request()
  if not rec then return "no-server" end
  if server_formats(rec) == false then return "unsupported", server_label(rec.server) end
  pmacs.formatting.clear(rec.server, rec.uri)
  local ok, job = pcall(pmacs.lsp._request_formatting_raw, rec.server, rec.uri, 4, true)
  if not ok then
    -- The dispatch refusal's first line ("server ... is not ready for
    -- requests (state: shutting-down)"), without the traceback.
    return "failed", (tostring(job):match("^[^\n]*") or tostring(job))
  end
  local outcome = pmacs.lsp._wait_formatting(rec.server, rec.uri, job, timeout_ms)
  if outcome == "timeout" then return "timeout" end
  if outcome ~= "answered" then
    return "failed", "the server did not answer the request"
  end
  local edits = pmacs.formatting.edits(rec.server, rec.uri)
  if not edits or #edits == 0 then return "clean" end
  return "applied", apply_text_edits(edits)
end

-- T M4.5 — rename the symbol under the cursor.
--
-- When the server advertises `renameProvider.prepareProvider`, a
-- `textDocument/prepareRename` round-trip runs first: it gates the
-- prompt (a `null` result means "not renameable here" — abort with a
-- status, never open the prompt) and pre-fills the placeholder the
-- server suggests. Servers that don't advertise prepare (or advertise
-- `renameProvider: true`) skip straight to the prompt — the original
-- L2 behavior, unchanged. The cursor position is captured *before*
-- the prompt opens so the request still targets the original symbol
-- even though the minibuffer session moved focus.
function pmacs.lsp.rename()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()

  local function open_prompt(initial)
    pmacs.minibuffer.read {
      prompt = "Rename symbol to: ",
      initial = initial,
      on_cancel = function()
        pmacs.editor.set_status("LSP: rename cancelled")
      end,
      on_accept = function(new_name)
        if not new_name or new_name == "" then
          pmacs.editor.set_status("LSP: rename needs a new name")
          return
        end
        pmacs.rename.clear(rec.server, rec.uri)
        pmacs.async(function()
          local ok, err = pcall(function()
            pmacs.lsp.request_rename(rec.server, rec.uri, line, col, new_name):await()
          end)
          if not ok then
            say_await_error(rec.server, err)
            return
          end
          local ops = pmacs.rename.ops(rec.server, rec.uri)
          if not ops or #ops == 0 then
            pmacs.editor.set_status("LSP: rename produced no edits")
            return
          end
          local n, files, res, execution_started = apply_workspace_edit(ops)
          if not n then
            -- On failure the second value is the message and the third
            -- is how many plan items already applied. It is NOT always
            -- zero (Q#RD3), so this must not say "nothing was mutated"
            -- unconditionally — that was false in exactly the
            -- edit-then-delete case the framing predicted.
            pmacs.editor.set_status(
              "LSP: rename " ..
              workspace_edit_failure(files, res, execution_started))
            return
          end
          local msg = string.format(
            "LSP: renamed — %d edit%s across %d file%s",
            n, (n == 1 and "" or "s"),
            files, (files == 1 and "" or "s"))
          if res and res > 0 then
            msg = msg .. string.format(
              " (+%d file op%s)", res, (res == 1 and "" or "s"))
          end
          pmacs.editor.set_status(msg)
        end)
      end,
    }
  end

  -- Gate on the server advertising prepareRename. `renameProvider`
  -- is `boolean | { prepareProvider?: boolean }`.
  local caps = pmacs.lsp.capabilities(rec.server)
  local rp = caps and caps.renameProvider
  if not (type(rp) == "table" and rp.prepareProvider == true) then
    open_prompt(nil)
    return
  end

  pmacs.prepare_rename.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_prepare_rename(rec.server, rec.uri, line, col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local pr = pmacs.prepare_rename.result(rec.server, rec.uri)
    if not pr or not pr.allowed then
      pmacs.editor.set_status("LSP: cannot rename here")
      return
    end
    open_prompt(pr.placeholder)
  end)
end

-- T M4.5 L3 — code actions at the cursor. Requests the actions,
-- then applies the first one: an inline `edit` goes through the
-- shared WorkspaceEdit applier; a `command` is dispatched via
-- `workspace/executeCommand` (after which the server usually drives
-- the change with a server→client `workspace/applyEdit`, handled by
-- the pump installed below). A selection UI over multiple actions is
-- future UX work, like the references list and hover panel — v1
-- acts on the first and reports how many were offered.
-- Apply one code action (Arc 1b phase 2: shared by the direct path
-- and the picker). Runs its WorkspaceEdit inline and/or awaits its
-- executeCommand, then reports what happened. Must run inside a
-- `pmacs.async` coroutine.
local function apply_code_action(rec, act)
  local bits = {}
  if act.has_edit then
    local n, files, res, execution_started = apply_workspace_edit(act.edit)
    if not n then
      -- Same failure shape as the rename caller: `files` is the
      -- message, `res` the applied-op count (Q#RD3 permits partial
      -- application, so it can be non-zero).
      pmacs.editor.set_status(
        "LSP: code action " ..
        workspace_edit_failure(files, res, execution_started))
      return
    end
    local b = string.format("%d edit(s) / %d file(s)", n, files)
    if res and res > 0 then b = b .. string.format(" / %d file op(s)", res) end
    table.insert(bits, b)
  end
  if act.command then
    local ok, cerr = pcall(function()
      pmacs.lsp.request_execute_command(
        rec.server, act.command.command, act.command.arguments):await()
    end)
    if not ok then
      say_await_error(rec.server, cerr, "LSP: command failed: ")
      return
    end
    table.insert(bits, "ran '" .. act.command.command .. "'")
  end
  local detail = (#bits > 0) and (" — " .. table.concat(bits, ", ")) or ""
  pmacs.editor.set_status(string.format(
    "LSP: code action '%s'%s", act.title, detail))
end

function pmacs.lsp.code_actions()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.code_action.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_code_action(
        rec.server, rec.uri, line, col, line, col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local acts = pmacs.code_action.actions(rec.server, rec.uri)
    if not acts or #acts == 0 then
      pmacs.editor.set_status("LSP: no code actions")
      return
    end
    -- Arc 1b phase 2: one action applies directly (today's behavior,
    -- now correct instead of lucky); several open the minibuffer
    -- dropdown so the USER picks — v1 applied acts[1] blind.
    if #acts == 1 then
      apply_code_action(rec, acts[1])
      return
    end
    local labels = {}
    for i, a in ipairs(acts) do
      labels[i] = string.format("%d: %s", i, a.title)
    end
    pmacs.minibuffer.read {
      prompt = string.format("Code action (%d): ", #acts),
      source = function() return labels end,
      on_accept = function(choice)
        if not choice or choice == "" then return end
        -- Accept both the completed candidate ("2: Inline fix")
        -- and a bare typed index ("2").
        local idx = tonumber(choice:match("^(%d+)"))
        local act = idx and acts[idx]
        if not act then
          pmacs.editor.set_status("LSP: no such code action")
          return
        end
        pmacs.async(function()
          apply_code_action(rec, act)
        end)
      end,
    }
  end)
end

-- E8.2: the hover for the symbol at the caret, as a popup at the caret
-- on both frontends carrying the server's whole text up to the wire's
-- bound (`crate::lsp_popup`); `C-c H` keeps *lsp-help* as the persistent,
-- searchable form. What the user sees: the server returning nothing says
-- "LSP: no hover info" and closes any popup; a text past the bound shows
-- its first lines and a closing "… N more lines · C-c H opens *lsp-help*"
-- row; an answer that lands after the caret moved or the text changed
-- opens nothing and says nothing; a frontend that cannot show the popup
-- (a GPU below protocol v26) is told the answer's first line instead.
-- E8 fix round 1 (review 1's Medium 3, as the owner ruled): the last
-- hover popup shown in a buffer, its window and its whole text. The
-- popup's closing row names `C-c H`; once a motion has carried the caret
-- off the symbol (a `C-v`, a wheel turn outside the popup), the popup is
-- gone and the caret's new place may have no hover at all, so `C-c H`
-- there opens this one rather than saying "no hover info". Fix round 2
-- (review 2's Low 1): it carries the place it was asked at, which the
-- header names, and the buffer's revision then; once the buffer has been
-- edited the text may describe what is no longer there, so it is dropped.
local last_hover_popup = {}

local function hover_popup(rec, quiet)
  -- The server must hold the text the caret is in before it is asked
  -- about it, or its answer names a symbol that is not there.
  flush_did_change_for(rec)
  local target = pmacs.lsp._popup_target()
  if not target then return end
  local generation = next_popup_generation()
  if not quiet then asked_generation = generation end
  local window = pmacs.window.current()
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.hover.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_hover(rec.server, rec.uri, line, col):await()
    end)
    popup_request_done(generation)
    if generation ~= popup_generation then return end
    if not ok then
      if not quiet then
        say_await_error(rec.server, err)
      end
      return
    end
    local opened, msg, told = pmacs.lsp._popup_hover(rec.server, rec.uri, target)
    if opened then
      local hover = pmacs.hover.current(rec.server, rec.uri)
      if hover and hover.contents and hover.contents ~= "" then
        local ok_path, path = pcall(function() return rec.buffer:path() end)
        local file = ok_path and type(path) == "string" and path:match("[^/]+$") or "?"
        local ok_rev, revision = pcall(function() return rec.buffer:revision() end)
        last_hover_popup[rec.uri] = {
          window = window,
          contents = hover.contents,
          place = string.format("%s:%d", file, line + 1),
          revision = ok_rev and revision or nil,
        }
      end
    end
    if told then
      pmacs.editor.set_status(told)
    elseif msg and not quiet then
      pmacs.editor.set_status(msg)
    end
  end)
end

function pmacs.lsp.hover_at_cursor()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  hover_popup(rec, false)
end

-- Arc 1b phase 2: the full (multi-line) hover body in a *lsp-help*
-- panel --- `lsp.hover` keeps its one-line echo-area summary; this is
-- the "show me everything" companion. Rows are non-visitable
-- (item = nil, so RET is a no-op); q restores the source buffer. Where
-- the caret's place has no hover, it opens the last hover popup this
-- window showed for the buffer (E8 fix round 1), which the popup's
-- closing row named this command for.
function pmacs.lsp.hover_doc()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local window = pmacs.window.current()
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.hover.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_hover(rec.server, rec.uri, line, col):await()
    end)
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local hover = pmacs.hover.current(rec.server, rec.uri)
    local contents = hover and hover.contents
    local header = "hover documentation   q quit"
    if not contents or contents == "" then
      -- Nothing here: the last hover popup this window showed for this
      -- buffer, if there was one (`last_hover_popup`), whose closing row
      -- sent the user to this command.
      local last = last_hover_popup[rec.uri]
      local ok_rev, revision = pcall(function() return rec.buffer:revision() end)
      if last and (not ok_rev or last.revision ~= revision) then
        last_hover_popup[rec.uri] = nil
        last = nil
      end
      if not last or last.window ~= window then
        pmacs.editor.set_status("LSP: no hover info")
        return
      end
      contents = last.contents
      header = "hover documentation, the last popup's (none at the caret), from "
        .. last.place .. "   q quit"
    end
    local rows = {}
    for l in (contents .. "\n"):gmatch("(.-)\n") do
      rows[#rows + 1] = { text = l }
    end
    pmacs.listview.open {
      name = "*lsp-help*",
      header = header,
      rows = rows,
    }
  end)
end

-- E8.2: the signature of the call at the caret, as a popup anchored at
-- the call's open parenthesis.
function pmacs.lsp.signature_help_at_cursor()
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  flush_did_change_for(rec)
  local target = pmacs.lsp._popup_target()
  if not target then return end
  local generation = next_popup_generation()
  asked_generation = generation
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  pmacs.signature.clear(rec.server, rec.uri)
  pmacs.async(function()
    local ok, err = pcall(function()
      pmacs.lsp.request_signature_help(rec.server, rec.uri, line, col):await()
    end)
    popup_request_done(generation)
    if generation ~= popup_generation then return end
    if not ok then
      say_await_error(rec.server, err)
      return
    end
    local _, msg, told = pmacs.lsp._popup_signature(rec.server, rec.uri, target, false)
    if told or msg then pmacs.editor.set_status(told or msg) end
  end)
end

-- E8.2: hover on caret dwell, behind `lsp.hover-on-dwell` (default off).
-- When the caret has rested on one byte of an attached buffer for
-- `lsp.hover-dwell-ms` (500 by default, a registered knob since E8's fix
-- round 1) after a MOTION, the hover is asked for as `C-c h` would ask,
-- but quietly: no "no hover info", no request error on the status line.
-- An edit does not arm it (typing must not summon documentation), and
-- neither does the first sight of a window, so opening a file pops
-- nothing. One `process.after-tick` subscription, autosave's idiom: a
-- clock read and a compare per frame, no timer, no worker parked.
--
-- The three edges a per-keystroke timer must settle:
--  * a killed buffer: the state is re-read from the focused window each
--    tick, so a killed buffer is simply never seen again; an answer in
--    flight for it is refused at open, its target no longer holding.
--  * a state that must not re-arm: one request per resting place. After
--    it fires, nothing re-fires until the caret moves; a dismissed popup
--    (`C-g`, an empty answer) stays dismissed while the caret rests.
--  * a backoff that must not reset: there is none to reset, since a
--    resting place is asked at most once and a request in flight blocks
--    the next (an asked one, `C-c h` within the dwell, blocks dwell
--    outright, E8 fix round 1); the dwell path reads `attachments`
--    directly and never rebuilds a dead server's attachment, so it
--    cannot drive a restart loop the way a command's
--    `attached_for_active` may.
pmacs.config.define {
  name = "lsp.hover-on-dwell",
  description = "Show the hover popup when the caret rests on a symbol for lsp.hover-dwell-ms after moving, as C-c h would.",
  type = "boolean",
  default = false,
  mutability = "live",
}

pmacs.config.define {
  name = "lsp.hover-dwell-ms",
  description = "Milliseconds the caret must rest on a symbol after moving before lsp.hover-on-dwell asks for its hover.",
  type = "integer",
  default = 500,
  min = 50,
  max = 10000,
  mutability = "live",
}

-- { place = "<buffer>:<cursor>", rev = revision, since = ms, asked = bool }
local dwell = {}

pmacs.hook.add("process.after-tick", function()
  if not pmacs.config.get("lsp.hover-on-dwell") then
    dwell = {}
    return
  end
  local buf = pmacs.window.buffer()
  if not buf then return end
  local key = tostring(buf)
  local rec = attachments[key]
  local ok_rev, rev = pcall(function() return buf:revision() end)
  if not rec or not ok_rev then return end
  local place = key .. ":" .. tostring(pmacs.editor.cursor())
  local now = pmacs.editor.monotonic_ms()
  if dwell.place ~= place or dwell.rev ~= rev then
    -- A motion arms; an edit, or the first sight of a buffer, does not.
    local moved = dwell.place ~= nil and dwell.rev == rev
      and dwell.key == key
    dwell = { place = place, rev = rev, key = key, since = now, asked = not moved }
    return
  end
  if dwell.asked or now - dwell.since < pmacs.config.get("lsp.hover-dwell-ms") then
    return
  end
  dwell.asked = true
  if pmacs.lsp.popup_kind() ~= nil then return end
  -- An asked request in flight is the user's question for this place;
  -- dwell asking again would supersede it and swallow its answer.
  if asked_generation ~= nil then return end
  if not server_is_initialized(rec.server) then return end
  hover_popup(rec, true)
end)

-- Default commands + keymap entries --------------------------------------

-- Journey Stage 1b-2. `LspManager::status_buffer_text()` and
-- `last_error` have existed and been exposed to Lua since M4.8, with no
-- production caller and no buffer to render into — several doc comments
-- in `src/lsp.rs` refer to "the `*lsp*` buffer" as though it existed.
-- This is that buffer.
--
-- Opened through `pmacs.listview.open` rather than hand-rolled, which is
-- what buys owned-handle identity (a foreign `*lsp*` is never adopted),
-- `<2>` collision behaviour, an immutable generated buffer, `q`, and
-- `g`. `on_refresh` is NOT optional: `listview.refresh` early-returns
-- without one, which would leave `g` bound and silently dead.
local function lsp_status_rows()
  local rows = {}
  -- E5.3: what is gone underneath an attachment, first. Reconciled
  -- against the manager's current IDs: a forgotten ID is replaced, not
  -- gone, so it never renders. Reporting for an actually dead server
  -- (still listed as crashed/stopped) and clearing on same-ID restart
  -- are preserved.
  local dead = {}
  local live_ids = {}
  local ok_list, listed = pcall(pmacs.lsp.list)
  if ok_list and listed then
    for _, info in ipairs(listed) do live_ids[tostring(info.id)] = true end
  end
  for skey, entry in pairs(dead_servers) do
    if not ok_list or live_ids[skey] then
      dead[#dead + 1] = { key = skey, entry = entry }
    else
      dead_servers[skey] = nil
    end
  end
  table.sort(dead, function(a, b) return a.entry.at < b.entry.at end)
  if #dead > 0 then
    rows[#rows + 1] = { text = string.format("Crashed (%d):", #dead) }
    for _, d in ipairs(dead) do
      rows[#rows + 1] = { text = string.format("  %s (%s, attempt %d) — %s",
        d.entry.label, d.entry.kind, d.entry.attempt,
        d.entry.reason and tostring(d.entry.reason) or "no reason recorded") }
    end
    rows[#rows + 1] = { text = "" }
  end
  local fails = pmacs.lsp.spawn_failures()
  if #fails > 0 then
    rows[#rows + 1] = { text = string.format("Failed to start (%d):", #fails) }
    for _, f in ipairs(fails) do
      rows[#rows + 1] = { text = string.format("  %s (%s) — %s",
        f.command, f.language, f.error) }
      if f.root_uri then
        rows[#rows + 1] = { text = "    root: " .. f.root_uri }
      else
        rows[#rows + 1] = { text = "    root: (none detected)" }
      end
    end
    rows[#rows + 1] = { text = "" }
  end
  rows[#rows + 1] = { text = "Servers:" }
  local ok, text = pcall(pmacs.lsp.status_buffer_text)
  if ok and type(text) == "string" then
    for line in (text .. "\n"):gmatch("([^\n]*)\n") do
      rows[#rows + 1] = { text = line }
    end
  else
    rows[#rows + 1] = { text = "  (status unavailable)" }
  end
  return rows
end

pmacs.command.define {
  name = "lsp.status",
  description = "Show language-server status and start failures in *lsp*.",
  fn = function()
    pmacs.listview.open {
      name = "*lsp*",
      header = "LSP status   g refresh  q quit",
      rows = lsp_status_rows(),
      on_refresh = lsp_status_rows,
    }
  end,
}

-- E5.4: `*diagnostics*` --- a listview over `pmacs.diag` for the active
-- buffer and then the rest of the project, RET visiting through the
-- same jump-ring path the references panel uses, re-rendered on every
-- `publishDiagnostics` while it is open.

local DIAGNOSTICS_PANEL = "*diagnostics*"

local function active_buffer_uri()
  local rec = pmacs.lsp.active_attachment()
  if rec and rec.uri then return rec.uri end
  local buf = pmacs.window.buffer()
  local ok, path = pcall(function() return buf and buf:path() end)
  if ok and type(path) == "string" and path ~= "" then
    return file_uri_for(path)
  end
  return nil
end

-- The diagnostics source resolved separately from panel focus: opening
-- `lsp.diagnostics` focuses `*diagnostics*`, which has no file, so a
-- refresh that recomputes from the active window loses the document.
-- The originating URI is retained on open (and whenever a document is
-- active) and reused while the panel is focused, for both manual `g`
-- and publish refresh.
local diagnostics_source_uri = nil

local function diagnostics_source()
  local buf = pmacs.window.buffer()
  local is_panel = false
  if buf then
    local ok, desc = pcall(pmacs.describe.buffer, buf)
    if ok and desc and desc.name == DIAGNOSTICS_PANEL then is_panel = true end
  end
  if is_panel and diagnostics_source_uri then
    return diagnostics_source_uri
  end
  local uri = active_buffer_uri()
  if uri then diagnostics_source_uri = uri end
  return uri
end

local function diagnostic_rows()
  local rows = {}
  local here_uri = diagnostics_source()
  local here = here_uri and pmacs.lsp.path_for_uri(here_uri) or nil
  -- The originating project scope: only diagnostics from the same
  -- project belong in `Project`. Resolved from the source document so
  -- two unrelated roots do not list each other's errors, while a
  -- same-project second file still appears.
  local function project_root_of(path)
    if not path then return nil end
    local ok, proj = pcall(pmacs.project.detect, path)
    if ok and proj and proj.root then return proj.root end
    return nil
  end
  local here_root = here and project_root_of(here) or nil
  local function push_uri(uri)
    local path = pmacs.lsp.path_for_uri(uri) or uri
    local shown = here and display_path(path, here) or path
    local diags = pmacs.diag.list(uri)
    table.sort(diags, function(a, b)
      if a.start_line ~= b.start_line then return a.start_line < b.start_line end
      if a.start_col ~= b.start_col then return a.start_col < b.start_col end
      if (a.end_line or 0) ~= (b.end_line or 0) then return (a.end_line or 0) < (b.end_line or 0) end
      if (a.end_col or 0) ~= (b.end_col or 0) then return (a.end_col or 0) < (b.end_col or 0) end
      if a.severity ~= b.severity then return a.severity < b.severity end
      return (a.message or "") < (b.message or "")
    end)
    -- A diagnostic's position is not its identity: distinct diagnostics
    -- may share a start position, so the row id carries the end
    -- position, severity, message, source and code too, with an
    -- occurrence discriminator for exact duplicates. Content-derived
    -- ids keep a selected row stable when a publication reorders the
    -- same diagnostic set.
    local seen = {}
    for _, d in ipairs(diags) do
      local base = string.format("%s:%d:%d:%d:%d:%s:%s:%s:%s", uri, d.start_line, d.start_col,
        d.end_line or 0, d.end_col or 0, tostring(d.severity),
        tostring(d.message or ""), tostring(d.source or ""), tostring(d.code or ""))
      seen[base] = (seen[base] or 0) + 1
      rows[#rows + 1] = {
        text = string.format("%s:%d:%d  %s  %s", shown, d.start_line + 1,
          d.start_col + 1, d.severity, (d.message:gsub("\n.*$", ""))),
        item = { uri = uri, line = d.start_line, col = d.start_col },
        id = base .. "#" .. seen[base],
      }
    end
    return #diags
  end
  local buffer_count = 0
  if here_uri then
    local at = #rows + 1
    buffer_count = push_uri(here_uri)
    table.insert(rows, at, { text = string.format("This buffer (%d):", buffer_count) })
  else
    rows[#rows + 1] = { text = "This buffer: no file" }
  end
  local others = {}
  for _, uri in ipairs(pmacs.diag.uris()) do
    if uri ~= here_uri and pmacs.diag.count(uri) > 0 then
      if here_root then
        local other_path = pmacs.lsp.path_for_uri(uri)
        if other_path and project_root_of(other_path) == here_root then
          others[#others + 1] = uri
        end
      else
        others[#others + 1] = uri
      end
    end
  end
  table.sort(others)
  rows[#rows + 1] = { text = "" }
  local at = #rows + 1
  local project_count = 0
  for _, uri in ipairs(others) do project_count = project_count + push_uri(uri) end
  table.insert(rows, at, { text = string.format("Project (%d):", project_count) })
  return rows
end

function pmacs.lsp.diagnostics()
  -- Capture the source before the panel takes focus; `diagnostic_rows`
  -- then retains it while the panel is focused.
  local src = active_buffer_uri()
  if src then diagnostics_source_uri = src end
  local rows = diagnostic_rows()
  pmacs.listview.open {
    name = DIAGNOSTICS_PANEL,
    header = "Diagnostics   RET visit  n/p move  g refresh  q quit",
    rows = rows,
    on_visit = visit_location,
    on_refresh = diagnostic_rows,
  }
  -- The panel opens seated on its first data line, the buffer's section
  -- label, which visits nothing; when the buffer has a diagnostic, RET
  -- should land on it at once.
  if rows[2] and rows[2].item then pmacs.editor.move_down() end
end

pmacs.command.define {
  name = "lsp.diagnostics",
  description = "List the diagnostics for the active buffer and the project in *diagnostics*; RET visits.",
  fn = pmacs.lsp.diagnostics,
}

-- Refresh on publish: a subscriber for every server, at module load, so
-- the panel follows the store wherever the panel is shown. Cheap when
-- the panel is not open: `rerender` finds no live panel and returns.
-- And on an edit that changed the store without a publish (E7c fix 2):
-- deleting a diagnostic's whole text drops it from the store as the
-- edit is recorded, and the store's epoch moves; the after-edit hook
-- re-renders when the active document's epoch is not the one the panel
-- last rendered for, which the publish subscriber records too --- the
-- epoch moves on a publish as well, and the drop can be the first
-- edit after one.
local diagnostics_epoch_rendered = {}

pmacs.lsp.on_notification("textDocument/publishDiagnostics", function(_sid, params)
  local uri = type(params) == "table" and params.uri or nil
  if type(uri) == "string" then
    local ok, epoch = pcall(pmacs.diag.epoch, uri)
    if ok then diagnostics_epoch_rendered[uri] = epoch end
  end
  pcall(pmacs.listview.rerender, DIAGNOSTICS_PANEL)
end)

pmacs.hook.add("buffer.after-edit", function()
  local uri = active_buffer_uri()
  if not uri then return end
  local ok, epoch = pcall(pmacs.diag.epoch, uri)
  if not ok or diagnostics_epoch_rendered[uri] == epoch then return end
  diagnostics_epoch_rendered[uri] = epoch
  pcall(pmacs.listview.rerender, DIAGNOSTICS_PANEL)
end)

pmacs.command.define {
  name = "lsp.go-to-definition",
  description = "Jump to the definition of the symbol under the cursor (LSP).",
  fn = pmacs.lsp.go_to_definition,
}

-- E10v.4b (#480): restart the active buffer's server at the user's word.
-- A server that holds the right text and publishes nothing (HLS 2.4.0.0
-- after a burst typed during its setup) came back only when its process
-- was killed, 21 of 21 in E10v.4's table; a save and a close and reopen
-- never did. The restart reopens every document attached to it (E10v.3)
-- and starts its crash count over, as opening a file again does.
function pmacs.lsp.restart_server()
  local buf = pmacs.window.buffer()
  local rec = buf and attachments[tostring(buf)]
  if not rec then
    pmacs.editor.set_status(no_server_status())
    return
  end
  local label = tostring(rec.server)
  for _, info in ipairs(pmacs.lsp.list()) do
    if tostring(info.id) == tostring(rec.server) then label = info.label or label end
  end
  local ok, err = pcall(pmacs.lsp.restart, rec.server)
  if ok then
    user_restarts[tostring(rec.server)] = true
    pmacs.editor.set_status("LSP: restarting " .. label)
  else
    pmacs.editor.set_status("LSP: " .. tostring(err))
  end
end

pmacs.command.define {
  name = "lsp.restart",
  description = "Restart the active buffer's language server, sending it the open documents again.",
  fn = pmacs.lsp.restart_server,
}

pmacs.command.define {
  name = "lsp.format-buffer",
  description = "Format the active buffer through the attached LSP server.",
  fn = pmacs.lsp.format_buffer,
}

pmacs.command.define {
  name = "lsp.hover-doc",
  description = "Show the full hover documentation in a *lsp-help* panel.",
  fn = pmacs.lsp.hover_doc,
}

pmacs.command.define {
  name = "lsp.hover",
  description = "Surface the hover documentation for the symbol under the cursor.",
  fn = pmacs.lsp.hover_at_cursor,
}

pmacs.command.define {
  name = "lsp.signature-help",
  description = "Surface the signature of the function call at the cursor.",
  fn = pmacs.lsp.signature_help_at_cursor,
}

pmacs.command.define {
  name = "lsp.find-references",
  description = "Find references to the symbol under the cursor (LSP).",
  fn = pmacs.lsp.find_references,
}

pmacs.command.define {
  name = "lsp.workspace-symbols",
  description = "Search the workspace's symbols by name (LSP) and list them in *workspace-symbols*.",
  fn = function() pmacs.lsp.workspace_symbols() end,
}

pmacs.command.define {
  name = "lsp.document-symbols",
  description = "List the symbols (outline) of the active buffer (LSP).",
  fn = pmacs.lsp.document_symbols,
}

pmacs.command.define {
  name = "lsp.rename",
  description = "Rename the symbol under the cursor across the workspace (LSP).",
  fn = pmacs.lsp.rename,
}

pmacs.command.define {
  name = "lsp.code-actions",
  description = "Apply a code action for the symbol/range under the cursor (LSP).",
  fn = pmacs.lsp.code_actions,
}

pmacs.command.define {
  name = "lsp.inlay-hints",
  description = "Fetch inlay hints (inferred types / parameter names) for the buffer (LSP).",
  fn = pmacs.lsp.inlay_hints,
}

pmacs.command.define {
  name = "lsp.semantic-tokens",
  description = "Fetch semantic tokens (type-aware classification) for the buffer (LSP).",
  fn = pmacs.lsp.semantic_tokens,
}

-- T M4.5 L1 — unwind the cross-file jump ring. Pairs with the
-- `pmacs.editor.push_jump()` every navigation action records before
-- it moves the cursor.
pmacs.command.define {
  name = "lsp.jump-back",
  description = "Return to the location before the last LSP navigation jump.",
  fn = function()
    if not pmacs.editor.jump_back() then
      pmacs.editor.set_status("LSP: jump ring empty")
    end
  end,
}

-- Default chords. M-. follows the cross-editor convention for
-- go-to-definition; the others sit on `C-c` to keep printable letters
-- self-inserting. The user can override or unbind any of these from
-- init.lua.
pmacs.keymap.bind { scope = "global", sequence = "M-.",   command = "lsp.go-to-definition" }
pmacs.keymap.bind { scope = "global", sequence = "M-?",   command = "lsp.find-references" }
pmacs.keymap.bind { scope = "global", sequence = "M-,",   command = "lsp.jump-back" }
pmacs.keymap.bind { scope = "global", sequence = "C-c o", command = "lsp.document-symbols" }
pmacs.keymap.bind { scope = "global", sequence = "C-c r", command = "lsp.rename" }
pmacs.keymap.bind { scope = "global", sequence = "C-c a", command = "lsp.code-actions" }
pmacs.keymap.bind { scope = "global", sequence = "C-c i", command = "lsp.inlay-hints" }
pmacs.keymap.bind { scope = "global", sequence = "C-c y", command = "lsp.semantic-tokens" }
pmacs.keymap.bind { scope = "global", sequence = "C-c h", command = "lsp.hover" }
pmacs.keymap.bind { scope = "global", sequence = "C-c H", command = "lsp.hover-doc" }
pmacs.keymap.bind { scope = "global", sequence = "C-c s", command = "lsp.signature-help" }
pmacs.keymap.bind { scope = "global", sequence = "C-c f", command = "lsp.format-buffer" }

-- Diagnostic navigation (task #23, M4.6 surface) -----------------------------
--
-- Emacs's `M-g n` / `M-g p` jump between compile/next-error locations. We
-- reuse the chord for LSP diagnostics: walk the diag store for the active
-- buffer's URI and move the cursor to the next/previous diagnostic. Wraps
-- around (`pmacs.diag.next`'s default), so repeated taps cycle.
local function navigate_diagnostic(direction)
  local rec = attached_for_active()
  if not rec then
    pmacs.editor.set_status("diag: no LSP server for active buffer")
    return
  end
  local line = pmacs.editor.cursor_line()
  local col = pmacs.editor.cursor_col()
  local found
  if direction == "next" then
    found = pmacs.diag.next(rec.uri, line, col)
  else
    found = pmacs.diag.previous(rec.uri, line, col)
  end
  if not found then
    pmacs.editor.set_status("diag: no diagnostics in buffer")
    return
  end
  pmacs.editor.push_jump()
  move_active_cursor_to(found.start_line, found.start_col)
  pmacs.editor.set_status(string.format("diag (%s): %s",
    found.severity or "?", found.message or ""))
end

pmacs.command.define {
  name = "diag.next",
  description = "Jump to the next diagnostic in the active buffer (wraps).",
  fn = function() navigate_diagnostic("next") end,
}

pmacs.command.define {
  name = "diag.previous",
  description = "Jump to the previous diagnostic in the active buffer (wraps).",
  fn = function() navigate_diagnostic("previous") end,
}

pmacs.keymap.bind { scope = "global", sequence = "M-g n", command = "diag.next" }
pmacs.keymap.bind { scope = "global", sequence = "M-g p", command = "diag.previous" }

-- Resource reconciliation ---------------------------------------------------
--
-- dired Stage 2a, §5. A rename or delete moves or destroys a path that
-- FOURTEEN URI-keyed store families, the `documents` mirror, the pending
-- response routes and the attached diagnostic overlays are all keyed by.
-- `EditorCore` reconciles the buffer's own path and name; these two
-- subscribers reconcile the LSP layer, which is buffer-keyed here
-- (`rec.uri` is cached per buffer and read at dozens of sites, so ONE
-- rebind reaches all of them) and URI-keyed in Rust.
--
-- These subscribers are independent of every other `resource.renamed`
-- consumer by construction: this one touches URI-keyed state, dired's
-- touches its own handle table, and neither reads what the other wrote.
-- That matters because `all-must-succeed` does NOT abort the fan-out —
-- `run_all_must_succeed` collects each callback's error and continues —
-- so a subscriber may not rely on a raising peer to stop the sequence,
-- and the ordered teardown below is ordered INTERNALLY rather than by
-- registration.

-- Every attachment whose document is `path` or lies beneath it, as
-- `{ key, rec, path }`. Resolved through `path_for_uri` and compared
-- with `paths_related`, so the comparison is component-aware and runs on
-- the same canonical form the buffer registry keys on.
local function attachments_under(path)
  local out = {}
  for key, rec in pairs(attachments) do
    local rec_path = rec.uri and pmacs.lsp.path_for_uri(rec.uri)
    if rec_path and paths_related(rec_path, path) then
      out[#out + 1] = { key = key, rec = rec, path = rec_path }
    end
  end
  return out
end

-- Journey Stage 1b-2: the same query for FAILED buffers, which have no
-- attachment by construction and are therefore invisible to
-- `attachments_under`. Matches on the path the projection was recorded
-- against, exactly as the attachment query matches on the cached
-- `rec.uri` — the buffer's own path has already been rebound by the time
-- `resource.renamed` fires.
local function failed_projections_under(path)
  local out = {}
  for bkey, entry in pairs(failed_attachments) do
    if entry.path and paths_related(entry.path, path) then
      out[#out + 1] = bkey
    end
  end
  return out
end

-- How many attributed failures one status line spells out before
-- collapsing the rest into a count.
local RESOURCE_REPORT_LIMIT = 2

-- A failure collector for a reconciliation fan-out.
--
-- **Why this exists rather than a bare `pcall` per step.** Every step
-- below is fallible for reasons outside this file's control -- a stale
-- server id makes `forget_uri` raise, a stopped server makes `did_close`
-- raise -- and an IGNORED `pcall` makes the hook callback RETURN
-- SUCCESSFULLY. `resource.renamed` and `resource.deleted` are
-- `all-must-succeed`, so the registry's error logger is the mechanism
-- that surfaces a failing subscriber; a callback that swallows its own
-- failures gives that logger nothing to log, and the concrete outcome is
-- silent: `forget_uri` fails, the callback carries on, and the old
-- stores, routes and `documents` entry stay live under a URI the editor
-- no longer holds.
--
-- It must NOT abort the loop. One unreachable server must not leave
-- every other attachment unreconciled, so failures accumulate and are
-- raised once, after every attachment has been processed.
local function failure_sink(hook_name)
  local sink = { hook = hook_name, items = {} }

  -- Run `fn(...)`, and on a raise record it attributed to `what`.
  -- Returns `ok, value` like `pcall`, so a caller can branch.
  function sink:step(what, fn, ...)
    local ok, value = pcall(fn, ...)
    if not ok then
      self.items[#self.items + 1] = string.format("%s: %s", what, tostring(value))
    end
    return ok, value
  end

  -- Report everything collected, on BOTH channels, and raise.
  --
  -- The raise is what the `all-must-succeed` logger needs in order to
  -- write an attributed record to *errors*; the status line is what the
  -- user actually sees, because stale LSP state looks like the editor
  -- quietly breaking. `pmacs.error` is deliberately not used: it is
  -- defined only by a test stub, so writing there would reproduce the
  -- silence this replaces.
  function sink:finish()
    if #self.items == 0 then return end
    local shown, n = {}, #self.items
    for i = 1, math.min(n, RESOURCE_REPORT_LIMIT) do shown[i] = self.items[i] end
    local summary = table.concat(shown, "; ")
    if n > #shown then
      summary = summary .. string.format("; and %d more", n - #shown)
    end
    pcall(pmacs.editor.set_status,
      string.format("LSP %s: %d reconciliation failure%s -- %s",
        self.hook, n, (n == 1 and "" or "s"), summary))
    error(string.format("%s: %s", self.hook, table.concat(self.items, "; ")), 0)
  end

  return sink
end

pmacs.hook.add("resource.renamed", function(old_path, new_path)
  if type(old_path) ~= "string" or type(new_path) ~= "string" then return end
  -- A failed buffer's projection asserts "this buffer's server failed
  -- for affinity K". After a rename that is no longer known to hold —
  -- the new path may be in a different project, or none — so it is
  -- CLEARED rather than re-keyed. Re-keying would assert a failure at a
  -- location where none was observed. Clearing degrades to "we no longer
  -- know", which renders as no marker; the next attach re-establishes
  -- the truth.
  for _, bkey in ipairs(failed_projections_under(old_path)) do
    clear_failed_buffer(bkey)
  end
  local sink = failure_sink("resource.renamed")
  for _, hit in ipairs(attachments_under(old_path)) do
    local key, rec, old_uri = hit.key, hit.rec, hit.rec.uri
    -- The buffer's own path was rebound before this hook fired, so ask
    -- it rather than reconstructing the tail ourselves. A buffer that
    -- somehow lost its path (killed, unbound) cannot be re-opened, and
    -- falls through to the teardown-only path below. Not routed through
    -- the sink: a pathless buffer is a legitimate state here, not a
    -- reconciliation failure.
    local ok_path, new_buf_path = pcall(function() return rec.buffer:path() end)
    local new_uri = (ok_path and new_buf_path) and file_uri_for(new_buf_path) or nil

    -- 1. Flush any pending didChange for the OLD uri, so the server is
    --    not left holding an edit it can no longer attribute.
    sink:step("flush didChange for " .. old_uri, flush_did_change_for, rec)
    pending_did_change[key] = nil

    -- 2. didClose the old uri — this removes the open-document
    --    registration and nothing else.
    sink:step("didClose " .. old_uri, pmacs.lsp.did_close, rec.server, old_uri)

    -- 3. Purge the routes, drain their awaiters, and clear all fourteen
    --    stores plus `documents` for the old key. Runs against the OLD
    --    server, which matters when step 4 picks a different one.
    --    A failure here is the one that most needs reporting: the
    --    callback would otherwise continue with the old stores, routes
    --    and `documents` entry all still live.
    sink:step("forget_uri " .. old_uri, pmacs.lsp.forget_uri, rec.server, old_uri)

    if not new_uri then
      attachments[key] = nil
      styled_buffers[key] = nil
      diag_viewed_buffers[key] = nil
    else
      -- 4. Re-run ensure_server. Server affinity keys on the detected
      --    project root, so a rename ACROSS roots needs a different
      --    server; a same-root rename reuses the existing one.
      local ok_sid, sid = sink:step("ensure_server for " .. new_buf_path,
        ensure_server, rec.language, new_buf_path)
      if not (ok_sid and sid) then
        attachments[key] = nil
        styled_buffers[key] = nil
        diag_viewed_buffers[key] = nil
      else
        -- 5. didOpen the new uri with the buffer's current text and a
        --    fresh version. This also reclaims the tombstone for
        --    exactly (server, new uri).
        rec.server = sid
        rec.uri = new_uri
        rec.version = 1
        local ok_text, text = sink:step("read " .. new_uri, buffer_text, rec.buffer)
        -- E6b.1: the recorder logs under the buffer's path as it stands
        -- at each edit, so it already writes to the new URI; opening the
        -- log here makes the didOpen below its edit zero.
        sink:step("track edits for " .. new_uri, pmacs.lsp._track_edits, rec.buffer, new_uri)
        local ok_open, opened = sink:step("didOpen " .. new_uri, pmacs.lsp.did_open,
          sid, new_uri, rec.version, ok_text and text or "")
        if ok_open and type(opened) == "number" then rec.version = opened end
        -- 6. Re-root the diagnostic overlays. `DiagnosticView.uri` is
        --    set once at construction and is private, so this is the
        --    only way to move it — and the sweep reaches PASSIVE
        --    windows, which the attach path cannot, while preserving
        --    each overlay's position in the composition order.
        sink:step("re-root diagnostics to " .. new_uri,
          pmacs.diag._rename_resource, old_uri, new_uri)
      end
    end
  end
  -- Raised only after EVERY attachment has been processed: one
  -- unreachable server must not leave the rest unreconciled.
  sink:finish()
end)

pmacs.hook.add("resource.deleted", function(path)
  if type(path) ~= "string" then return end
  -- Same disposition as rename, for the stronger reason that the path is
  -- gone entirely.
  for _, bkey in ipairs(failed_projections_under(path)) do
    clear_failed_buffer(bkey)
  end
  local sink = failure_sink("resource.deleted")
  for _, hit in ipairs(attachments_under(path)) do
    local key, rec = hit.key, hit.rec
    -- No flush: the document is gone, and shipping a didChange for a
    -- file the server can no longer read buys nothing.
    pending_did_change[key] = nil
    sink:step("didClose " .. rec.uri, pmacs.lsp.did_close, rec.server, rec.uri)
    sink:step("forget_uri " .. rec.uri, pmacs.lsp.forget_uri, rec.server, rec.uri)
    -- Drop the record unconditionally, INCLUDING after a failure above.
    -- The buffer may be gone entirely (an unmodified visited file is
    -- killed), in which case a retained record is a dangling handle that
    -- `repull_for_attachments` would iterate; and a modified buffer kept
    -- alive has no file to analyze until it is saved, which re-attaches
    -- through the ordinary path. Keeping a record whose teardown failed
    -- would be strictly worse than dropping it: the failure is reported
    -- either way, and a retained one is re-swept every refresh.
    attachments[key] = nil
    styled_buffers[key] = nil
    diag_viewed_buffers[key] = nil
  end
  sink:finish()
end)
