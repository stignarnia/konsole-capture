<p align="center"><img src="assets/konsole-capture.svg" width="96" alt=""></p>

# Konsole Capture

> [!WARNING]
> This project was written with the help of AI.

Save a Konsole window with everything in it, close it, and open it again later, even after a
reboot. Nothing runs while it is closed.

It is made for people who keep several coding agents open at once: every Claude Code and
Antigravity CLI (`agy`) tab comes back in its own conversation.

<p align="center"><img src="docs/sessions.png" width="510" alt="The list of saved sessions, each with buttons to show, close or reopen it"></p>

## How it works

- **Capture** saves an open Konsole window under a name you choose. If several windows are open,
  it asks which one. Capturing the same window again updates it.
- **Reopen** opens it again. If it is already open, it comes to the front instead, so a
  conversation never runs twice.
- **Close** saves the window as it is at that moment, then closes it. It asks first if an agent
  is still working.

| Choose a window | Name it |
| --- | --- |
| <img src="docs/choose.png" width="400" alt="Choosing which of two Konsole windows to save"> | <img src="docs/name.png" width="400" alt="Naming the session, with its tabs listed below"> |

## Inside Konsole

The same sessions are in a panel in Konsole itself. Open it with Ctrl+Shift+F3, or from
Plugins → Show Sessions. There, Capture saves the window you are in.

<p align="center"><img src="docs/panel.png" width="825" alt="Konsole with the Sessions panel on its left side"></p>

## What comes back

| Tab | Comes back as |
| --- | --- |
| Claude Code | the same conversation, on the same account (`CLAUDE_CONFIG_DIR`) |
| `agy` | the same conversation |
| Any other program | its command, typed in the right folder but not run until you press Enter |
| Shell | a shell in the same folder |

What doesn't: program memory, scrollback and split layouts. Split panes come back as tabs. An
agent that was in the middle of something is stopped, and you tell it to continue.

## Requirements

- KDE Plasma on Wayland, with Konsole. Tested on Plasma 6 with Konsole 26.12.
- A recent stable Rust to build it. It needs a newer one than 1.98.
- systemd, for `busctl`.
- For the panel inside Konsole: CMake, a C++ compiler, and the development files of Qt 6, KDE
  Frameworks 6 and Extra CMake Modules. Without them you still get the app.

## Install

```sh
git clone https://github.com/stignarnia/konsole-capture.git
cd konsole-capture
./install.sh
```

This builds the app, adds it to your app menu and adds the panel to Konsole. To build the panel it
downloads the source code of your Konsole version from KDE. Everything goes in your home folder, so it
doesn't need root.

Konsole ignores the panel after an update to a new feature release, such as 26.12 to 27.04. Run
`./install.sh` again to bring it back. The app and your sessions aren't affected.

To uninstall it, **along with your saved sessions**:

```sh
./install.sh remove
```

Your agents' conversations are never deleted. They belong to Claude Code and `agy`.

## Look

It is written in Rust with [GPUI](https://crates.io/crates/gpui) and draws its own title bar.
Colours and font come from your Plasma colour scheme. With the
[Klassy](https://github.com/paulmcauley/klassy) decoration it also uses its title bar opacity,
and the window buttons are drawn like Klassy's. KWin draws the shadow around it, in the
size set in Klassy.

## How it finds things

- Konsole's windows and tabs come from its D-Bus interface, and what runs in each from `/proc`.
- Claude Code writes `sessions/<pid>.json` in its config folder for each running session.
- `agy` keeps `presence/<conversation>.lock` open for its current conversation.

The last two aren't documented, so an update to either program could break them.
`konsole-capture list` prints what it sees in your open windows without changing anything.

Sessions are stored in `~/.local/share/konsole-capture/sessions.json`, readable only by you,
because command lines can contain private things.

## License

[MIT](LICENSE)
