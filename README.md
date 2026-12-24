<p align="center"><img src="assets/static/img/logo.webp" width="340" alt="Lacus Macro logo"></p>

<h1 align="center">Lacus Makro</h1>

<p align="center">A light Windows macro for the Roblox game <b>Sol's RNG</b>, written in Rust.<br>
A fork of <a href="https://github.com/ManasAarohi1/MMacro">MMacro</a> by Manas. <a href="README.de.md">Deutsch</a></p>

![Dashboard](docs/dashboard.jpg)

## What it does

- **Auto fishing**: fishes, sells at Flarg and buys from the fishing shop
- **Items and potions**: Strange Controller, Biome Randomizer, potions when a biome starts, crafting
- **Quest Board, Memory Match and Grail**
- **Merchants and Eden**: tells you when they show up, buys what you picked
- **Biome posts on Discord**, through up to 25 webhooks at the same time. Each one can take only some messages, accounts or biomes
- **Several accounts**: finds the open Roblox windows by itself, without cookies or passwords
- **Anti-AFK, auto reconnect, aura clips** and an optional Discord bot for remote control

| Quick setup on the first start | All webhooks in one list |
| --- | --- |
| ![Quick setup](docs/setup.jpg) | ![Webhooks](docs/webhooks.jpg) |

## What is different from MMacro

- **Rust instead of Python**: one exe, no Python needed, made for weak PCs
- **New accounts page** that reads the open windows. The old manager with `.ROBLOSECURITY` cookies is kept as
  "Legacy accounts" and is off by default: whoever gets such a cookie is in the account without a password
- **Several webhooks** at once
- **Updates itself** from this repository, never while the macro runs. Can be turned off
- **Bug reports** are only sent when you press Send. Links, passwords, webhooks and account names are taken out first
- New look with an anime opening and a quick setup

Not included: Background mode, the live aura list, and the browser sign-in for legacy accounts.
Clips are `.avi`, which Discord does not play in the chat.

## Install

1. Download `LacusMakro.exe` from the [releases page](../../releases).
2. Install **English** as a Windows language (Settings > Time & language > Language & region). It does not have to be the
   display language: the macro reads the game's text with it.
3. Start the exe and follow the quick setup.
4. Open Sol's RNG and press **Start** or **F1**. **F2** stops.

You need Windows 10 or 11 with Microsoft Edge WebView2 (part of Windows 11). The exe is not signed, so Windows may warn
you about an unknown publisher. You can also build it yourself.

## Build it yourself

With [Rust](https://rustup.rs) and the Visual Studio Build Tools (C++):

```powershell
cargo build --release
```

The exe is then in `target\release\LacusMakro.exe`. A build of your own saves bug reports on the PC instead of sending them,
unless you put a Discord webhook link into `bug_webhook.txt` next to the project folder.

## Where things are kept

Settings and walk paths: `%APPDATA%\LacusMakro\Settings`. Logs, stats and clips: `%LOCALAPPDATA%\LacusMakro`.
Settings of MMacro are taken over on the first start.

## Credits

**Lacudev** (developer), **Feffen94** and **möwin** (testers).

Built on MMacro by **Manas**, with fishing logic by **@criticize.** (Coteab) and the legacy account parts by
**Cresqnt** and **Jirach1** (M.J.JARAM). Lacus Makro is not made or supported by them.

## License

[GNU GPL 3.0](LICENSE). Some files are under the GNU AGPL 3.0, see [NOTICE](NOTICE).

Not affiliated with Roblox or Sol's RNG. Use it at your own risk.
