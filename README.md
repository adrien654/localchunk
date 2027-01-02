<p align="center">
  <a href="https://localchunk.com/"><img src="docs/images/banniere-en.jpg" alt="LocalChunk: play Minecraft with friends, on your own server" width="100%"></a>
</p>

<p align="center"><b>English</b> · <a href="README.fr.md">Français</a></p>

<p align="center">
  <a href="https://localchunk.com/download"><img src="https://img.shields.io/badge/Download-7a3cff?style=for-the-badge" alt="Download"></a>
  <a href="https://localchunk.com/"><img src="https://img.shields.io/badge/Try-the%20demo-1d2027?style=for-the-badge" alt="Try the demo"></a>
  <a href="https://discord.gg/KpbC3zSnzU"><img src="https://img.shields.io/badge/Discord-join%20us-5865F2?style=for-the-badge&amp;logo=discord&amp;logoColor=white" alt="Discord"></a>
</p>

<p align="center">
  <a href="https://github.com/adrien654/localchunk/releases/latest"><img src="https://img.shields.io/github/v/release/adrien654/localchunk?style=flat&amp;label=Version&amp;color=7a3cff" alt="Version"></a>
  <a href="https://github.com/adrien654/localchunk/releases"><img src="https://img.shields.io/github/downloads/adrien654/localchunk/total?style=flat&amp;color=7a3cff&amp;label=Downloads" alt="Download"></a>
  <a href="https://github.com/adrien654/localchunk/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/adrien654/localchunk/tests.yml?branch=main&amp;style=flat&amp;label=tests" alt="Tests"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/adrien654/localchunk?style=flat&amp;label=License&amp;color=1d2027" alt="License"></a>
</p>

LocalChunk runs your Minecraft Java server **on your own PC** and connects your friends **directly** to you, with a simple code. No server to rent, no port forwarding, no account.

## How it works

<table>
  <tr>
    <td width="34%"><h3>1. Create your server</h3>Install <b>LocalChunk Serveur</b> and pick a type: Vanilla, Paper, Purpur, Fabric, Forge, NeoForge or hybrid. Java installs itself, in the right version.</td>
    <td width="66%"><img src="docs/images/en-creation.png" alt="Create your server"></td>
  </tr>
  <tr>
    <td width="34%"><h3>2. Share the code</h3>Pick the “LocalChunk P2P” mode. A <code>XXXX-XXXX</code> code appears: send it to your friends. You can change it at any time.</td>
    <td width="66%"><img src="docs/images/en-code.png" alt="Share the code"></td>
  </tr>
  <tr>
    <td width="34%"><h3>3. Your friends join</h3>They install <b>LocalChunk Client</b>, enter the code, then add the address it shows in Minecraft › Multiplayer.</td>
    <td width="66%"><img src="docs/images/en-rejoindre.png" alt="Your friends join"></td>
  </tr>
</table>

<details>
<summary><b>Connection details</b></summary>

```mermaid
flowchart LR
    A["LocalChunk Serveur"] -- "1. create the server<br/>and get a code" --> C(("Code<br/>XXXX-XXXX"))
    C -- "2. the host shares the code" --> B["LocalChunk Client"]
    B <== "3. direct, encrypted<br/>PC-to-PC connection (P2P)" ==> A
```

A public P2P network is only used so that both PCs can find each other. After that, the connection goes **directly** from one PC to the other, end-to-end encrypted. If a direct connection is impossible, a relay takes over: it cannot read the traffic. Nobody can join without the code, and the host can change it at any time.

> **Version 2 was rewritten in Rust.** The host and the players must both use version 2: it does not connect to 1.x versions.

</details>

## Why LocalChunk?

- **Free, forever**: no subscription, no ads, no premium version.
- **No network setup**: no port forwarding, no IP address to share.
- **One code is enough**: give `XXXX-XXXX` to your friends, they join.
- **Mods under control**: they run isolated from your personal files.
- **Open source**: all the code is here, anyone can check it.

## What’s new

**LocalChunk Client 2.3, a preview for Windows.** New look and new logo, in dark and light. It plays with every 2.x version of the Server and is installed by hand. [Download the preview](https://github.com/adrien654/localchunk/releases/tag/v2.3.0-client)

**LocalChunk 2.2, the stable version, for Windows and Linux.** Strong isolation, capped memory and opening with the PC. [Download 2.2](https://localchunk.com/download) · [Release notes](https://github.com/adrien654/localchunk/releases/latest)

> The screenshots on this page show the 2.3 look. Version 2.2 has the same features, with the old look. Server 2.3 and the Linux versions will follow.

## Your PC stays protected

Mods and plugins run isolated from your personal files. Anti-cheat protections can be switched on one by one.

| Mod and plugin isolation | Anti-cheat protections |
|---|---|
| ![Mod and plugin isolation](docs/images/en-isolation.png) | ![Anti-cheat protections](docs/images/en-protections.png) |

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

Both apps are available in 13 languages: English, Français, Español, Deutsch, Italiano, Polski, Русский, Türkçe, 中文（简体）, 日本語, 한국어, हिन्दी and العربية.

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

<details>
<summary><b>Is it really free?</b></summary>

Yes. No account, no subscription, no ads. The server runs on your PC.

</details>

<details>
<summary><b>Does my friend need to open anything on their router?</b></summary>

No, neither of you. If a direct connection is impossible, for example when you are **both** on 4G/5G, a relay takes over. The game may then be a little less responsive.

</details>

<details>
<summary><b>Does the server stay online when I turn off my PC?</b></summary>

No, it runs on your PC. LocalChunk stops it cleanly (world saved) when you close the app.

</details>

<details>
<summary><b>Are mods safe?</b></summary>

By default, LocalChunk isolates them from your PC: they cannot open your personal files or your other servers, or run other programs. They keep access to the network and, on Windows, to folders shared between all accounts. Strong isolation, optional on Windows, also closes the local network, the other programs and the other disks. LocalChunk also checks their checksums and warns you if they are modified, but only install what you trust.

</details>

<details>
<summary><b>Can players see my IP address?</b></summary>

Over P2P, connected PCs see each other's public IP address. Each side can hide its own with a checkbox: the traffic then goes through an encrypted relay, and the game may be less responsive.

</details>

<details>
<summary><b>My friend can't join?</b></summary>

If the whitelist is on, add their Minecraft username in the Players tab. They also need the same Minecraft version (and the same mods for a modded server), shown in their client.

</details>

## Security

Native programs written in Rust, no administrator rights, mods and plugins isolated from the PC, downloaded files verified by checksum (official SHA-1/256/512), server files re-checked at every start, P2P connections encrypted and authenticated by the code, signed updates (Ed25519). To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Source code

- [`rust/`](rust): both apps, for Windows and Linux. Its [README](rust/README.md) (in French) explains how to build: `cargo test --workspace`, then `cargo build --release`.
- The 1.x versions (Electron) stay available in the [history](https://github.com/adrien654/localchunk/tree/v1.2.8).

Libraries and their licenses: [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). Contributions are welcome: open an issue or a pull request.

## License

Copyright (C) 2026 Adrien654. LocalChunk is free software under the [GPL-3.0-or-later](LICENSE) license: you can use, study, modify and redistribute it, as long as redistributed versions stay free.

> LocalChunk is not an official Minecraft product. It is not approved by or associated with Mojang or Microsoft.
