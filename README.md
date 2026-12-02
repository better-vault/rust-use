<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://shieldcn.dev/header/surface.svg?title=rust-use&amp;subtitle=A+library+of+behaviors+for+agents+to+build+and+drive+user+interfaces&amp;logo=https%3A%2F%2Fraw.githubusercontent.com%2Fbetter-vault%2Frust-use%2Fmain%2F.github%2Fassets%2Flogo-dark.png&amp;mode=dark&amp;align=center&amp;font=geist-mono&amp;border=false" />
    <img alt="rust-use — a library of behaviors for agents to build and drive user interfaces" src="https://shieldcn.dev/header/surface.svg?title=rust-use&amp;subtitle=A+library+of+behaviors+for+agents+to+build+and+drive+user+interfaces&amp;logo=https%3A%2F%2Fraw.githubusercontent.com%2Fbetter-vault%2Frust-use%2Fmain%2F.github%2Fassets%2Flogo-light.png&amp;mode=light&amp;align=center&amp;font=geist-mono&amp;border=false" />
  </picture>
</p>

<p align="center">
  <a href="https://crates.io/crates/rust-use"><img alt="crates.io version and downloads" src="https://shieldcn.dev/group/crates/v/rust-use+crates/d/rust-use.svg?variant=branded&amp;size=xs" /></a>
  <a href="https://docs.rs/rust-use"><img alt="docs.rs" src="https://shieldcn.dev/badge/docs.rs-rust--use-000.svg?logo=docsdotrs&amp;variant=branded&amp;size=xs" /></a>
  <a href="https://github.com/better-vault/rust-use"><img alt="GitHub stars, license, contributors and last commit" src="https://shieldcn.dev/group/github/better-vault/rust-use/stars+github/better-vault/rust-use/license+github/better-vault/rust-use/contributors+github/better-vault/rust-use/last-commit.svg?variant=branded&amp;size=xs" /></a>
</p>

<p align="center">
  Behaviors, not pixels · One snapshot, one action · Built for GPUI.<br />
  Agents drive your Rust UI in a few calls instead of dozens.
</p>

<p align="center">
  <a href="https://docs.rs/rust-use"><b>Documentation</b></a> ·
  <a href="#getting-started">Installation</a> ·
  <a href="#behaviors">Behaviors</a> ·
  <a href="#agents">Agents</a> ·
  <a href="#benchmark">Benchmark</a> ·
  <a href="#example-the-chess-demo">Chess demo</a>
</p>

---

**rust-use is a Rust library of UI behaviors that agents use to build and drive user
interfaces.** Selection, focus, toggles, lists, popups and drag-and-drop are written once as
behaviors. You compose them into components with a derive macro, and every component you mount is
something an agent can see and operate by name, with no screenshots, accessibility-tree crawling
or pixel clicks.

