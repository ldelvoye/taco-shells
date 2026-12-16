# Contributing

Taco Shells is one person's project, built in spare time with a lot of help from coding agents. Bug reports, ideas and small fixes are all welcome.

**Found a bug or want something?** [Open an issue](https://github.com/ldelvoye/taco-shells/issues). For a bug, say what you did, what happened, and which version you run.

**Want to change something?** A small fix can go straight to a pull request. For anything bigger, open an issue first, so you don't spend a weekend on something that doesn't fit. [The roadmap](ROADMAP.md) says what's planned and what's still undecided.

## Building it

You need a Mac with Apple silicon, [rustup](https://rustup.rs), and Apple's command line tools (`xcode-select --install`). Full Xcode isn't needed.

```sh
git clone https://github.com/ldelvoye/taco-shells
cd taco-shells
rustup toolchain install   # the Rust version rust-toolchain.toml pins
cargo xtask run            # build the app and start it
```

The first build needs a network connection and some patience. It downloads the source of [zed](https://github.com/zed-industries/zed), whose gpui library draws the window, and a prebuilt copy of Ghostty's terminal library. Allow about 4 GB of disk in all.

What you build is **Taco Shells Dev**, a separate app with its own settings in `~/.taco-shells-dev`. It never touches the Taco Shells you may already use. `cargo xtask install` puts it in Applications.

## Before a pull request

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test
cargo xtask smoke          # drives the real app, hidden; run it when you change what the window does
```

CI runs all of these on every pull request. For a change to how something looks, add a picture to the pull request.

Commits are kept as they are when a pull request lands, and the next version number is worked out from them. Start each message with `feat:` for something new, `fix:` for a fix, or `docs:`, `ref:`, `test:` or `chore:` for the rest. `git log` has plenty of examples.

## Finding your way around

The app is two programs. One draws the window and keeps track of everything in it. The other, the runtime, holds the shells and their screens. A third, the plugin, is run by Claude Code and tells the app what an agent is doing.

| To change | Start in |
| --- | --- |
| how something looks or reacts to a click | `crates/app` |
| the list of terminals, groups, or what Agent Activity keeps | `crates/workspace` |
| a setting or a keyboard shortcut | `crates/settings` |
| what the app understands of Claude Code | `crates/agents` and `crates/plugin` |
| updates, or setting up Claude Code | `crates/services` |
| the shells themselves | `crates/runtime` |

[AGENTS.md](../AGENTS.md) is the detailed reference: every crate, how they talk to each other, what must not change by accident, and traps already fallen into. It's long and written for coding agents, so don't read it front to back. Open the section about the part you're changing.
