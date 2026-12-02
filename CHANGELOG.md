# Changelog

Notable changes to [`rust-use`](https://crates.io/crates/rust-use) and its crates.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
follows [semantic versioning](https://semver.org/spec/v2.0.0.html). Before 1.0, a minor release
(0.2.0, 0.3.0) may change the API, and a patch (0.1.1) is a fix that leaves it alone.

## [0.3.0] — 2026-12-02

Text, overlays, menus and big lists; undo and waiting for agents; forgiving refs; and a testing kit.
Still beta.

### Added

- **Text input and inline editing.** `TextInput` supports character-indexed editing, selection,
  validation and submit history. `InlineEdit` keeps a draft for people and lets an agent commit an
  edit in one action.
- **Dialogs and notifications.** Agents can `confirm` or `cancel` an open `Dialog`. `Toast`
  queues messages with levels and optional expiry. Agents can read the newest message, query the
  queue and dismiss messages by id.
- **Menu paths.** `Menu` can choose a path such as `File/Export/PDF` from a closed or open menu.
  Query lists enabled leaf items and their shortcuts.
- **Viewports and resizable panes.** `Viewport` tracks visible rows, supports `scroll_to` and can
  follow the end of a log. `Resize` sets a pane's size within its limits and adjusts its neighbor.
- **Pending approvals and action errors.** Snapshots show `pending=<action>` while an action
  awaits approval and `error="…"` after a failed action. A component's own error takes precedence.
- **Undo for agent batches.** With `Ui::record_history` enabled, `undo` restores the last agent
  batch on checkpointable components, subject to `allow`. It refuses the undo if a touched
  component has since changed. The chess demo records history.
- **Wait for changes.** `Agent::wait` and `rust-use wait` return a diff when the revision advances,
  or the current revision on timeout. A waiting IPC request blocks only its own connection.
- **Sections and label matching.** Group components with `Handle::section` and address them as
  `"Settings > Volume"`. Labels also match by whole words, ignoring case and accents.
- **Testing kit.** The `testing` feature adds `Harness` for agent and person actions,
  `assert_line!` for snapshot assertions, and `Recorder` for events and change sources.

### Changed

- **Rejected edits can still change visible state.** Diffs now include changes made by a
  rejected `TextInput` or `InlineEdit` action, such as an invalid value or a validation error.
- **Ambiguous refs list sections.** `ResolveError::Ambiguous` lists each candidate's section
  when set, along with its label or kind and id.

### Fixed

- **CI catches files written by a build.** The macOS build checks for a clean working tree to
  catch generated files that could prevent publishing.

## [0.2.0] — 2026-11-28

Five new behaviors, ways to keep secrets and risky actions away from agents, atomic scripts, a
Tauri plugin, and fixes from a review of 0.1. Still beta.

### Added

- **Five behaviors.** `Transfer` moves items between named lists, kanban-style, with one
  `move <item> <list>`. `Tree` is addressed by path (`select src/agent/format.rs`), and `query`
  reaches into collapsed branches. `Range` is a bounded number, or a span with two thumbs, that
  clamps and snaps to its step. `Tabs` selects a tab and says which panel to show. `Combobox` picks
  from a long list, or takes free text, and suggests close options when a pick doesn't match.
  [`examples/agent_tour.rs`](crates/rust-use/examples/agent_tour.rs) changes all five with one `act`.
- **Agent safety.** `#[agent(secret)]` shows a field as `[redacted]` to agents.
  `#[primitive(hidden)]` and `Handle::hide_from_agents()` make a component invisible and
  unreachable for agents. `#[action(confirm = "…")]` marks an action that needs a person: agents see
  it as `!!name`, and it is refused unless the app installs `Approvals`, which holds the agent's
  step until someone approves or denies it, or a timeout passes.
- **Atomic `act`.** A script that starts with `atomic` (`act --atomic`, `atomic: true` over MCP,
  `Script::atomic()`) rolls every touched component back if any step fails, and replies
  `rolled back`. Components opt in with `#[primitive(checkpoint)]`. While a batch runs, other
  writes to its components are refused rather than silently undone.
- **`rust-use-tauri`** (feature `tauri`). A Tauri v2 plugin: the webview gets `snapshot`,
  `snapshot_json`, `act`, `invoke` and `query`, and a `rust-use://changed` event whenever the `Ui`
  changes. Buttons in the page go through `invoke` as user actions, sharing the agent's path and
  `allow` checks. It builds without a webview dependency.
- **Snapshot paging and component search.** A snapshot returns at most 100 components (set with
  `--limit`) and ends with `more <n> from=@<id>`. `query --kind` and `query --text` find components
  across the screen.
- **`hello`.** It returns the crate version, a per-`Ui` session id and the revision.

### Changed

- **`ActionSpec` and `ParamSpec` are `#[non_exhaustive]`.** Build them with `ActionSpec::new(..)` and
  `ParamSpec::new(..)` (plus `.confirm(..)` and `.optional()`) instead of struct literals. This only
  affects code that implements `Behavior` by hand.
- **`Behavior` has two new provided methods**: `queryable()` and `owns()`. Hand-written behaviors
  that answer `query` should return `true` from `queryable()`.

### Fixed

- **Snapshots of large lists were slow.** Every snapshot ran a query on every component, and a
  `List` serialized all its items to count them. A snapshot with a 100,000-row list now takes about
  a microsecond.
- **The CLI's `diff` went stale after an app restart.** It now notices the new session and shows
  the whole screen, with a notice.
- **An empty value showed as `=null`.** It is now omitted, as FORMAT.md specifies.
- **The published `rust-use-core` couldn't run its own tests**, because one needed a stripped
  dev-dependency.

## [0.1.1] — 2026-11-27

Documentation only; no code changes.

### Added

- **A README for every crate on crates.io.** `rust-use-core`, `rust-use-macros`, `rust-use-agent`,
  `rust-use-gpui` and `rust-use-cli` each say what they hold and point to the `rust-use` facade.
- **A roadmap** ([`ROADMAP.md`](ROADMAP.md)) for the behaviors and adapters planned for 0.2, 0.3
  and later, summarised in the README.

### Changed

- **The README's race video caption** explains that the rust-use agent batched its moves, and how
  one call per move compares.
- **The README names the shipped behaviors** by their types (`Field`, `RovingFocus`, …).

## [0.1.0] — 2026-11-27

The first release, in beta. rust-use is a library of behaviors for agents to build and drive user
interfaces. You describe a component as a Rust struct and its methods, mount it, and an agent can
see it and operate it by name. Against generic UI automation over MCP, Claude Code finished a
full chess game in the demo with 23× fewer tool calls, 7.3× fewer input tokens, in a quarter of the
time and at a sixth of the cost.

Install with `cargo add rust-use`. Six crates ship together at this version: `rust-use` (the facade
you depend on), `rust-use-core`, `rust-use-macros`, `rust-use-agent`, `rust-use-gpui` and
`rust-use-cli`.

### Added

- **The core.** A thread-safe `Ui` registry of mounted components with stable ids (`@1`, `@2`),
  labels and per-component revisions. Every change goes through an action that carries a
  `ChangeSource` (user, agent or program), can be vetoed by an interceptor beforehand, and is
  announced to subscribers afterwards. Typed `Handle`s give app code direct access.
- **`#[derive(Primitive)]` and `#[actions]`.** A struct's fields become what an agent sees (a
  value, attributes and flags, with renames and skips), and its `&mut self` methods become actions
  whose parameter types and doc comments are what the agent reads. Misuse fails to compile with a
  message that says how to fix it.
- **Nine behaviors** to embed with `#[behavior]`: `Press`, `Toggle`, `Field`, `Selection`, `List`
  (searchable through `query`), `RovingFocus` (lists and 2-D grids), `Typeahead`, `Popup` and
  `DragDrop`. Agents get direct actions, such as focusing an index or dropping from one item onto
  another, rather than key or pointer sequences.
- **The agent bridge.** `snapshot`, `diff`, `act` and `query` over a compact, line-oriented text
  format ([`FORMAT.md`](crates/rust-use-agent/FORMAT.md)): one line per component and only the
  actions available right now. An `act` reply carries what changed, so an agent never needs a
  follow-up snapshot. Failed steps name the step and list what is available. `allow` vetoes agent
  actions.
- **IPC** (feature `ipc`). A local socket, or a named pipe on Windows, that serves a running app to
  out-of-process agents in about 85 µs per fresh connection and snapshot, with app-specific commands
  and a request observer.
- **The `rust-use` CLI.** `snapshot`, `diff`, `act`, `query`, `raw` and `list` against a running
  app, keeping `diff` incremental across invocations, so any agent that can run a shell command
  can drive a rust-use app.
- **An MCP shim** (feature `mcp`, and `rust-use mcp`). The same three tools for any MCP client,
  with descriptions kept short because they are paid for on every request.
- **The GPUI adapter** (feature `gpui`). `ui.bind(cx)` re-renders a view whenever the `Ui` changes
  from any thread, and `handle.on_click(..)` sends GPUI input through the same actions an agent
  uses. Shaders compile at runtime by default, so building on macOS does not need Xcode's separate
  Metal Toolchain.
- **The chess demo and benchmark.** A GPUI chess app that Claude Code plays through generic UI
  automation, through the rust-use CLI and through rust-use over MCP, with live traffic counters,
  a wire replay, a Claude Code runner and a side-by-side race video
  ([`bench/`](bench/README.md)).

[Unreleased]: https://github.com/better-vault/rust-use/compare/v0.2.0...HEAD
[0.3.0]: https://github.com/better-vault/rust-use/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/better-vault/rust-use/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/better-vault/rust-use/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/better-vault/rust-use/releases/tag/v0.1.0
