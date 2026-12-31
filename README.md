<p align="center">
  <img src="docs/images/logo.png" alt="LocalChunk logo" width="128">
</p>

<h1 align="center">LocalChunk</h1>

<p align="center"><b>English</b> · <a href="README.fr.md">Français</a></p>

<p align="center">
  <b>Host your Minecraft Java servers for free on your own PC, and play with friends from anywhere with a simple code.</b><br>
  No server to rent, no port forwarding, no account. Windows and Linux.
</p>

<p align="center">
  <a href="https://github.com/adrien654/localchunk/releases"><img src="https://img.shields.io/github/downloads/adrien654/localchunk/total?style=flat&amp;logo=github&amp;color=2ea36f&amp;label=Downloads" alt="Downloads"></a>
  <a href="https://github.com/adrien654/localchunk"><img src="https://img.shields.io/github/stars/adrien654/localchunk?style=flat&amp;logo=github&amp;label=Stars&amp;color=0969da" alt="Stars"></a>
  <a href="https://github.com/adrien654/localchunk/releases/latest"><img src="https://img.shields.io/github/v/release/adrien654/localchunk?style=flat&amp;label=Version&amp;color=0969da" alt="Version"></a>
  <a href="https://github.com/adrien654/localchunk/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/adrien654/localchunk/tests.yml?branch=main&amp;style=flat&amp;label=tests" alt="Tests"></a>
  <a href="https://localchunk.com/download"><img src="https://img.shields.io/badge/Windows%20%7C%20Linux-64--bit-0969da?style=flat" alt="Windows, Linux"></a>
  <a href="https://github.com/adrien654/localchunk/tree/main/rust"><img src="https://img.shields.io/badge/Rust-native-b7410e?style=flat&amp;logo=rust" alt="Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/adrien654/localchunk?style=flat&amp;label=License&amp;color=6e7781" alt="License"></a>
</p>

<p align="center">
  <a href="https://localchunk.com/download"><img src="https://img.shields.io/badge/Download-LocalChunk%202-2ea36f?style=for-the-badge" alt="Download LocalChunk"></a>
  <a href="https://discord.gg/KpbC3zSnzU"><img src="https://img.shields.io/badge/Discord-Join%20us-5865F2?style=for-the-badge&amp;logo=discord&amp;logoColor=white" alt="Discord"></a>
  <a href="https://localchunk.com"><img src="https://img.shields.io/badge/Website-localchunk.com-e08a3c?style=for-the-badge" alt="localchunk.com"></a>
</p>

