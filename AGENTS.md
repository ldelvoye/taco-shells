# Working in this repo

The detailed reference for this repo, written for coding agents. The [README](README.md) says what the app is, and [the contributing guide](docs/CONTRIBUTING.md) is the short way in for people.

It is not a style guide. It holds the mechanics that are not obvious from the code, and the traps already fallen into. Nobody needs all of it: the checks to run are under [Commands](#commands), and the rest is read for the part being changed. Lucas is the maintainer, and a step that is Lucas's is one no agent or contributor takes.

## Layout

Rust throughout, in one Cargo workspace. The window is [gpui](https://github.com/zed-industries/zed/tree/main/crates/gpui); the terminal emulation is Ghostty's library, not our own.

```
crates/protocol/       every type that crosses between the window, the workspace, the services and the runtime
crates/identity/       what the programs and the tooling agree on: each channel's names, the programs in a bundle, the release names, the launch variables
crates/workspace/      the owner of the terminals' arrangement, their agent rows and sessions, the debounced save and Agent Activity; takes inputs and returns outbound messages, no IO beyond the storage it is given
crates/rules/          pure functions over an arrangement and the panels: each change takes the state and returns the one it becomes, or none
crates/agents/         one harness per coding agent. claude/ reads hooks, titles, questions, activity and shared items. codex.rs reads terminal status reports and titles
crates/settings/       reading, checking and editing settings.json and keybindings.json (JSONC kept as written), each setting written once, the keymap, the themes
crates/services/       the background services: the config store and its guarded writer, the hook listener on the focus port (hook_listener/), Agent Activity setup (agent_setups/), the updater (updater/)
crates/plugin/         taco-shells-plugin, the program Claude Code runs as this app's plugin: the MCP server for note, now, share, map, find and draw, the PreToolUse allow, the hooks, and its posts to the listener (http.rs, endpoint.rs); ancestors.rs is its one Mac-only module, and program_path() is where the program sits in the plugin folder
crates/runtime/        taco-shells-runtime: every terminal's shell and screen, in a process of its own
crates/host/           what runs behind the window: the runtime client, the workspace and services hosts, the panic supervision, the terminal settings sent to the runtime, the start and quit order
crates/wire/           the framing between the app and the runtime, and the runtime's launch arguments
crates/ghostty/        Ghostty's terminal library (libghostty-vt), fetched prebuilt and wrapped for the runtime and the terminal view
crates/terminal-view/  the terminals in the middle of the window: silent copies of the runtime's terminals, the one on screen drawn, keys, mouse and input method turned into writes
crates/app/            taco-shells, the gpui window: draws the state it is sent and turns clicks and keys into requests
crates/drive/          the messages the smoke tests send a running development build, and its replies
xtask/                 the build, install, release and promote commands, as cargo xtask; no dependencies beyond crates/identity
smoke/                 the tests that drive the real app, and the measure tool
resources/             update-helper.sh, which the updater runs to swap the bundle
branding/              the icon master and the script that renders it
install.sh             the first install, attached to every stable release
```

## The layers and their contracts

Two processes live as long as the app: the app itself (`taco-shells`) and the runtime (`taco-shells-runtime`), which holds every shell and screen. A third program, the plugin (`taco-shells-plugin`), is started by Claude Code, once for each hook and once as the tool server, and lives no longer than that. Inside the app process, the window (`crates/app`) draws on gpui's thread, and behind it the hosts (`crates/host`) run the workspace and the services on threads of their own.

**The app and the runtime exchange only protocol messages.** The app starts the runtime and hands it two Unix socket pairs, at descriptors 3 and 4, through launch arguments that `crates/wire` writes and reads. Descriptor 3, the control connection, carries terminal commands and settings to the runtime. The runtime reports starts, exits, directory changes, titles, submitted lines, shell prompt changes and program status on the same connection. Descriptor 4, the terminal channel, goes to the window's views, so terminal output never passes through the workspace. Each message is one frame, a little-endian `u32` length then postcard, at most 64 MiB. Nothing listens on a path. A window attaches only terminals the runtime has reported started. An attach for any other id is answered with End, and the view does not ask again until the row leaves the arrangement.

**The window and the hosts meet at two traits** in `crates/host/src/ports.rs`: `WorkspacePort` (the window's requests to the workspace) and `ServicesPort` (its actions on the services: setup, updates, settings and key bindings), with everything coming back as one `WindowOutput` stream to the window's thread. Their data are protocol and settings types. The window owns no layout: the workspace publishes a `DrawnState` (rows, groups, panels, agent rows) and the window draws it. Every change the user makes, a drag, a rename or a close, goes out as a `WorkspaceRequest` and comes back as the next state. Keyboard focus is the one exception: a focus move is drawn at once, ahead of the workspace, and dropped once a published state has applied it.

**The services reach the workspace through the workspace host's inputs**, not through protocol messages. A hook post becomes a `Hook` input; the two questions a session start and a stop ask the app (`SessionContext`, `StopNudge`) are inputs that carry a reply channel, answered on the workspace's thread.

**Claude Code** reaches the app through the plugin's hooks, which post to the listener on the focus port with the token from `focus-token`. The plugin's hook lists its own ancestors, from Claude Code up to six processes, and sends them as `pids`. The host asks the runtime which terminal has a shell among them. The first match wins. A post that matches no terminal is dropped and a question gets an answer saying it came from outside the app. The typed contract lives in `crates/protocol/src/hooks.rs`.

**Codex** sends OSC 7501 status reports directly to its terminal. Only the runtime enables Ghostty's callback. It keeps the newest 64 transitions per write and suppresses consecutive repeats. Keep the capability query unanswered. Advertising support stops Claude Code from sending the idle title the workspace needs after an interrupt. Codex sends reports without asking.

**The only wall is each crate's `Cargo.toml`.** Nothing checks imports beyond it, so a dependency added there is a decision about which layer owns something. The directions that matter:
- `protocol` and `identity` are at the bottom and depend on nothing of ours. `wire` depends on nothing either.
- `agents` sits below `workspace` and `services`. `services` depends on `plugin`, whose folder it writes.
- `host` depends on `agents` only for the harness table's plugin variables, and on neither `runtime` nor `ghostty`: it starts the runtime as a program and speaks to it through `wire`.
- `app` never depends on `runtime`, `wire` or `ghostty`; it reaches the runtime through `host`, and a terminal's drawing through `terminal-view`.
- `xtask` depends only on `identity`, and `smoke` only on `identity`, `drive` and `protocol`.

## What must not change by accident

- **The stored files.** `workspace.json`, `agent-map.json`, each agent session's `activity/<harness>/<session id>.jsonl` and its `activity/<harness>/<session id>.state.json` are protocol types written as they are, so renaming a variant or a field is a format change. The golden tests in `crates/workspace` hold each one: `a_save_this_build_wrote_reads_back_whole_and_writes_the_same_text` (`save.rs`), `a_saved_map_reads_back_and_what_was_running_is_stopped` (`agent_map.rs`), `a_log_this_build_wrote_reads_back_whole_and_writes_the_same_lines` (`log.rs`) and `a_state_file_this_build_wrote_reads_back_whole…` (`board.rs`). A pull request that changes one changes its golden text on purpose and says so.
  - **Three of them are versioned:** the save (`SAVE_VERSION` in `save.rs`), the agent map (`MAP_VERSION` in `agent_map.rs`) and the state file (`STATE_VERSION` in `board.rs`). Any change to what one holds raises its version, an added optional field included, because an older build would otherwise read the file and write it back without the field.
  - **A version, once released, keeps its reader.** Every version from the baseline (the format 1.0 shipped, `BASELINE` in each file's tests) to the current one keeps its arm in the reader and its sample under `crates/workspace/samples/`. `every_version_since_the_baseline_has_a_sample_that_reads_whole` fails when a version has no sample, or when a sample no longer reads to the same value as the current one.
  - **A log line's format only grows:** a new kind or a new optional field, never a rename, a removal or a new meaning. `crates/workspace/samples/log/lines.jsonl` holds the lines released so far and is only added to; `every_line_since_the_baseline_still_reads` reads each one.
  - **A setting key or a command id released in 1.0 keeps being read.** `crates/settings/samples/` holds a settings file with every key and a keybindings file binding every command, and `every_released_setting_and_command_still_resolves` fails when one stops resolving or a new one is missing from them.
  - **A file a build cannot read** is left out and the build starts that part fresh, but the file is copied into `kept/` before it is replaced. When a newer build wrote it, the window says so once per run (`OlderBuildCard`).
  - **Until 1.0.0 is set**, the samples may still be changed in place. From then on they are only added to.
- **The hook wire.** `crates/services/tests/hook_contract.rs` pins what the plugin posts and what the listener reads. Any field added to the contract must be optional with a default, because a shell opened before an update keeps running the plugin it started with.
- **The app-to-runtime wire** needs no versioning: both programs come from one bundle, and the runtime ends with the app.

## Adding things

- **A panel:** a variant in `Panel` and an entry in `Panel::ALL` (`crates/protocol/src/panels.rs`). The window's matches on `Panel` fail to compile until it is drawn.
- **A setting:** a field and its default in `Settings` and a variant in `SettingChange` (`crates/settings/src/settings.rs`). `SettingChange::all` destructures `Settings`, so a field it leaves out does not compile. Then its key in `SettingChange::key`, its parse in `read_setting`, its store in `Settings::apply`, its default in `crates/settings/defaults/settings.jsonc`, and its row on the settings page. `every_setting_reads_back_what_it_writes` pins the key, the parse and the store to one another.
- **A command:** a variant in `CommandId` (`crates/settings/src/commands.rs`), its default chord in `crates/settings/defaults/keybindings.jsonc` if it has one, and its class in the exhaustive `match` in `crates/app/src/key_route.rs`, which fails to compile until it is classed.
- **A hook route:** its path in `taco_protocol::routes`, its body type in `crates/protocol/src/hooks.rs`, the plugin's post and the listener's handling, and a case in `hook_contract.rs`.
- **A request from the window to the workspace:** a variant in `WorkspaceRequest` (`crates/protocol/src/workspace.rs`); the workspace's match on it fails to compile until it is handled.
- **A coding agent** gets a `Harness` in `crates/agents` and an entry in `HARNESSES` in `src/lib.rs`. Keep the agent's interpretation of titles, events and commands in its module. See `claude/mod.rs` for a hook-based agent with `HarnessSetup` and `codex.rs` for a per-terminal `StatusReader`. A status report alone cannot establish session identity or authorize a resume command.

## The host

`crates/host` keeps the window's thread from waiting on anything that can stall:
- **The runtime's commands** go through a bounded queue of 4096. A runtime that leaves it full for 5 s has stopped reading, so it is killed and the window says "The terminals stopped responding and were closed." Once the runtime is gone, a question to it gets `None`.
- **Quitting** sends `Stop`, then SIGTERM, then SIGKILL, about 4 s at worst, and shows no banner. The final save runs on its own thread, with 1.5 s of patience, before the services and then the runtime stop. The services thread gets 2 s to finish what was queued before the rest stops anyway.
- **Hook posts and questions have deadlines**, named in `taco_protocol::deadlines` (`crates/protocol/src/hooks.rs`), where a compile-time assert keeps them in order. A post waits 2 s for the runtime to place it.
- **The services** (agent setups and the updater) are owned by one `services` thread. A window call to them is a message to it, so no window call waits on file work, and calls are handled in the order sent. An appearance change waits behind a slow setup; a setup over 300 ms is logged. Setting and key-binding writes skip that thread and go straight to the config writer's own thread, so a write never waits behind a setup. The config store's change callback runs on whichever thread refreshed it, while the store holds its refresh lock: it only stores, sends and posts, and must never call back into the store or wait on the services thread. Every path takes the locks in one order: the store's slot, the store's refresh lock, then the lock that orders terminal-settings sends.
- **A panic** in the workspace thread, the services thread, the hook route or the runtime-events forwarder is caught (`supervised.rs`, `workspace_host.rs`) and shown as a banner. After a workspace panic, callers waiting on it are answered without a save.
- **Terminal settings** go from the host to the runtime. The Agent Activity switch controls status reports on existing and new terminals and plugin variables for new shells. The host also sends scrollback, colors and cursor defaults.

Only the runtime's commands are bounded. The workspace's inputs, the services thread's inbox, the window's stream and the runtime's events are not.

## The runtime

The runtime owns every terminal's screen: a Ghostty terminal in its one core thread, fed by the shell's output, which also answers a program's questions. A view never answers them. A view attaches to get a snapshot (the screen part, then history in parts), then follows the output, resizes and clears in the order sent. The control connection closing, a `Stop` command or SIGTERM ends every shell with SIGHUP, and the runtime exits: 0 after a stop, 2 for bad arguments, 101 for a panic.

Two rules keep it working. Only the core thread opens ptys and starts shells, since close-on-exec is set after a pty's descriptors are created. And each shell may have at most 1 MB of output read and not yet passed on, after which its reads stop, so one flooding terminal slows only itself.

## The terminal view

Each kept terminal has a `View`: a Ghostty terminal of its own that never answers a program, fed only by the terminal channel. A view sends `Attach` with a number of its own and ignores everything until the `Attached` carrying that number arrives; the snapshot is drawable at once and its history fills in one page per frame. After that, `Output`, `Resized`, `Cleared` and `CursorDefaults` are applied in the order they arrive, so each lands at its place in the output. The size is the runtime's: the view asks with `Resize` and changes nothing until `Resized` comes back.

Views go to the terminal on screen, then the most recently shown others, eight in all, and at most one attach per terminal is outstanding, which bounds the snapshots the runtime holds. The decisions live in `Views` and `View`, which tests drive with no window; `Terminals` only wires them to gpui.

## The window

The focus move drawn ahead of the workspace is `link::Ahead`, dropped once a published state has applied it (`drawn_with`).

Keys go through `key_route::route`, one pure function that decides whether a shortcut being set, the name field, a page, an opened thing or a command gets the key. Every `CommandId` is classed there in one exhaustive match, so a new command does not compile until someone decides what it does over a page. Links go through `addresses::may_open`, one check for a link clicked in a terminal and a shared one. It accepts only an allowed scheme, a host with no user part, and no space, control or direction character.

The window keeps its view state in `window/`, one file per part, each holding that part's state struct and its methods on `WindowView`:
- `settings_state.rs` (`SettingsState`): the typed fields, and what was written or refused.
- `shortcuts_state.rs` (`ShortcutsState`): the search, and the shortcut being set.
- `activity_state.rs` (`ActivityState`): the log, what is unfolded, the thing opened in the middle, and the last agent map the workspace sent.
- `map_state.rs` (`MapState`): the agent map's layout, a camera for the pinned map and one for the full view, and the subagent the log is narrowed to.
- `picture_state.rs` (`PictureState`): the opened picture's zoom and place, whether it is still fitted to the room's width, the room it is drawn in, and an SVG's sharper render for the current zoom. Opening or closing a thing resets it. Where a picture sits is worked out by pure functions in `picture_place.rs`, and its drawing and gestures are in `picture_view.rs`, both beside `window/`.
- `pages.rs` (`PagesState`): the pages open over the middle (Settings and Keyboard shortcuts), and the one fading out.
- `keyboard.rs` (`KeyboardState`): the window's focus, and the flags a part sets to ask for the keyboard, which `show_terminals` reads on the next frame.
- `arrangement.rs` (`ArrangementState`): drags, resizes, the slot and the popup.

A part asks for the keyboard only through those flags. Routing (`key_down`, `show_terminals`) and drawing (`layout.rs`, `render`) read several parts by nature.

**A shared thing opened in the middle** is `shared_view.rs` (its drawing), `shared_view/content.rs` (what it shows and how it is read) and `shared_view/picture.rs` (a picture's size and theming).

**A themed picture** is an SVG that names its colours, as `fill="{{text}}"`, instead of giving values. The names and what each is for live in one list in `crates/protocol/src/drawing.rs`: the plugin's `draw` tool gives it to an agent, and the window fills it in. Each name's value comes from `Look` (`picture_colours.rs`), blended onto the ground so every value is an opaque `#RRGGBB`. The window fills the names in where it reads the file, and again from the text it read when the theme changes, keeping the picture's zoom and place. A name not on the list is left as written, and an SVG that names none is drawn from its bytes unchanged.

Small parts drawn in several places have one copy each, in `crates/app/src/` beside `window/`:
- `parts.rs`: element ids, the bordered button, the close button, the "‹ Terminal" back button and the problem card.
- `page_parts.rs`: the pages' frame, header, groups, foot and key chips.
- `page.rs`: the stack of pages and how each move changes it.
- `settings_page/controls.rs`: the segmented choice, the switch and the stepper.
- `typed_setting.rs`: what a typed field's text means.
- `activity_panel/step_lines.rs` and `setup_line.rs`: the step text and the setup card.

## The workspace and Agent Activity

Each terminal has at most one tracked agent row. A row without a session ID shows its status and a map box. The window hides any previous session's log, shared items, subagents and conversations while that row is active. Returning to the shell prompt clears a status row. A hook row stays visible but yields to the next recognized program, so a suspended agent can reclaim it with a hook after `fg`.

Agent Activity groups an agent's steps into stretches, each named by the `seq` of its first step. Only the agent's note closes a stretch and takes its steps. A new turn (a new or missing `prompt_id`) or a new session id ends one with no note, and a compaction keeps it, since the session id is the same. A subagent's step that arrives late joins its own turn's last stretch.

Each agent session keeps a log and a state file, `activity/<harness>/<session id>.jsonl` and `<session id>.state.json`, the save is `workspace.json`, and the agent map is `agent-map.json`. All four are mode 0600 and replaced by writing a temporary file and renaming it. A terminal keeps the ordered history of the sessions it has shown, saved with its row in `workspace.json`, and the panel shows them as one sequence: each session's entries, and its shared things, are numbered under that session's slot in the terminal, `slot * 2^40 + number`. Closing a terminal deletes no log and takes it off the map. A session's log and state file are deleted 30 days after their last write, at launch and once a day, unless the session is the newest of an open terminal; nothing else deletes one. A launch whose restore failed deletes none for the whole run, and neither does a frozen workspace. Files from the one-log-per-terminal layout are deleted at launch. A quit or a runtime death freezes the workspace, which keeps the save and the map as they were for the next launch.

The four files hold protocol types written as they are. The golden tests in `log.rs`, `board.rs`, `save.rs` and `agent_map.rs` must still read back, so a pull request that changes one changes its golden text on purpose and says so.

**A restored session waits 60 s for its agent's start** (`PROVISIONAL_MS` in `crates/workspace/src/sessions.rs`), which only the plugin reports. One that stays silent is forgotten if its terminal is at the shell's prompt by then: the resume failed, or the agent was quit. While a program holds the terminal it is kept as unheard instead, saved and resumed again at the next launch, until the runtime reports the shell back at its prompt (`RuntimeReport::PromptChanged`). `find` does not count an unheard session as running. A launch with `agentActivity` off resumes nothing and drops the saved sessions, since nothing would report.

The services use the same report to check a terminal 60 s after a program takes it, typed line or not. That is how a resumed agent that did not load the plugin gets its "didn't load this app's plugin" line with nobody typing in its terminal.

**The agent map** is one graph for the whole workspace (`crates/workspace/src/agent_map.rs`): each terminal's subagents, and the messages between agents. It is built from hook reads alone, so the agent has no say in it. A subagent is known from four events: its `Agent` call starting (`PreToolUse`, which carries the description and the brief), `SubagentStart`, `SubagentStop` (which carries its report) and the call finishing (`PostToolUse`, which pairs the subagent's id with its call for certain). `SubagentStart` names no call, so the workspace gives a starting subagent the oldest unclaimed call of its kind, and the finished call corrects a wrong guess. A message reaches the app as two halves, the sender's and the receiver's, in either order, and neither names a terminal. Each is tied to its terminal by process id: a session's address is `uds:/tmp/cc-socks/<pid>.sock`, where `<pid>` is that Claude Code process's own, and every hook post carries the process ids above the plugin, so the workspace knows which terminal each id was seen under. The first half adds the message and the second pairs with it, so it is counted once. Text is compared only to place a message sent to a name the workspace has not learned yet, and only against a receipt from the same, certain, sender. A message carries the short summary its sender wrote with it, which is what a dashed line shows. The map is sent to the window on its own output, on every change, and saved when its shape changes, not on every subagent step.

**Map lines fade on each agent's own ticks, not on the clock.** A terminal's tick is a prompt (once per submit, by `prompt_id`), a newly opened batch of subagents, or a message it sends to or receives from another agent, so a task left alone keeps its map however long it waits. A finished subagent's line fades to gone over 4 of its terminal's ticks; a talk is the sum of its messages, each fading to gone over 9 ticks of whichever end has aged it more, capped at 3; gone is a strength at or below 1/8. The rule is `crates/protocol/src/agent_map/strength.rs`, so the workspace filters on the same strength the window draws as darkness (`alpha_of` in `scene.rs`). `agent-map.json` keeps every line with its ticks and stamps; only the map sent to the window leaves gone lines out, and a finished subagent stays there while one it called is still shown. A talk that is gone comes back, with its whole count, on its next message. A shell opened before an update that adds hook events keeps its old plugin, so its subagents appear only when their call finishes.

The window draws it from `crates/app/src/agent_map/`: `layout.rs` is a small force layout with no gpui in it, with the rules that read the map's shape in `layout/`, one file a rule, `bodies.rs` tells the layout what the map is, `scene.rs` turns the layout's positions into boxes, dots on arcs, lines and badges, `camera.rs` maps that to the screen, and `view.rs` draws it, lines on a `canvas` and everything else as elements. `cargo run -p taco-app --features render --example render -- agentmap light <out.png>` draws it to an image with no window on screen, and takes gestures (`click:`, `drag:`, `scroll:`, `hover:`, `key:`). The lines of whatever is selected move as marching dashes (`flow.rs`): for a selected agent, the lines to all its subagents and its conversations' lines, in the direction of each conversation's newest message; for a selected subagent, its own line to its caller and its children's lines. The pattern advances in counted steps from a ticker that runs only while a line moves, a map is drawn and motion is not reduced, so the same render arguments still give the same bytes.

Agents of one tab group sit together on the map, and one agent on the map is enough for its group to get a region. The layout pulls the group's agents together with springs, one between each pair. On top of springs, charge and collisions it runs five rules every step, which read the map through `Ties`: each agent's box, its batches and its region, and the dashed lines. A region is a tab group's agents with their subagents. An agent in no tab group is a region of one with no outline, and so is an outside agent. Two regions that are too close are pushed apart whole (`layout/regions.rs`). Everything joined to an agent, each batch's arc and each dashed line, turns away from neighbours that are too close, and an agent's batches rest on one ring that grows with the crowd, where a new batch also starts (`layout/spokes.rs`, `ring_of` in `bodies.rs`). An agent that talks to one in another region is drawn to its own region's edge on that side while a group-mate stands in its way, two dashed lines that cross pull their agents round until they do not, and a line pushes away regions and agents it does not join (`layout/edge.rs`, `layout/untangle.rs` and `layout/clear.rs`). Keeping regions apart and arcs off each other does not weaken as the layout cools; the other rules do, so they shape the map while it settles and promise nothing once it rests. So that it does not stop partway through, the layout holds a low heat for up to 600 more steps after a change while two dashed lines still cross or a talking agent still has a group-mate in its way (`is_tangled`). A region below another keeps room for its name where it faces the one above. The rules measure the shapes that are drawn, so the arc a batch's dots sit on comes from one function, `arc_of` in `geometry.rs`, used by the scene and the layout both. The numbers in those files are tuned, not derived. A step's cost grows with dashed lines times agents: a map of a dozen agents settles in under 10 ms, one of fifty agents with forty lines takes far longer. `groups.rs` gives each group one outline over all its members, the convex hull of their boxes and dots with its corners rounded (`rounded` in `geometry.rs`), and `view/regions.rs` paints it under the lines in the group's colour, one of six terminal colours by the group's place in the list. The region is painted wider in its edge colour first and then in its fill, both opaque, so only the edge of the whole shows, and the group's name is written above it unless the map is zoomed far out. All of it follows the arrangement: a row moved into or out of a tab group moves on the map. Plain geometry shared by the layout and the regions (the convex hull, its rounded corners, nearest points, inside tests) is in `geometry.rs`.

A dashed line's pill is the newest message's recap and sits on the part of the line outside both boxes (between their centres when they overlap). Where it would come within a few points of any box, or when the map is zoomed far out, it is drawn as the count of messages instead (`pills.rs`); its tooltip lists the recaps. On the map an agent that has finished keeps its done mark after its terminal has been seen, which the terminal list does not.

**An agent sees and moves the map through the plugin's `map` tool.** Unlike `note`, `now` and `share`, which the app hears through a hook, the tool server asks the app: it posts a `MapAsk` (`crates/protocol/src/map_ask.rs`) to `/agent-map` on the listener, the hook route passes it to the window as `WindowOutput::MapAsk`, and the window's thread answers (`crates/app/src/window/map_answer.rs`). `look` is what the map draws, as data (`agent_map/look.rs`): every box, dot and talk with an id, its place in the map's own coordinates and whether it is in view, plus the view itself. `zoom`, `move`, `focus` and `fit` move the user's own view (the full view when it is open, the pinned map otherwise), which then stops following the selection as it does after a gesture; they are refused while no map is drawn. `full` opens or closes the full view. `hover` is a tooltip's lines and the record behind them. The plugin's `draw` tool asks over the same route with one more ask, `picture_room`, which the window answers whether or not a map is drawn. The answer is the room a picture opened from Shared has: the measured one while a picture is open, and otherwise the middle less the opened view's header and padding. The `map` tool refuses that ask as an action it does not know. The token is what lets an ask in: the asker need not run in one of the window's terminals, so its process ids only say which box is its own. A subagent may ask too. The ask is refused while Agent Activity is off, and an ask the window has not answered within the listener's answer window is refused and never carried out late. A shipped build cannot draw itself to an image (gpui's `render_to_image` needs `test-support`), so an image of the map comes from the `render` example.

**An agent finds which sessions are working on something through the plugin's `find` tool.** The tool server posts a `FindAsk` (`crates/protocol/src/find.rs`) to `/find` on the listener, and the ask is let in, refused while Agent Activity is off, and placed by its process ids exactly as a map ask is, going ahead with no terminal when it is not placed. Unlike `map`, it is answered on the workspace's thread (`Workspace::find`), from the session logs as they are, with no index. `search` looks in each session's own writing: its prompts, its notes, its current-task line, its shared things and the row name of the terminal it is current in. Messages received and sent, steps, notices about other sessions and background results are not searched, and the asker's own session is left out of its results. `topics` lists the ticket ids and pull requests found in that same writing, each with its sessions. Each session is running, stopped (it can be resumed: its session id and folder are given) or cleared (it is done). For a running session the host then adds who to message, read from the agent's own list of live sessions (`Harness::live_sessions`, read by `taco_services::live_sessions`) at the moment of the ask and stored nowhere; a running session the list does not name is returned with nobody to message, and a list that cannot be read never fails the lookup. An ask not answered within the listener's answer window is refused, and a lookup reads every stored log on the workspace's thread, so its time grows with what is stored. `may_read` in `crates/workspace/src/lookup.rs` is the one place that decides which sessions an asker may read, and today it lets every asker read every session.

## Agent Activity setup and the updater

The plugin is loaded per terminal: while `agentActivity` is on, every new shell gets `<config dir>/claude-plugin` added to the plugin variable of each harness that has one (`CLAUDE_CODE_PLUGIN_DIRS` for Claude Code), and nothing is installed into Claude Code. The host hands the runtime each variable and folder at launch (`--list-entry=<variable>=<path>`) and switches them with `ListEntry`, so the runtime itself names no agent's variable. The app writes that folder itself, refreshed by byte compare and replaced by rename, never in place, and never deletes it. The plugin acts only where `TACO_SHELLS_APP` names its own build and the run is not headless, so it is silent everywhere else. Every post to the listener carries the token from `focus-token`, beside `focus-port`. Any field added to the hook contract must be optional with a default, since a shell opened before an update keeps its old plugin.

Set up is the only time the app edits the agent's `settings.json`, and a development build makes that edit too, on the click. When the user's settings set `CLAUDE_CODE_PLUGIN_DIRS` (a settings `env` block replaces the shell's value), it appends this build's folder to that one string and records it; switching off restores the line only while it is still exactly what the app wrote. To try it without touching your own settings, start the Dev app with `CLAUDE_CONFIG_DIR` pointing at a scratch folder. Any change touching Claude Code's environment needs one headless run with the real setting sources, reading the init message's plugins list; a trial value can be layered with `--settings <scratch file>`.

The updater accepts a release only if its size matches, its sha256 matches GitHub's digest (a release without one is accepted on size and logged), and its `.sig` verifies with `/usr/bin/ssh-keygen -Y verify` against `taco_identity::RELEASE_KEYS`. A signature refusal is the one failed check the window shows, once per version; every other failure is logged only. A dev build checks a feed only when `TACO_SHELLS_UPDATE_FEED` is set, and also accepts the key at `TACO_SHELLS_UPDATE_KEY`; a stable build holds neither name.

## Commands

From the repo root:

```sh
cargo test                     # every crate; under about 10 s once compiled, and CI fails past 20 s; the first build fetches gpui and Ghostty's library
cargo fmt --all                # CI fails on anything rustfmt would change
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings   # the code only tooling turns on: render, drive, capture, bindings
cargo xtask run                # build the programs and start the app from target/
cargo xtask bundle             # the .app into target/bundle.noindex/; --release, --stable, --zip, --config-dir <absolute path> (dev only)
cargo xtask install            # release build of Taco Shells Dev, into /Applications
cargo xtask smoke              # the tests that drive the real app, against a hidden development bundle
cargo xtask rehearse-update --until-ready   # a Rust build updating itself to a newer one, on a throwaway config
cargo xtask measure            # memory and delays in the real app, by hand, never in CI
cargo xtask release --dry-run  # the prerelease the next push to main would cut
cargo xtask ghostty-bindings   # regenerate the Ghostty bindings after moving its pin
```

`cargo xtask promote` and `cargo xtask try-stable` are Lucas's alone (below).

**A bundle** holds `taco-shells`, `taco-shells-runtime` and `taco-shells-plugin` side by side in `Contents/MacOS/`, with the icon and `update-helper.sh` in `Contents/Resources/`. All three programs come from one `cargo build`, so they share a channel. `CFBundleShortVersionString` is always a plain `X.Y.Z`, because the updater reads it: the tag the build is on, or the last tag before it. `CFBundleVersion` holds what `git describe` says.

**`cargo xtask smoke` drives the real app**, launched once from a development bundle built with the `drive` feature, on a fresh config under `target/smoke.noindex/`. The app runs hidden (`TACO_SHELLS_BACKGROUND_WINDOW=1`: no Dock icon, no focus, a window never shown). Only a development build honours that variable; a stable build always shows its window. The tests talk to it over a Unix socket in `$TMPDIR`; a socket path must stay under 104 bytes, so not in a deep scratch folder. A `drive` build takes input from that socket and writes images where it is told, so it is never installed and never stable. The look images land in `target/smoke.noindex/` as `look-light.png` and `look-dark.png`. Run smoke from a checkout of the exact commit it should vouch for, never in a worktree that is switching branches, and never two at once on one build folder.

**Agents look at the window without a screen** in two ways: smoke's images, and `cargo run -p taco-app --features render --example render -- <fixture> <light|dark> <out.png> [width:N] [panel:N] [click:X,Y] [key:K] [hold:X,Y:X,Y] [zoom:X,Y:STEPS] [pinch:X,Y:DELTA] [theme:light|dark] [wait:MS] …`, which draws a made-up state from `fixture.rs` into a PNG. The render stand-in drives the real `taco_workspace::Workspace`, kept in memory, and every fixture is built only through the inputs the host sends: requests, runtime reports and hooks, with hook payloads trimmed by `taco_agents::reduced_payload` as the plugin trims them live. Nothing is seeded into the workspace's files, so a render shows what the app would show; a state no input reaches is not added through a back door, the fixture changes instead. `pullrequests` draws the pull request pill in each state.

The same arguments give the same bytes. A change that should not alter the look is checked by building the renderer before and after, rendering every fixture in both themes plus the gestures with both binaries back to back, and comparing with `cmp`. Times follow the clock, so render each pair back to back with a fixed `TZ`, or a run near midnight turns earlier times into dates in one binary and not the other. A render taken mid-animation is not byte-stable: end a `hold:` drag of a row with `wait:600`, and check a mid-slide segmented card by eye. For one terminal, `cargo run -p taco-terminal-view --features capture --example look -- <dir> [bytes file]` draws it in both themes.

**Worktrees share compiled dependencies through sccache, on the maintainer's Mac only.** `.worktrees/.cargo/config.toml` in the main checkout sets `build.rustc-wrapper = "sccache"`, and cargo reads config from every parent directory, so every worktree picks it up beside the tracked `.cargo/config.toml`. A fresh clone has none and builds without it.

## Two apps, and which one a build becomes

A build from the working tree installs as **Taco Shells Dev**, beside the released **Taco Shells** rather than over it, so the app in daily use is never disturbed by the one being developed.

|                | Taco Shells               | Taco Shells Dev               |
| -------------- | ------------------------- | ----------------------------- |
| bundle id      | `com.ldelvoye.tacoshells` | `com.ldelvoye.tacoshells.dev` |
| config         | `~/.taco-shells`          | `~/.taco-shells-dev`          |
| plugin, `TACO_SHELLS_APP` | `taco-shells`  | `taco-shells-dev`             |

The config folder holds `settings.json`, `keybindings.json`, `workspace.json`, `agent-map.json`, `activity/`, `kept/` (the copies of stored files this build replaced without being able to read them, cleared after 30 days), the plugin folder `claude-plugin/`, `claude-plugin-dirs.json` (the record Set up writes when it changes the user's `CLAUDE_CODE_PLUGIN_DIRS` line), `focus-port` and `focus-token`, and `updates/`, the downloaded release waiting to be applied.

**The channel is chosen at compile time, and development is the default.** `TACO_SHELLS_CHANNEL=stable` is read by `crates/identity`'s build script and nothing else; `cargo xtask bundle --stable` sets it and every other build removes it, so a variable left in a shell cannot change what is built. It is not a cargo feature, so `--all-features` can never produce the stable app. The names live once, in `crates/identity`; CI fails on a config folder name written anywhere else.

**`TACO_SHELLS_CONFIG_DIR`** overrides the config folder at launch in every build. A development build can also carry one compiled in (`bundle --config-dir`), which the update rehearsal needs because the update script reopens the app with `open`, which passes no environment.

## Landing

Work lands through a pull request against `main`, rebase-merged so each commit keeps its own message; nothing is pushed to `main` directly. A push to `main` runs the check and then `cargo xtask release`, which cuts a prerelease with no download (next section). Making a version stable is a separate, deliberate step that only Lucas takes.

**A roadmap edit gets no pull request of its own.** A change to `docs/ROADMAP.md` alone rides in the next pull request that changes something else, as a commit of its own. Until there is one it waits on the local branch `docs/roadmap`, never pushed, and that pull request's branch takes its commits in.

## Versions and releasing

`main` is not assumed releasable. Features land in small batches and their fixes arrive in later rounds, so **every push to main is versioned and released as a prerelease, and some of those versions are promoted to stable.**

**The version comes from the commits** since the last `v*` tag: a `feat:` is a minor, anything else a patch, a `!` or a `BREAKING CHANGE:` footer a major, **except below 1.0.0, where it moves the minor instead**, because reaching 1.0.0 should be a decision rather than something a `feat!:` does. `xtask/src/bump.rs` holds the rules and their tests. Tags are the source of truth; the Cargo workspace's `version` is never read.

**Promotion is a rebuild, and it is Lucas's.** `cargo xtask promote` refuses unless HEAD is exactly on a version tag with a clean tree. It runs the tests and smoke, builds the stable bundle and zip, and checks the bundle with `taco-smoke --stable` (the stable names, every release key, no dev name or extra-key variable). Without `--publish` it installs the bundle, and refuses to start while the stable app is running. With `--publish` it installs too, unless the app is running, which is then left to update itself from the release; and it signs the zip with `ssh-keygen -Y sign` and the key in `~/.config/taco-shells-release/`, verifies the signature against the app's own keys before anything changes, attaches `install.sh`, the zip and its `.sig`, marks the release Latest, and asks a running app to look for it. `--notes-file` replaces the generated notes. **No agent runs `promote` in any form, a dry run included (it installs over `/Applications/Taco Shells.app`), and no agent reads the key folder.**

**The release key is unlocked by its passphrase, typed at each promotion**: `ssh-keygen` asks for it on the terminal running `promote --publish`, and nothing stays unlocked between promotions. Loading the key into ssh-agent through the Keychain would remove the prompt, and was not chosen: any process running as Lucas, an agent's included, could then ask the agent to sign a release.

**`cargo xtask try-stable`** opens the stable build, shown, on copies of `~/.taco-shells` and Claude Code's `settings.json`, then deletes the bundle. It is for Lucas to look over a build before promoting it; no agent runs it.

**"Which release is stable" is a GitHub flag, not a file.** A prerelease is excluded from Latest and from `/releases/latest`, so that endpoint is the stable download link: `install.sh` reads it, and so does the app's updater.

**Signing keys rotate through `RELEASE_KEYS`**, which holds the main key, kept in `~/.config/taco-shells-release/`, and a spare, whose private half is kept off this laptop under its own passphrase. A new key comes in with a release that carries it, signed by a key the installs already accept; the release after it can be signed with the new one. If the main key is lost, promote with `--key=<the spare>`, then bring in a new spare the same way. Only if both are lost does every user reinstall through `install.sh`.

## Moving the pins

**gpui** has no crates.io release newer than 0.2.2, so `gpui` and `gpui_platform` pin one zed revision. To move it, change both `rev`s together, set `rust-toolchain.toml` to the channel zed's own `rust-toolchain.toml` names at that revision, copy zed's `[patch.crates-io]` `async-task` revision from the same commit, run clippy and the tests, and compare `look` images in both themes against the previous ones. `gpui_platform` needs `font-kit` (without it nothing draws, silently when headless) and `runtime_shaders` (so no Xcode `metal` compiler is needed). Never draw inside an update of the view a window is rooted on; go through `AnyWindowHandle`. The pinned zed source is the only gpui reference that matches.

**Ghostty**: set `VERSION` and `SHA256` in `crates/ghostty/build.rs` (the hash is the one in the release's `SHA256SUMS`), run `cargo xtask ghostty-bindings`, check the snapshot record constants in `crates/ghostty/src/snapshot.rs` against `snapshot.ksy` in Ghostty's source tarball for that version, and run `cargo test -p taco-ghostty`, whose version test fails if the bindings were not regenerated. `TACO_GHOSTTY_DIR` points the build at a library built by hand.

## Rules for agents

- **Every launch of the app by an agent is hidden** (`TACO_SHELLS_BACKGROUND_WINDOW=1`). Nothing goes on Lucas's screen; anything about how the window looks goes to a person, or to the images above.
- **Never install over, or write into, the app and folders in daily use**: `/Applications/Taco Shells.app`, `~/.taco-shells`, `~/.taco-shells-dev`, `~/.claude`. The rehearsal's click-through, `promote` and `try-stable` are Lucas's.
- **Install Taco Shells Dev when there is something for Lucas to try**: run `cargo xtask install`, then say which branch and commit it is and what to try. It works while the app is open, and Lucas reopens the app to get the new build. Never quit it yourself, because its terminals may be in use.
- **Kill only processes you started, by pid.** Never `pkill -f` or `killall`: several sessions share this Mac.
- **No speed claims from `cargo xtask measure`.** It ends a delay when the change reaches the view's state, not a shown frame.

## Traps

**`.noindex` folders are load-bearing.** Spotlight skips a folder ending in `.noindex`, so built bundles under `target/bundle.noindex/` are not offered as second copies of the app. Do not rename them.

**Both builds are ad hoc signed and not notarised.** `codesign --verify` complains, and that is expected. It matters only for a copy downloaded in a browser, which macOS reports as damaged until the quarantine flag is cleared; `install.sh` avoids that because `curl` does not quarantine what it fetches. A release's own signature is the `.sig`, checked by the updater, not the code signature.

**A GUI app gets launchd's `PATH`, with no Homebrew.** Anything the app runs is named by absolute path (`/usr/bin/ssh-keygen`, `/usr/bin/ditto`), and a shell it starts gets the user's login environment.

**The app is built with unwinding panics, and the host relies on it.** A panic in the workspace thread, the hook route or the runtime-events forwarder is caught and shown as a banner. With `panic = "abort"` in any profile, each of those becomes a crash with nothing shown.

**`ssh-keygen` asks the SSH agent whenever `SSH_AUTH_SOCK` is set**, even for a key file it is given, and that can wait for an approval forever. Every test that signs or generates a key runs it with a cleared environment, closed stdin and a deadline; only the real `promote --publish` keeps the environment, for the passphrase prompt.

**An agent's own Claude Code variables leak into what it runs.** Smoke runs the plugin with an empty environment for that reason; anything that starts the plugin or `claude` from an agent's shell must decide which variables it passes.

**A fork in a process with other threads can die in libSystem's atfork handlers before exec.** If another thread is in the middle of libnotify's one-time setup when the fork happens, the child waits on a setup whose thread it does not have and macOS kills it, while `spawn` still returns Ok. Start programs with `posix_spawn`, which runs no atfork handlers: std uses it unless a `pre_exec` closure, a uid, gid, groups or chroot, a changed `PATH` with a bare program name, or a `current_dir` with a relative program path makes it fork. Clippy refuses `pre_exec` through `clippy.toml`. The one fork left is the runtime's shell start in `crates/runtime/src/pty.rs`, which needs it for `setsid`, the controlling terminal and the open-file limit, and finishes libnotify's setup with `notify_is_valid_token` just before it.

## Known limits

Known and not bugs to chase without reading this first.

**Runtime.**
- Closing a terminal, or quitting, sends only SIGHUP: a job that ignores it (with `nohup`, `disown` or in `tmux`) keeps running with no terminal.
- A snapshot waiting to go to a view that is not reading the terminal channel is not counted against any budget. The window attaches eight views at most, so it stays bounded.
- A shell's writer thread blocks for good if a process that outlived the shell holds the pty and stops reading; the thread and its pty descriptor stay until that process goes.
- A screen of about 3 million styled cells (3000 by 1000) is too large for one frame, so a view of it never attaches; the runtime logs it. Real windows are about 100,000 cells.
- The plugin folder cannot be put in `CLAUDE_CODE_PLUGIN_DIRS` if its path holds a `:`, as a home folder named with one would.
- A shell startup file that sets `CLAUDE_CODE_PLUGIN_DIRS` outright, rather than appending to it, takes the plugin away from that user's terminals without a word.
- Whether a shell is at its prompt is sampled only after output, so a program that prints nothing after its line was echoed is read as the shell's prompt until it prints.
- A shell's start still forks, so it stays exposed to any other one-time setup in libSystem that is done lazily and that an atfork child handler waits on. None has been seen; libnotify's is the one observed, and it is finished before each fork.

**Terminal view.**
- Only the left button and the vertical wheel are reported to a program tracking the mouse.
- A Cmd-click opens a link, but hovering with Cmd held does not underline it.

**Window.**
- A shifted symbol is read back by a US-layout table, so on another layout a chord typed with a symbol may resolve to the wrong binding. US only, by Lucas's ruling.
- An opened image is capped by its file size (20 MB), not its pixel size, so a huge SVG can hold hundreds of megabytes while shown.
- An opened SVG is drawn again for its zoom, one render at a time, but never larger than 8192 pixels a side, the most gpui renders an SVG at; past that it is stretched, so a very tall SVG zoomed far in looks blurry. A render of a large SVG takes seconds and about 270 MB at that size. A PNG, JPEG, GIF or WebP is always stretched from its own pixels.
- A gzipped SVG is not drawn, because it would be unpacked with no limit.
- A picture's size is read from its header, so a PNG cut short after its header opens and draws blank rather than showing "It could not be drawn."
- A markdown document opens as plain text.
- A shared text's tabs become spaces at stops of four columns counted in characters, not display cells, so a tab after wide characters lands a stop early.
- The activity log builds an element for every loaded line on each redraw, with no windowing, and "Show older" grows what is loaded without bound.

**Workspace and Agent Activity.**
- The artifact payload (`tool_response.url`, `title`) is read from session transcripts and is unconfirmed on a live hook until its first real use.
- An agent that creates fifty markdown files adds fifty things to Shared and fifty Shared lines to the log; nothing groups the app's own finds below Shared's cap of 100.
- `title_of` is narrower than a letter-and-mark pattern; Claude Code's glyphs are unaffected.
- A state file from a newer build reads as an empty board and is replaced at the next write, so going back to an older build drops Shared for the sessions running at the time.
- Two agent sessions running at once in one terminal each keep their own log, but the panel streams only the entries of the one that started last; the other's show at the next load.

**Services and the plugin.**
- The listener reads one request at a time, each with a 1 s read deadline, so a local process that keeps opening connections and sending nothing can delay or drop hook posts while it lasts; a question's answer is written on its own thread and never holds the loop.
- A question's 1 s answer window starts when the listener reads its head, so under a busy listener a nudge can be written after the hook's 1.5 s and the app records an ask the agent never saw.
- The Stop nudge relies on Claude Code honouring the block: a nudged stop sends none of its posts.
- A shell opened while Agent Activity was on keeps loading the plugin after it is switched off: its agents keep the tools and their notes still reach the panel; only the panel text and the nudge stop.
- In a tmux or screen pane started inside a terminal, the plugin lists its tools but the listener cannot place the pane, so nothing it writes reaches a panel.
- The live list `find` reads for who to message is Claude Code's own file layout (one file per process under its `sessions` folder), so a release that moves or reshapes it leaves running sessions with nobody to message until the reader in `crates/agents/src/claude/live.rs` is updated.
- Only the user and managed settings files are read for `CLAUDE_CODE_PLUGIN_DIRS`; a project file or a managed drop-in that sets it is caught only by the "didn't load this app's plugin" line, which can also flash briefly after a switch flip or a start slower than 5 s.
- The plugin-dirs record is one file per config folder, and a malformed one reads as none; an entry left while the switch was already off stays.
- Editing the agent's settings: a file starting with a BOM is refused; removal reflows a one-line file; a read-only file keeps its mode through the replace.
- Adding a key to a one-line `settings.json` spreads it over several lines.
- A hand edit saved by an editor that empties the file and then rewrites it can still be lost if the settings page writes between the two.
- A config file turned into a symlink after launch is not followed until the next launch.
- The Unix-only pieces of `services` (file modes, symlinks in tests) are not gathered behind one platform module; the plugin's are, in `ancestors.rs`.

**Build and tests.**
- The driven binary is built with gpui's test support, so the shipped stable binary is never driven; `taco-smoke --stable` checks what it can of it without launching it.
- `cargo xtask measure` ends each delay when the change reaches the view's state, not when a frame shows it, and its memory leaves out a shown window's drawing, since the window is never shown.
- `install.sh` does not verify the release's signature: the script comes from the same release it would check.