It is built for [GPUI](https://gpui.rs), the GPU-accelerated UI framework behind Zed, and the core
has no UI dependency at all.

<p align="center">
  <img src=".github/assets/race.gif" width="960" alt="Two chess windows side by side, each played by Claude Code from the same prompt. Left, through generic UI automation over MCP, the agent is still clicking squares after 30 seconds. Right, through rust-use over MCP, the game finished in checkmate after 8.5 seconds." />
</p>

<p align="center">
  <sub>Claude Code plays the same game in the same app, started at the same moment. Left: generic UI
  automation over MCP. Right: rust-use over MCP. Real time, not sped up. Knowing the game in
  advance, the rust-use agent read the screen once and played it in three batched <code>act</code>
  calls; one call per move, as in a game it decides as it goes, is still 43× leaner on the wire.
  <a href=".github/assets/race.mp4">Full-quality video</a> · <a href="#benchmark">numbers</a></sub>
</p>

> [!WARNING]
> **rust-use is in beta.** It is pre-1.0, and APIs, the compact format and the set of behaviors may
> change between minor releases (0.1 → 0.2) while the design settles. Pin a minor version, read the
> [changelog](CHANGELOG.md) before upgrading, and please
> [report what breaks](https://github.com/better-vault/rust-use/issues/new?template=bug_report.yml).

## Why rust-use

- 🎯 **Behaviors, not pixels.** An agent calls `board move e2e4`, not "find the square, click
  it, find the other square, click it".
- 🪶 **Token-lean by design.** The compact snapshot uses one line per component. After an action,
  the agent gets back only the lines that changed, not the whole screen again.
- ⚡ **In-process and native.** The bridge runs inside your app. Agents reach it over a local
  socket through the `rust-use` CLI, with no MCP server process in between. An MCP shim is there
  for clients that need it.
- 🛡️ **Every agent change is marked and can be vetoed.** Changes carry
  `ChangeSource::Agent` and pass through your `allow` hook first.
- 🧩 **One derive, zero boilerplate.** `#[derive(Primitive)]` plus `#[actions]` turns a plain
  struct and its methods into an agent-drivable component. The doc comments become what the
  agent reads.
- 📦 **One crate to add.** Run `cargo add rust-use` and import `rust_use::prelude::*`. Features
  stay additive and `unsafe` is forbidden.

## Getting started

Needs Rust 1.88+.

```sh
cargo add rust-use
```

With the GPUI adapter:

```sh
cargo add rust-use --features gpui
```

| Feature | Default | What it adds |
| --- | --- | --- |
| `macros` | ✓ | `#[derive(Primitive)]` and `#[actions]` |
| `agent` | ✓ | The agent bridge: `snapshot`, `diff`, `act`, `query`, `allow` |
| `gpui` | | The GPUI adapter |
| `ipc` | | A local socket server so the `rust-use` CLI can drive a running app |
| `mcp` | | The same three tools served over MCP |
| `tauri` | | A Tauri v2 plugin that serves the `Ui` to the webview and to agents |
| `testing` | | Mount components in tests, drive them as a person or agent, and check snapshots |

## Usage

```rust
use rust_use::prelude::*;

/// A button that mutes audio.
#[derive(Primitive, Default)]
struct MuteButton {
    #[agent(value)]
    muted: bool,
}

#[actions]
impl MuteButton {
    /// Mute or unmute.
    fn toggle(&mut self) {
        self.muted = !self.muted;
    }
}

let ui = Ui::new();
ui.mount(MuteButton::default()).label("Mute");

let agent = ui.agent();
println!("{}", agent.snapshot());
// rev 2
// @1 mute-button "Mute" =false !toggle

agent.act("Mute toggle")?;
```

## Behaviors

Behaviors embed into a component with `#[behavior]`. Their state and actions merge into the
component's own.

- **Input**: `Press`, `Toggle`, `Field`, `Range` (a bounded number or a span), `TextInput`
  (text with validation), `InlineEdit` (edit a label in place)
- **Choosing**: `Selection`, `Tabs`, `Combobox` (pick from a long list, or type your own),
  `Menu` (choose an item by path)
- **Collections**: `List` (reorder with `move`, search with `query`), `Transfer` (items between
  named lists, like a kanban board), `Tree` (addressed by path: `select src/agent/format.rs`),
  `Viewport` (track visible rows and scroll to an item)
- **Focus and keys**: `RovingFocus` (lists and 2-D grids), `Typeahead`
- **Overlays**: `Popup`, `Dialog` (confirm or cancel), `Toast` (read or dismiss notifications)
- **Layout**: `Resize` (set the size of a pane)
- **Pointer**: `DragDrop`

[`examples/agent_tour.rs`](crates/rust-use/examples/agent_tour.rs) mounts eight of them on one
settings screen. It sets the email and chooses a menu item in the same `act` as the other settings,
then cancels a dialog opened by the app.

### Coming next

| Release | Behaviors | Also |
| --- | --- | --- |
| **0.4** | `Canvas`, `CellRange` | opening closed tabs on the way to a target, keyboard pattern checks in tests, staged changes, separate keyboard and pointer change sources |
| **Later** | `Calendar`, `Area`, `Form`, `Shortcuts`, `Clipboard` | a GPUI component kit, a model inside the app, more adapters, hardware, 1.0 |

Every one is operated by an agent in a single direct action, such as `select A1:C4` for a block of cells.
See **[ROADMAP.md](ROADMAP.md)** for what each will do, and
[request a behavior](https://github.com/better-vault/rust-use/issues/new?template=feature_request.yml)
to change the order.

## Agents

An agent needs three tools, whichever way it connects:

| Tool | What it does |
| --- | --- |
| `snapshot` | Lists components, up to 100 at a time: ref, kind, label, value and the actions available right now |
| `act` | Runs one or more steps in order and returns only what changed; `atomic` rolls every step back if one fails |
| `query` | Pages through a long option list, such as a country picker, or finds components by kind or text |

It can connect three ways:

- **In process**: `ui.agent()`, for tests and for embedding a model in your app.
- **CLI over a local socket**: `rust-use snapshot`, `rust-use act "board move e2e4"`. Any coding
  agent that can run a shell command can use it, including Claude Code, Codex and Cursor.
- **MCP**: `rust-use mcp` serves the same tools to any MCP client.

**Undo.** The app enables undo with `ui.record_history(&history)` and keeps the returned
subscription alive while the agent works. `undo` restores everything the agent's last
`act` changed, on components marked `#[primitive(checkpoint)]`. Run `rust-use undo` after a batch. It refuses the whole undo if a person
changed any of those components since the batch.

```rust
let ui = rust_use::Ui::new();
let history = rust_use::History::new();
let _recording = ui.record_history(&history);
```

**Wait.** `rust-use wait` blocks until the app changes, then returns a diff. It returns
immediately if changes are already available, or returns the current revision after the timeout.

```sh
rust-use wait --timeout 5000
```

**Sections and labels.** Use `handle.section("Settings")` to group a component. An agent can
qualify a label with its section or match labels by whole words, ignoring case and accents.
For example, `cafe` finds “Café”.

```sh
rust-use act '"Settings > Volume" set 40'
rust-use act 'cafe toggle'
```

**Pending approvals and errors.** A snapshot shows `pending=` while an action awaits a person's
approval. It shows `error=` after an agent action fails, until a successful action or direct
update. A component's own error, such as an email validation message, takes precedence.

```text
@1 account "Account" pending=close !!close
@2 email "Email" =jane error="Enter an email address" !set(text)
```

### Keeping agents safe

An agent sees and does only what you allow:

```rust
/// Account settings.
#[derive(Primitive)]
struct Account {
    #[agent(value)]
    email: String,
    #[agent(secret)]
    api_key: String, // an agent sees [redacted]
}

#[actions]
impl Account {
    /// Close the account for good.
    #[action(confirm = "Close this account")]
    fn close(&mut self) { /* … */ }
}
```

- **`#[agent(secret)]`** shows a field as `[redacted]` to every agent.
- **`#[primitive(hidden)]`** or `handle.hide_from_agents()` makes a component invisible and
  unreachable for agents. To an agent it doesn't exist.
- **`#[action(confirm = "…")]`** marks an action that needs a person. An agent sees it as
  `!!close`, and it fails with "needs a person" unless the app installs `Approvals`. With
  `Approvals`, the agent's step waits until someone approves or denies it, or it times out:

```rust
let approvals = Approvals::new();
let _guard = ui.require_approval(&approvals);
// In your UI: list approvals.pending(), then approvals.approve(id) or approvals.deny(id, "not now").
```

- **`allow`** vetoes any agent action by rule, such as `.allow(|r| r.action != "delete")`.

## Testing your components

The testing kit mounts components without a window. Run the same scripts an agent would run and
check the resulting snapshot line with `assert_line!`. A failed assertion prints the full snapshot.

```toml
[dev-dependencies]
rust-use = { version = "0.3", features = ["testing"] }
```

```rust
use rust_use::prelude::*;
use rust_use::testing::{Harness, assert_line};

#[test]
fn agent_can_mute() {
    #[derive(Primitive, Default)]
    #[primitive(no_actions)]
    struct MuteButton {
        #[behavior]
        toggle: Toggle,
    }

    let harness = Harness::new();
    harness.mount(MuteButton::default(), "Mute");
    harness.act_ok("Mute toggle");
    assert_line!(
        harness,
        "Mute",
        r#"@1 mute-button "Mute" =true !toggle !set(on:bool)"#
    );
}
```

## Adding rust-use to an existing GPUI app

You don't rewrite your app. You move the state an agent should be able to operate into
primitives, one component at a time, and your views keep rendering as they do today.

```sh
cargo add rust-use --features gpui,ipc
```

**1. Make the state a primitive.** The struct your view already keeps becomes the primitive, and
the methods your click handlers call become actions:

```rust
use rust_use::prelude::*;

/// The playlist in the sidebar.
#[derive(Primitive)]
struct Playlist {
    #[agent(value)]
    playing: Option<String>,
    #[behavior]
    tracks: List<String>,
}

#[actions]
impl Playlist {
    /// Play a track by title.
    fn play(&mut self, title: String) -> Result<(), ActionError> {
        if !self.tracks.iter().any(|t| *t == title) {
            return Err(ActionError::Rejected(format!("no track named {title}")));
        }
        self.playing = Some(title);
        Ok(())
    }
}
```

**2. Mount it, and keep the view in sync.** Hold one `Ui` for the app. In the view, keep the
handle, bind to the `Ui` so the view re-renders on every change from any source, and read state in
`render`:

```rust
let ui = Ui::new();
let playlist = ui
    .mount(Playlist { playing: None, tracks: List::new(tracks) })
    .label("Playlist");

// In your view's constructor: re-render whenever an agent (or anything else) changes the Ui.
let binding = ui.bind(cx);

// In render: read state through the handle, and send input through the same actions an agent uses.
let playing = playlist.read(|p| p.playing.clone()).flatten();
div().id("play").on_click(playlist.on_click("play", ("Intro",)))
```

**3. Let agents in.** Serve the `Ui` over the local socket when the app starts. Use `allow` to
say what an agent may do:

```rust
let _server = Server::new(&ui)
    .endpoint(Endpoint::new("my-app")?)
    .allow(|request| request.action != "delete")
    .spawn()?;
```

From then on, `rust-use --app my-app snapshot` shows the playlist to any agent, and `rust-use --app
my-app mcp` serves it to MCP clients.

> [!NOTE]
> **Which gpui?** `rust-use-gpui` depends on [`gpui` from crates.io](https://crates.io/crates/gpui)
> (0.2). Many GPUI apps, Zed included, use gpui from Zed's git repository instead, and two gpui
> versions in one build don't mix. If your app is on git gpui, point both at the same source with
> a `[patch.crates-io]` entry for `gpui` in your workspace `Cargo.toml`. Or skip the `gpui`
> feature: `rust-use` itself has no UI dependency, and `ui.subscribe(..)` plus your own
> `cx.notify()` is all the adapter does.

## Tauri apps

```sh
cargo add rust-use --features tauri,ipc
```

```rust
let ui = Ui::new();
// … mount your primitives …
tauri::Builder::default()
    .plugin(rust_use::tauri::builder(ui).serve_ipc("my-app").build())
    .run(tauri::generate_context!())?;
```

The plugin gives the webview `snapshot`, `snapshot_json`, `act`, `invoke` and `query` commands, and
emits `rust-use://changed` whenever the `Ui` changes, so the page re-renders whether a person or an
agent changed it. The page's buttons call `invoke`, which runs as a user action, so people and
agents go through the same actions and the same `allow` checks. Add `"rust-use:default"` to your
window's capability. [The crate README](crates/rust-use-tauri/README.md) has a complete
plain-JavaScript page.

## Benchmark

Claude Code (Sonnet 5.5) plays a complete chess game, the 33-ply
[Opera Game](https://en.wikipedia.org/wiki/Opera_Game), in the running GPUI chess demo. It plays the
same app, the same board and the same prompt through each interface. Every run below ended in
checkmate on the expected position. Values are medians of 3 runs.

| | Tool calls | Input tokens | Time | Cost |
| --- | ---: | ---: | ---: | ---: |
| Generic UI automation (MCP: UI tree + click) | 70 | 139,838 | 31 s | $0.161 |
| **rust-use** (MCP) | **3** | **19,179** | **8 s** | **$0.027** |
| **rust-use** (CLI over a local socket) | **3** | **24,147** | **8 s** | **$0.028** |

That is **23× fewer tool calls, 7.3× fewer input tokens, 3.9× faster and 6× cheaper** for the same
finished game. rust-use over MCP and rust-use over the CLI land in the same place, so the saving
comes from the interface, not the transport. The agent sees one line for the board, and every
`act` returns only what changed.

On the wire, with no model involved, replaying the game through generic automation moves **43×
more tokens** than rust-use with one `act` per move, and **208× more** than a single batched `act`.

Method, fairness notes and the commands to reproduce all of this are in
[`bench/README.md`](bench/README.md). The numbers are self-reported, from one machine.

### A match: Claude Opus 5.5 vs GPT-6.2 Sol

Can models play a real game through rust-use, choosing every move themselves? Opus 5.5 (White) and
Sol 6.2 (Black) played a 10-minute game in the chess demo, both through the same two rust-use
tools and with no engines or internet. Sol chose the sharp Marshall Attack and built a material
lead, but **lost on time on move 23**. Opus used a median of 7 seconds per move against Sol's 23.
Opus's side cost $0.92.

<p align="center">
  <img src="bench/match/results/2026-12-02-opus-vs-sol/replay.gif" width="720" alt="Replay of the Opus vs Sol game in the rust-use chess demo, with both chess clocks." />
</p>

The moves, per-move times, tokens, cost, every turn's raw log and how fairness was enforced are in
[the match write-up](bench/match/results/2026-12-02-opus-vs-sol/README.md).

## Example: the chess demo

A GPUI chess board that Claude Code plays move by move, in three ways: a generic MCP automation
server, the rust-use CLI, and rust-use over MCP. It is the benchmark above, and a working example
of every layer of the library.

```sh
git clone https://github.com/better-vault/rust-use.git
cd rust-use
cargo run -p chess-demo
```

## Contributing

Contributions are welcome. The crates live in [`crates/`](crates), the chess demo in
[`demos/chess`](demos/chess) and the benchmark in [`bench/`](bench).

```sh
cargo test --workspace --all-features                                  # every test
cargo clippy --workspace --all-targets --all-features -- -D warnings   # lint
cargo fmt --all                                                        # format
```

Read **[CONTRIBUTING.md](CONTRIBUTING.md)** before opening a pull request, and please follow the
**[Code of Conduct](CODE_OF_CONDUCT.md)**.

## Community

- **[Report a bug](https://github.com/better-vault/rust-use/issues/new?template=bug_report.yml)** or
  **[request a behavior](https://github.com/better-vault/rust-use/issues/new?template=feature_request.yml)**
- **[Ask a question](https://github.com/better-vault/rust-use/discussions)** in Discussions
- Star the repo if rust-use is useful to you. Stars are how other people find it.
- **[Sponsor the project](https://github.com/sponsors/Khalidabdi1)** to keep it moving

## Contributors

Thank you to everyone who has shipped something here. If you would like to join them,
**[CONTRIBUTING.md](CONTRIBUTING.md)** is the place to start.

<p align="center">
  <a href="https://github.com/Khalidabdi1" title="@Khalidabdi1"><img src="https://github.com/Khalidabdi1.png?size=112" width="56" height="56" alt="@Khalidabdi1" /></a>
</p>

## License

[MIT](LICENSE) © Khalid Abdi
