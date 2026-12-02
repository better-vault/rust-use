# Roadmap

Where rust-use is going after 0.1. Versions are targets, not promises: rust-use is in beta, and
the order changes with what people build. To push something up the list or propose something new,
[open a feature request](https://github.com/better-vault/rust-use/issues/new?template=feature_request.yml)
or start a [discussion](https://github.com/better-vault/rust-use/discussions).

Every new behavior has to clear one bar: an agent operates it with **one direct action**
(`reorder 3 0`, `expand "src"`, `set 40`), never a sequence of keys or pointer moves, and its
snapshot line stays short.

## Shipped

**0.1:** `Press` · `Toggle` · `Field` · `Selection` · `List` · `RovingFocus` (lists and 2-D grids) ·
`Typeahead` · `Popup` · `DragDrop` · the agent bridge (`snapshot`, `diff`, `act`, `query`,
`allow`) · IPC and the `rust-use` CLI · the MCP shim · the GPUI adapter

**0.2:** `Transfer` (items between named lists; reordering within one list is `List`'s `move`) ·
`Tree` (addressed by path) · `Range` · `Tabs` · `Combobox` · agent safety (`#[agent(secret)]`,
hidden components, `#[action(confirm)]` with `Approvals`) · atomic `act` · snapshots capped at 100
components with paging, and component search · `rust-use-tauri` · faster snapshots for large lists ·
session ids so the CLI survives app restarts

**0.3:** `TextInput` and `InlineEdit` (validated input and in-place editing) · `Dialog` and
`Toast` (confirmations and notifications) · `Menu` (choose by path) · `Viewport` and `Resize`
(scroll long lists and size panes) · pending approvals and errors in snapshots · undo for agent
batches · `wait` for changes · section-qualified refs and forgiving label matching ·
`rust_use::testing` for driving components and checking snapshots

## 0.4 (next)

| Behavior | What an agent can do |
| --- | --- |
| `Canvas` | `pan`, `zoom`, `select` and `move` items by id on a 2-D surface, or `connect` ports between nodes in a diagram |
| `CellRange` | `select` a block of cells and read or paste it as text in a spreadsheet or data grid |

- **Open closed tabs on the way to a target.** An agent can act on a component in one call even
  when its tab starts closed.
- **Keyboard pattern checks in the testing kit.** Tests can catch regressions in how keyboard
  navigation works in lists, menus, tabs, trees and dialogs.
- **Staged changes.** A person can review a batch of proposed changes before committing or
  reverting it.
- **Separate keyboard and pointer change sources.** Tests and change listeners can tell whether
  a person used the keyboard or a pointer.

## Later

| Behavior | What an agent can do |
| --- | --- |
| `Lasso` | `select` every item inside a region |
| `Calendar` | `pick` a date or range, step months, respect disabled days; place spans on a timeline |
| `Area` | `set` a 2-D value: colour pickers, XY pads |
| `Hold` and `SwipeActions` | run what a long press or a swipe would, as one action |
| `Form` | read every field's validity at once, `submit`, `reset` |
| `Shortcuts` | list the app's commands and `run` one by name |
| `Clipboard` | `copy` and `paste` through the app, with the same `allow` checks |
| `Preferences` | read and `set` colour scheme and similar settings, persisted |

- **A component kit.** `rust-use-components`: ready-made GPUI components built from these behaviors
  (Select, Combobox, Dialog, Menu, Tabs, Slider, Toast, Date Picker, Tree, …), unstyled and
  themable, so a GPUI app is agent-ready from its first screen.
- **A model inside the app.** Run Claude in the app itself with the three tools, through the
  Claude API's tool runner, for in-app assistants that act on the UI directly.
- **Accessibility.** Screen-reader announcements and right-to-left layouts in the behaviors that
  need them.
- **Git gpui.** CI against Zed's git gpui as well as crates.io, and a documented way to build with
  either. Many GPUI apps use the git version.
- **More adapters.** Candidates are [Dioxus](https://dioxuslabs.com), [egui](https://www.egui.rs)
  and [Iced](https://iced.rs). [Expo Exact](https://github.com/expo/exact) is worth revisiting once
  it has a stable integration point for Rust state; today it is pre-1.0, ships no packaged release
  and changes daily.
- **Hardware.** A `rust-use-hw` crate behind a `hw` feature, so the same vocabulary drives physical
  devices: buttons, dials, sensors and displays as primitives an agent can see and operate, over the
  same bridge.
- **1.0.** Freeze the compact format and the core API once the behaviors above have settled.

Several of these ideas come from [ui-sdk](https://ui-sdk.dev), the JavaScript library rust-use
shares its approach with.
