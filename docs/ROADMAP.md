# Towards 1.0

The big features are in. 1.0 is the first release meant for people other than its author, so what stands between here and it is less about features than about what an install can count on afterwards. The steps, in order:

1. **A first run by someone who is not the author.** On a clean Mac or a clean user account: the install command from the README, the first launch, setting up Agent Activity, one agent session, and an update to a newer release. Everything so far has run on one machine with one setup; write down each place that turns out to assume it, and fix those.
2. **What a restored session does without Agent Activity.** A restored session is resumed and then forgotten when Agent Activity is not set up. At launch the app restarts each terminal's agent session, then waits 60 seconds for the agent to report its start. An agent without the plugin never reports, so the app drops the session from the save, and the next launch brings back a plain shell. A new user starts without Agent Activity, so this is their first week. Still to decide: whether a session that was resumed but never confirmed is kept, or whether nothing is resumed at all until Agent Activity is set up.
3. **Typing through an input method, checked by hand.** Composed characters, such as accents or Japanese, have only been checked by tests. It needs a check in the real window.
4. **Stored files that survive an update.** Until 1.0 a change of format may drop what was saved, and the saved agent map did exactly that once. From 1.0 on, each stored file (`workspace.json`, `agent-map.json`, each terminal's activity log and its state file, `settings.json`, `keybindings.json`) needs a rule for both directions: what a newer build does with a file an older one wrote, and what an older build does with a newer one after a downgrade. Check that each carries a version, and decide the rule.
5. **The release page, deployed.** A page at `tacoshells.dev` whose job is to get someone who has never heard of Taco Shells to a working install. It leads with what the app does and the install command from the README in a box with a copy button, and has no download button: a build downloaded in a browser reports as damaged. The page is written and lives in its own repository, `ldelvoye/tacoshells.dev`, and the domain is bought. Still to do: redraw the app shown on the page so it matches the window as it is now, the agent map included; give the page a roadmap with more detail than a list; deploy it.
6. **Docs for a stranger.** The README and the contributor notes read through by someone arriving cold, and working notes that only served the build cleared out.
7. **1.0.0, set by hand and promoted.** No commit moves the version to 1.0.0; it is set by hand, on a build that has been through every step above.

Everything in the sections below can come after 1.0.

# Look and layout

The redesign of the window is built: a strip of icons, panels that move to the left, right or bottom edge, one terminal in the middle, a settings page and a keyboard shortcuts page, the app's own colors and typeface, and a setting for what a plain shell's row is called. What is left of it:

- Nothing should depend on the macOS menu bar. A Windows port is wanted, and the Mac conventions will not carry over. Setting up an agent and restarting to update are both reachable from the window now. Still to do: check that everything else the menu bar offers has a place in the window, the app's version among them, and decide what the menu bar keeps.
- The finish of dragging a row. Three things are undecided: whether the wash shown when a row is dropped into a tab group takes the orange look, the dragged card covering the slot it is about to land in, and that card's square corners.
- Two parts of the identity were never ruled: the corner radii and the wordmark.

# Terminals

- Terminals on a remote dev machine: look into what it would take for a row to hold a session running on a cloud dev machine instead of this Mac, with the same agent state as a local row, and for that session to keep running while the laptop sleeps or the app is quit. This is an investigation before it is a build: find out what such a machine's own CLI already offers for starting, listing and attaching to sessions, and whether the app should drive that CLI or only show what it reports.

# Releases

Every update is checked against a main key and a spare kept off the laptop. What is left to weigh:

- A key per machine, so a promotion is not tied to one laptop.
- Apple's Developer ID signing and notarisation, kept as an option since the install script was chosen over it.
- Checking the first install as well as updates. The install script comes from the same release as the zip it fetches, so checking one against the other proves little.
- Moving promotion off a laptop, without letting a stolen token publish an update the app accepts.

# Agent Activity

- Which agent a terminal is running, at a glance. Once a second agent is supported and people run two side by side, a row should show whether it holds Claude Code, Codex or another agent, for instance an icon per agent beside the session marker. Grouping terminals by agent automatically could build on the same thing. Waits for a second harness: Claude Code is the only one today, so there is nothing to tell apart.
- The Shared section as a menu: a place where you see the important things your agents have shared at a glance, instead of reading down a list. Today Shared is a plain list of what an agent gave you. Turning it into a menu needs design of its own before anything is built. Still to decide: what makes a shared item important, how items from several agents sit together, and what opening one does.
- A subagent's steps out of its agent's log. The map now knows which subagent took each step and shows them when the log is narrowed to that subagent, but the log itself still mixes every subagent's steps into its agent's. Still to decide: whether they leave the log altogether or fold under a line per subagent.
- Old connections that fade. Everything stays on the agent map for the life of a session. The idea is for a line or a subagent that has been quiet for long enough to fade and then go, the way a connection between neurons dies off, so that a long session's map shows what is live. Still to decide: what counts as quiet, how long, and whether anything faded can be brought back.
- A cleared session leaves the agent map. When `/clear` is used in a terminal, the agent's node for the session it ended should be deleted from the map, along with its subagents and lines, so only the session that follows shows. The app already knows a session was started by a `/clear`. Still to decide: whether the messages that session exchanged with other agents go with it, or stay on the other agents' side.
- Keeping a terminal out of `find`. The plugin's `find` tool lets an agent look up which sessions are working on something, from what each wrote in Agent Activity, without messaging them, and today every session is readable by every agent. The idea is a way to keep one terminal's sessions out of it, for work that should not be read by other agents. `may_read` in `crates/workspace/src/lookup.rs` is the one place that would change. Still to decide: whether the switch sits on a terminal or a tab group, and whether a kept-out session is hidden or listed with nothing to read.
- The agent map by session. Agent Activity's logs belong to agent sessions since they moved off terminals, so a session resumed in another terminal brings its log with it, but the map still belongs to terminals: closing a terminal drops its subagents and lines, and a resumed session starts with an empty map. The idea is for the map to follow the session the way the log does. Still to decide: what the map shows for a session that is not in any open terminal.
- A faster `find` as logs grow. A lookup reads every stored session's log on the workspace's thread when it is asked, so its time grows with what is stored, and an ask that takes longer than a second is refused. If real use gets near that, the lookup needs an index kept as entries are logged, or to run off that thread. Still to decide: nothing until it is slow in use.
- Agents that drive the app: the MCP server that gives an agent its activity tools could later also let it work with terminals the way the user does: open one in a folder with an agent and a first message, name it, move it, put it in a tab group, close it, and read the state of the others. An agent orchestrating a piece of work could then start real sessions itself and keep them organized, instead of the user opening each one by hand. This waits on things the app cannot do yet: it cannot name a row, and it cannot tell a caller which terminal it just opened. Still to decide: how a terminal the user is working in is kept apart from one an agent opened, and how many terminals an agent may open.
- A check an agent can run on a picture it drew. The `draw` tool gives an agent the room, the colours and the rules, but the agent still places text and shapes by hand, so a label can overlap another or run off the edge without it knowing. A check that reads the drawn picture back and reports text that overlaps or leaves the picture would let it fix those before sharing. Still to decide: whether the check runs in the plugin or asks the window, which draws the picture as the user will see it.
- The user's clicks on a picture going back to the agent, for picking between options an agent drew. Still to decide: what a picture marks as something to click, and how the choice reaches the agent.
- Diffs in the panel: whether a step that changed a file can show what changed, and where.
- Whether the "Ask for a note" setting dims while Agent Activity is off, since it does nothing then.
