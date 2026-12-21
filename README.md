<p align="center">
  <img src="data/mace.svg" alt="Mace logo" width="140">
</p>

<h1 align="center">Mace</h1>

<p align="center">
  A Roblox launcher for Linux, with multiple accounts built in.
</p>

<p align="center">
  <a href="https://discord.gg/xkKTJrUQqs">
    <img src="https://img.shields.io/badge/Discord-join-5865F2?logo=discord&logoColor=white" alt="Discord">
  </a>
</p>

Mace runs the macOS Roblox client on Linux through
[Rosemary](https://github.com/microlift/rosemary). Every account gets its own
prefix, so you can play on several of them at the same time.

## Features

- Several accounts running side by side, each with its own login
- Each account gets the Roblox version it needs, so the updater doesn't get in the way
- Join another account's server, or bring every account to yours
- An in-game bar, drawn inside the game, for your server, the server list
  and alts, on any desktop. Pin any of its menus (and resize them) to keep
  them on screen, clickable while you play
- Accounts you aren't using run at a lower frame rate
- Anti-AFK, to keep idle accounts from being kicked. It's off by default: it
  sends input to the game, which may break Roblox's rules
- Roblox's telemetry and crash reports are blocked (you can turn this off)
- An option to hide tabbing out, so games don't know when you switch to
  another window
- Mods for every account: cursor, shift lock cursor, death sound, font, and
  any other file, in the same layout as Bloxstrap's mods folder
- A loading window, and toasts in the game when you join, saying where the
  server is
- Recent games, with Play buttons in Mace Settings and the in-game bar
- Your Discord status shows the game you're playing and as which account,
  with an optional Join button
- Plugins: add your own buttons and menus to the in-game bar, in Luau
- FastFlags, GameMode, MangoHud and per-account settings

## Requirements

- An x86-64 Linux system with a Vulkan driver
- 1 GB of space for [Rosemary](https://github.com/microlift/rosemary), which
  Mace downloads the first time it needs it
- GTK 4 and libadwaita 1.5+ (and Rust, only to build Mace yourself)

On Arch:

```sh
sudo pacman -S gtk4 libadwaita
```

## Install

```sh
curl -L https://github.com/d29l/mace/releases/latest/download/mace-x86_64-linux.tar.gz | tar xz
cd mace-*/ && ./install.sh
```

This adds two apps to your menu: Mace, which starts Roblox, and Mace Settings,
for your accounts, mods and settings. It also makes the Play button on
roblox.com open Mace. If you used Nutmeg before, your settings and login are
picked up automatically.

To build it yourself instead:

```sh
git clone https://github.com/d29l/mace && cd mace
./install.sh
```

In a game, press Insert for the in-game bar (the key can be changed in Mace
Settings, and `mace panel` opens it too).

## Usage

Open Mace Settings, add your accounts and sign in to each one. After that,
start Roblox with Mace (it opens the account you used last), the Play button
on roblox.com, Mace Settings, or the command line:

```sh
mace play [ACCOUNT]       # start Roblox
mace list                 # your accounts and what they're doing
mace start ACCOUNT        # start an account
mace recent               # games played lately
mace gather ACCOUNT       # bring every other account to ACCOUNT's server
mace servers ACCOUNT      # the public servers of ACCOUNT's game
mace why ACCOUNT          # explain why a start failed
```

Run `mace --help` for everything else.

## Plugins

Plugins add buttons and menus to the in-game bar and can act on what happens
in your game. They're written in Luau, the language Roblox scripts use, and
run in a sandbox in Mace, never inside Roblox. Turn them on in Mace Settings →
Plugins, which asks first and says what each one may do.

```sh
mace plugins new hello    # a plugin to start from
mace plugins on hello     # turn it on
```

Saving a plugin's script reloads it in your game. [docs/plugins.md](docs/plugins.md)
has everything plugins can do.

## Update

Mace checks for a new version when it starts, and every hour while it runs.
When there is one, Mace Settings shows an Update button and your game shows a
toast. From a terminal, `mace update` installs it and updates Rosemary and
Roblox. Games that are running keep the old version until they're restarted.

Rosemary is kept at the version Mace was tested with, and goes back to the one
before if a new one crashes. To use another, from
[Butter](https://github.com/microlift/butter) say, choose it in Mace Settings.

A copy installed with `./install.sh --dev` doesn't update itself: run
`git pull` and `./install.sh --dev` again.

## Uninstall

```sh
./uninstall.sh            # keeps your accounts
./uninstall.sh --purge    # removes everything
```

## License

Mace is free software under the [GNU General Public License v3.0 or later](LICENSE).
