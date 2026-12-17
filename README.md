# Taco Shells

A terminal app for Mac, made for running Claude Code and Codex sessions side by side.

Your terminals sit in a list. See which agents are working, which need you and which have finished. A panel beside the terminal keeps a readable record of each Claude Code session.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/window-dark.png">
  <img src="docs/images/window-light.png" alt="The Taco Shells window: a list of terminals on the left, a Claude Code session in the middle, and Agent Activity on the right with a map of the agents">
</picture>

It needs a Mac with Apple silicon and macOS 12 or later. There's more to look at on [tacoshells.dev](https://tacoshells.dev).

## Installing

Paste this into a terminal:

```sh
curl -fsSL https://github.com/ldelvoye/taco-shells/releases/latest/download/install.sh | sh
```

It downloads the latest release, puts Taco Shells in Applications and opens it. [The script](install.sh) is short enough to read first.

**The app isn't notarised by Apple**, which takes a paid developer account. The command above works anyway. If you download the zip from [the latest release](https://github.com/ldelvoye/taco-shells/releases/latest) in a browser instead, macOS will say the app is damaged. It isn't, and this clears it once the app is in Applications:

```sh
xattr -dr com.apple.quarantine "/Applications/Taco Shells.app"
```

## What you get

### See which agent needs you

Turn on Agent Activity in Settings to see marks beside Claude Code and Codex terminals. A ring turns while the agent works, a red dot means it's waiting for you, and a green check means a turn ended while you were looking elsewhere. The title bar counts the agents waiting for you.

### Agent Activity

The panel follows the selected terminal. For Codex, it shows the current status and a box on the agent map. For Claude Code, it also lets you catch up without scrolling back through the terminal.

- **What it's doing now**, in one line the agent writes itself.
- **The agent map.** Every agent, the subagents it sent out, and the messages agents passed each other. Click an agent to go to its terminal, or a subagent to see only its steps. Full view opens the map in the middle of the window.
- **Shared.** The files, images, links and pull requests the agent handed you. Click one to open it. A pull request shows whether it was open or merged when last seen.
- **The log.** What you asked, the notes the agent wrote as it finished each piece of work, and its steps folded under each note.

Other agents run as they would in any terminal, without marks or activity logs.

### Groups

Right-click a row and choose New group to gather terminals under a name. Click a group's name to collapse it, right-click it to rename or ungroup it, and drag rows or whole groups to rearrange them.

### It comes back as you left it

Quit and reopen, and the same terminals return in the same folders and groups. With Agent Activity on, a terminal that was running Claude Code picks its conversation up again. To start empty each time, turn off "Reopen my terminals" in Settings.

You can also right-click a row and choose Fork with Claude to continue a copy of its conversation in a new terminal.

## Setting up Agent Activity

Agent Activity starts off. Turn it on in Settings or use the Set up button beside a terminal running Claude Code.

**Codex CLI** needs no plugin or configuration changes. Run `codex` as usual. Taco Shells picks up the next status report, even in an open terminal. This works with Codex CLI 0.178.0. Taco Shells doesn't read Codex session files, keep a Codex activity log or resume Codex when it reopens.

**Claude Code** needs version 2.1.280 or later. After turning on Agent Activity, start Claude Code in a new terminal so it picks up the plugin.

In the app's terminals, and only there, Claude Code then loads a small plugin from the app's own folder. The plugin tells the app what the agent is doing. It also gives the agent a few tools: to write a note, share a file, look at the map, and see what your other sessions in the app are working on.

When Claude Code stops after real work without leaving a note, the app asks it for one, which takes it a short extra turn. "Ask for a note" in Settings turns that off.

## What it stores, changes and sends

**On your Mac.** Everything lives in `~/.taco-shells`: your settings, the list of terminals, and the activity logs, which hold your prompts, the agent's notes, what it shared and a line for each step it took. Only your user account can read the logs. Closing a terminal doesn't delete its log. Logs are deleted after 30 days without a change, apart from the current one in a terminal you still have open.

**In Claude Code's files.** Normally nothing. The app's terminals tell Claude Code where the plugin is through an environment variable, `CLAUDE_CODE_PLUGIN_DIRS`, so your `~/.claude` stays as it is. There's one exception. If your Claude Code `settings.json` sets that same variable, yours wins and the plugin never loads, so the app adds its folder to your value and tells you it did. Turning Agent Activity off removes it again, unless you've changed that setting in the meantime. The app also reads Claude Code's list of running sessions, to know their names.

**Over the network.** The app contacts GitHub to look for a new version shortly after it opens and every six hours, and to download one. That's all it sends or fetches: there are no analytics and no crash reports. The plugin talks to the app inside your Mac only. Claude Code itself still talks to Anthropic, as it does in any terminal.

**Updates.** A new version downloads in the background, and nothing changes until you choose to restart. The app refuses any update that isn't signed with the project's key.

**Removing it.** Turn Agent Activity off first, so any change to your Claude Code settings is undone. Then quit, drag Taco Shells to the Trash and delete `~/.taco-shells`.

## Settings and shortcuts

Open Settings from the sliders icon at the bottom left, or with cmd+comma. Every keyboard shortcut is listed there too, and can be changed. The ones to know first are cmd+T for a new terminal, cmd+W to close one, cmd+shift+] and cmd+shift+[ to move between them, and cmd+B to hide the list.

Both panels can sit on the left, right or bottom edge: drag them by their title.

If you'd rather edit files, the settings are in `~/.taco-shells/settings.json` and `~/.taco-shells/keybindings.json`. Changes apply when you save, comments are fine, and the app tells you about any value it can't use.

## Good to know

- Closing a terminal or quitting the app ends what runs in it, as closing a terminal window does. A job started with `nohup` or inside `tmux` keeps running.
- There's no search inside a terminal yet.
- Shortcuts that use symbols expect a US keyboard layout.

## Why

I'm [Lucas](https://lucasdelvoye.com), and this is a personal project. VS Code's terminal list was the only thing I'd found that made several Claude Code sessions easy to follow, but it comes with an editor attached. So I built that part as its own app, and it grew from there.

## Contributing

Found a bug, or missing something? [Open an issue](https://github.com/ldelvoye/taco-shells/issues). [The contributing guide](docs/CONTRIBUTING.md) covers building it, the checks to run and where to start reading. What's planned is in [the roadmap](docs/ROADMAP.md).

## License

[MIT](LICENSE). The terminal emulation is [Ghostty](https://ghostty.org)'s library, and the window is built with [gpui](https://github.com/zed-industries/zed/tree/main/crates/gpui).