> **New here?** Visit **[localchunk.com](https://localchunk.com)**: presentation, step-by-step guide, FAQ and direct download buttons for every version.

<p align="center">
  <img src="docs/images/en-code.png" alt="LocalChunk Serveur: the code to give to your friends" width="820">
</p>

> The apps are available in 13 languages: English, Français, Español, Deutsch, Italiano, Polski, Русский, Türkçe, 中文（简体）, 日本語, 한국어, हिन्दी and العربية. The system language is picked on first launch; change it from the 🌐 menu at the bottom of the sidebar (Server and Client).

---

## ✨ New in version 2.2

<p align="center">
  <img src="docs/images/annonce.png" alt="LocalChunk 2.2" width="820">
</p>

| | |
|---|---|
| 🔒 **Strong isolation** | Optional, on Windows: the server can no longer reach your local network, or the other programs and disks of the PC. For a server open to a whole community. |
| 🧠 **Capped memory** | On Windows, a runaway mod can no longer take all of your PC's memory. |
| 🚀 **Open at startup** | A checkbox in Settings opens the app with the PC, in a minimized window. |
| ⚡ **A smooth update** | Servers, worlds, codes and settings are kept. All 2.x versions play together. |

**[⬇️ Download 2.2](https://localchunk.com/download)** · [Try the demo in your browser](https://localchunk.com/) · [Release notes](https://github.com/adrien654/localchunk/releases/latest)

## Why LocalChunk?

Playing together on a Minecraft server usually means renting one, or opening ports on your router (complicated, and risky). LocalChunk runs the server **on your own PC** and connects your friends **directly** to you:

- **Free, forever**: no subscription, no ads, no premium version.
- **No network setup**: no port forwarding, no IP address to share.
- **One code is enough**: give `XXXX-XXXX` to your friends, they join.
- **Mods under control**: they run isolated from your personal files.
- **Open source**: all the code is here, anyone can check it.

## How it works

```mermaid
flowchart LR
    A["LocalChunk Serveur"] -- "1. create the server<br/>and get a code" --> C(("Code<br/>XXXX-XXXX"))
    C -- "2. the host shares the code" --> B["LocalChunk Client"]
    B <== "3. direct, encrypted<br/>PC-to-PC connection (P2P)" ==> A
```

1. **The host** installs **LocalChunk Serveur**, creates a server in a few clicks and picks the "LocalChunk P2P" mode. A `XXXX-XXXX` code appears.
2. **Friends** install **LocalChunk Client** and enter that code.
3. The client shows an address (`127.0.0.1`) to add in Minecraft › Multiplayer. That's it.

A public P2P network is only used so that both PCs can find each other. After that, the connection goes **directly** from one PC to the other, end-to-end encrypted. If a direct connection is impossible, a relay takes over: it cannot read the traffic. Nobody can join without the code, and the host can change it at any time.

> **Version 2 was rewritten in Rust.** The host and the players must both use version 2: it does not connect to 1.x versions.

## Screenshots

| Create a server | Mod and plugin isolation |
|---|---|
| ![Server creation wizard](docs/images/en-creation.png) | ![Mod and plugin isolation](docs/images/en-isolation.png) |
| **Anti-cheat protections** | **LocalChunk Client: join with a code** |
| ![Anti-cheat protections](docs/images/en-protections.png) | ![LocalChunk Client](docs/images/en-rejoindre.png) |

## Discord notifications

Link each server to its own Discord channel with a **webhook**. Your community sees who is playing and whether the server is up, without opening anything.

<p align="center">
  <img src="docs/images/discord-notifications.png" alt="Discord notifications: settings in LocalChunk and messages in a Discord channel" width="820">
</p>

- 🟢 / 🔴 **Players joining and leaving**, with the **number of players online**.
- ✅ / ⏹️ / ⚠️ **Server started, stopped or crashed**.
- **A different webhook for each server**, set when creating the server or later in the **Overview** tab, with a **Send a test** button.
- Safe by design: only real Discord webhook URLs are accepted, no `@everyone` mention is possible, and the full URL is never shown or written to logs.

**Create a webhook:** in Discord, *Edit Channel › Integrations › Webhooks › New Webhook › Copy Webhook URL*, then paste it into LocalChunk.

## Features

**LocalChunk Serveur** (for the host)
- Vanilla, Paper, Purpur, Fabric, Forge, NeoForge, and hybrid servers (Arclight, Youer).
- Java installed automatically, in the right version.
- Live console, players, whitelist, op, bans, server files and settings.
- Mods and plugins from Modrinth, with dependencies, updates and crash diagnosis.
- Verified hot backups, full or partial restore, deployments with one-click rollback, scheduled restarts and backups.
- Toggleable protections: anti-xray, anti-AFK, anti-fly, signed chat, packet limiter, item obfuscation, anti-seed-cracking, GrimAC, CoreProtect.
- Connection modes: this PC, local Wi-Fi, LocalChunk P2P (and playit.gg on Windows).
- **Discord notifications**: link each server to a Discord channel with a webhook, to see who joins or leaves, how many players are online, and when the server starts, stops or crashes.

**LocalChunk Client** (for friends)
- Join with the code, remembered servers, automatic "server reachable" check that shows which Minecraft version to launch.

**Both**
- Installer or portable version, automatic signed updates, fast startup.

## Installation

The easiest way: **[localchunk.com](https://localchunk.com)** has a direct download button for each version. You can also use the [releases page](https://github.com/adrien654/localchunk/releases/latest).

| | Windows 10/11 (x64) | Linux (x64) |
|---|---|---|
| **Host**: LocalChunk Serveur | `LocalChunk-Serveur-Setup-X.Y.Z.exe` (installer) or `…-portable.exe` | `localchunk-serveur_X.Y.Z_amd64.deb` or `…x86_64.AppImage` |
| **Join**: LocalChunk Client | `LocalChunk-Client-Setup-X.Y.Z.exe` or `…-portable.exe` | `localchunk-client_X.Y.Z_amd64.deb` or `…x86_64.AppImage` |

- **Windows**: the executables are not code-signed yet. If SmartScreen shows "Windows protected your PC", click "More info" › "Run anyway". SHA-256 checksums are listed in each release.
- **Linux**: `sudo apt install ./localchunk-serveur_X.Y.Z_amd64.deb`, or make the AppImage executable (`chmod +x`) and run it.
- You need Minecraft Java Edition (official account) to play.

## FAQ

**Is it really free?** Yes. No account, no subscription, no ads. The server runs on your PC.

**Does my friend need to open anything on their router?** No, neither of you. If a direct connection is impossible, for example when you are **both** on 4G/5G, a relay takes over. The game may then be a little less responsive.

**Does the server stay online when I turn off my PC?** No, it runs on your PC. LocalChunk stops it cleanly (world saved) when you close the app.

**Are mods safe?** By default, LocalChunk isolates them from your PC: they cannot open your personal files or your other servers, or run other programs. They keep access to the network and, on Windows, to folders shared between all accounts. Strong isolation, optional on Windows, also closes the local network, the other programs and the other disks. LocalChunk also checks their checksums and warns you if they are modified, but only install what you trust.

**Can players see my IP address?** Over P2P, connected PCs see each other's public IP address. Each side can hide its own with a checkbox: the traffic then goes through an encrypted relay, and the game may be less responsive.

**My friend can't join?** If the whitelist is on, add their Minecraft username in the Players tab. They also need the same Minecraft version (and the same mods for a modded server), shown in their client.

## Security

Native programs written in Rust, no administrator rights, mods and plugins isolated from the PC, downloaded files verified by checksum (official SHA-1/256/512), server files re-checked at every start, P2P connections encrypted and authenticated by the code, signed updates (Ed25519). To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Source code

- [`rust/`](rust): both apps, for Windows and Linux. Its [README](rust/README.md) (in French) explains how to build: `cargo test --workspace`, then `cargo build --release`.
- The 1.x versions (Electron) stay available in the [history](https://github.com/adrien654/localchunk/tree/v1.2.8).

Libraries and their licenses: [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). Contributions are welcome: open an issue or a pull request.

## Links

- 🌐 Website: **[localchunk.com](https://localchunk.com)**
- ⬇ Downloads: [GitHub Releases](https://github.com/adrien654/localchunk/releases/latest)
- 🔒 Security: [SECURITY.md](SECURITY.md)

## License

Copyright (C) 2026 Adrien654. LocalChunk is free software under the [GPL-3.0-or-later](LICENSE) license: you can use, study, modify and redistribute it, as long as redistributed versions stay free.

> LocalChunk is not an official Minecraft product. It is not approved by or associated with Mojang or Microsoft.
