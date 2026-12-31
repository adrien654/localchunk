<p align="center">
  <img src="docs/images/logo.png" alt="Logo LocalChunk" width="128">
</p>

<h1 align="center">LocalChunk</h1>

<p align="center"><a href="README.md">English</a> · <b>Français</b></p>

<p align="center">
  <b>Héberge gratuitement tes serveurs Minecraft Java sur ton PC, et joue avec tes amis de n'importe où avec un simple code.</b><br>
  Sans serveur à louer, sans ouvrir de port sur ta box, sans compte. Windows et Linux.
</p>

<p align="center">
  <a href="https://github.com/adrien654/localchunk/releases"><img src="https://img.shields.io/github/downloads/adrien654/localchunk/total?style=flat&amp;logo=github&amp;color=2ea36f&amp;label=T%C3%A9l%C3%A9chargements" alt="Téléchargements"></a>
  <a href="https://github.com/adrien654/localchunk"><img src="https://img.shields.io/github/stars/adrien654/localchunk?style=flat&amp;logo=github&amp;label=%C3%89toiles&amp;color=0969da" alt="Étoiles"></a>
  <a href="https://github.com/adrien654/localchunk/releases/latest"><img src="https://img.shields.io/github/v/release/adrien654/localchunk?style=flat&amp;label=Version&amp;color=0969da" alt="Version"></a>
  <a href="https://github.com/adrien654/localchunk/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/adrien654/localchunk/tests.yml?branch=main&amp;style=flat&amp;label=tests" alt="Tests"></a>
  <a href="https://localchunk.com/fr/download"><img src="https://img.shields.io/badge/Windows%20%7C%20Linux-64%20bits-0969da?style=flat" alt="Windows, Linux"></a>
  <a href="https://github.com/adrien654/localchunk/tree/main/rust"><img src="https://img.shields.io/badge/Rust-natif-b7410e?style=flat&amp;logo=rust" alt="Rust"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/adrien654/localchunk?style=flat&amp;label=Licence&amp;color=6e7781" alt="Licence"></a>
</p>

<p align="center">
  <a href="https://localchunk.com/fr/download"><img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger-LocalChunk%202-2ea36f?style=for-the-badge" alt="Télécharger LocalChunk"></a>
  <a href="https://discord.gg/KpbC3zSnzU"><img src="https://img.shields.io/badge/Discord-Nous%20rejoindre-5865F2?style=for-the-badge&amp;logo=discord&amp;logoColor=white" alt="Discord"></a>
  <a href="https://localchunk.com/fr/"><img src="https://img.shields.io/badge/Site-localchunk.com-e08a3c?style=for-the-badge" alt="localchunk.com"></a>
</p>

> **Première visite ?** Va sur **[localchunk.com](https://localchunk.com)** : présentation, guide pas à pas, FAQ et boutons de téléchargement direct pour chaque version.

<p align="center">
  <img src="docs/images/fr-code.png" alt="LocalChunk Serveur : le code à donner à ses amis" width="820">
</p>

> Les applications sont disponibles en 13 langues : français, English, Español, Deutsch, Italiano, Polski, Русский, Türkçe, 中文（简体）, 日本語, 한국어, हिन्दी et العربية. La langue du système est choisie au premier lancement ; elle se change avec le menu 🌐 en bas de la barre latérale (Serveur et Client).

---

## ✨ Nouveau dans la version 2.2

<p align="center">
  <img src="docs/images/annonce.png" alt="LocalChunk 2.2" width="820">
</p>

| | |
|---|---|
| 🔒 **Isolation poussée** | En option sous Windows : le serveur n'atteint plus ton réseau local, les autres programmes ni les autres disques du PC. Pour un serveur ouvert à toute une communauté. |
| 🧠 **Mémoire plafonnée** | Sous Windows, un mod qui s'emballe ne peut plus prendre toute la mémoire du PC. |
| 🚀 **Ouverture au démarrage** | Une case dans les Paramètres ouvre l'application avec le PC, en fenêtre réduite. |
| ⚡ **Mise à jour en douceur** | Serveurs, mondes, codes et réglages conservés. Toutes les versions 2.x jouent ensemble. |

**[⬇️ Télécharger la 2.2](https://localchunk.com/fr/download)** · [Essayer la démo dans le navigateur](https://localchunk.com/fr/) · [Notes de version](https://github.com/adrien654/localchunk/releases/latest)

## Pourquoi LocalChunk ?

Jouer à plusieurs sur un serveur Minecraft demande souvent de louer un serveur, ou d'ouvrir des ports sur sa box (compliqué, et risqué). LocalChunk fait tourner le serveur **sur ton propre PC** et relie tes amis **directement** à toi :

- **Gratuit, pour toujours** : pas d'abonnement, pas de publicité, pas de version premium.
- **Aucune configuration réseau** : pas de redirection de port, pas d'IP à donner.
- **Un code suffit** : tu donnes `XXXX-XXXX` à tes amis, ils rejoignent.
- **Mods sous contrôle** : ils tournent isolés de tes fichiers personnels.
- **Open source** : tout le code est ici, vérifiable par tout le monde.

## Comment ça marche

```mermaid
flowchart LR
    A["LocalChunk Serveur"] -- "1. crée le serveur<br/>et obtient un code" --> C(("Code<br/>XXXX-XXXX"))
    C -- "2. l'hôte partage le code" --> B["LocalChunk Client"]
    B <== "3. connexion directe et chiffrée<br/>de PC à PC (P2P)" ==> A
```

1. **L'hôte** installe **LocalChunk Serveur**, crée son serveur en quelques clics et choisit le mode « LocalChunk P2P ». Un code `XXXX-XXXX` s'affiche.
2. **Ses amis** installent **LocalChunk Client** et entrent ce code.
3. Le client affiche une adresse (`127.0.0.1`) à mettre dans Minecraft › Multijoueur. C'est tout.

Un réseau P2P public sert uniquement à ce que vos deux PC se trouvent. Ensuite, la connexion va **directement** de l'un à l'autre, chiffrée de bout en bout. Si la connexion directe est impossible, un relais prend la suite : il ne peut pas lire le trafic. Personne ne peut rejoindre sans le code, et l'hôte peut le changer à tout moment.

> **La version 2 est réécrite en Rust.** L'hôte et les joueurs doivent tous avoir la version 2 : elle ne se connecte pas aux versions 1.x.

## Captures d'écran

| Créer un serveur | Isolation des mods et plugins |
|---|---|
| ![Assistant de création de serveur](docs/images/fr-creation.png) | ![Isolation des mods et plugins](docs/images/fr-isolation.png) |
| **Protections anti-triche** | **LocalChunk Client : rejoindre avec un code** |
| ![Protections anti-triche](docs/images/fr-protections.png) | ![Client LocalChunk](docs/images/fr-rejoindre.png) |

## Notifications Discord

Relie chaque serveur à son propre salon Discord avec un **webhook**. Ta communauté voit qui joue et si le serveur est en ligne, sans rien ouvrir.

<p align="center">
  <img src="docs/images/discord-notifications-fr.png" alt="Notifications Discord : réglage dans LocalChunk et messages dans un salon Discord" width="820">
</p>

- 🟢 / 🔴 **Arrivées et départs des joueurs**, avec le **nombre de connectés**.
- ✅ / ⏹️ / ⚠️ **Serveur allumé, arrêté ou planté**.
- **Un webhook différent pour chaque serveur**, réglable dès la création du serveur ou plus tard dans l'onglet **Aperçu**, avec un bouton **Envoyer un test**.
- Sécurisé : seules les vraies adresses de webhook Discord sont acceptées, aucune mention `@everyone` n'est possible, et l'URL complète n'est jamais affichée ni écrite dans les journaux.

**Créer un webhook :** dans Discord, *Modifier le salon › Intégrations › Webhooks › Nouveau webhook › Copier l'URL du webhook*, puis colle-la dans LocalChunk.

## Fonctionnalités

**LocalChunk Serveur** (pour l'hôte)
- Vanilla, Paper, Purpur, Fabric, Forge, NeoForge, et serveurs hybrides (Arclight, Youer).
- Java installé automatiquement, dans la bonne version.
- Console en direct, joueurs, whitelist, op, bannissements, fichiers et réglages du serveur.
- Mods et plugins depuis Modrinth, avec dépendances, mises à jour et diagnostic en cas de crash.
- Sauvegardes à chaud vérifiées, restauration complète ou partielle, déploiements avec retour arrière en un clic, planning de redémarrages et de sauvegardes.
- Protections décochables : anti-xray, anti-AFK, anti-vol, chat signé, limiteur de paquets, masquage des objets, anti-seed-cracking, GrimAC, CoreProtect.
- Modes de connexion : ce PC, Wi-Fi local, LocalChunk P2P (et playit.gg sous Windows).
- **Notifications Discord** : relie chaque serveur à un salon Discord avec un webhook, pour voir qui arrive ou part, combien de joueurs sont connectés, et quand le serveur s'allume, s'arrête ou plante.

**LocalChunk Client** (pour les amis)
- Rejoindre avec le code, serveurs mémorisés, test automatique « serveur joignable » qui affiche la version à lancer.

**Les deux**
- Installeur ou version portable, mises à jour automatiques et signées, démarrage rapide.

## Installation

Le plus simple : **[localchunk.com](https://localchunk.com)** propose un bouton de téléchargement direct pour chaque version. Tu peux aussi passer par la [page des versions](https://github.com/adrien654/localchunk/releases/latest).

| | Windows 10/11 (x64) | Linux (x64) |
|---|---|---|
| **Héberger** : LocalChunk Serveur | `LocalChunk-Serveur-Setup-X.Y.Z.exe` (installeur) ou `…-portable.exe` | `localchunk-serveur_X.Y.Z_amd64.deb` ou `…x86_64.AppImage` |
| **Rejoindre** : LocalChunk Client | `LocalChunk-Client-Setup-X.Y.Z.exe` ou `…-portable.exe` | `localchunk-client_X.Y.Z_amd64.deb` ou `…x86_64.AppImage` |

- **Windows** : les exécutables ne sont pas encore signés. Si SmartScreen affiche « Windows a protégé votre ordinateur », clique sur « Informations complémentaires » › « Exécuter quand même ». Les empreintes SHA-256 sont indiquées dans chaque version.
- **Linux** : `sudo apt install ./localchunk-serveur_X.Y.Z_amd64.deb`, ou rends l'AppImage exécutable (`chmod +x`) puis lance-la.
- Il te faut Minecraft Java Edition (compte officiel) pour jouer.

## Questions fréquentes

**C'est vraiment gratuit ?** Oui. Pas de compte, pas d'abonnement, pas de publicité. Le serveur tourne sur ton PC.

**Mon ami doit-il ouvrir quelque chose sur sa box ?** Non, ni lui ni toi. Si la connexion directe est impossible, par exemple quand vous êtes **tous les deux** en 4G/5G, un relais prend la suite. Le jeu peut alors être un peu moins réactif.

**Le serveur reste-t-il en ligne si j'éteins mon PC ?** Non : il tourne sur ton PC. LocalChunk l'arrête proprement (monde sauvegardé) quand tu fermes l'app.

**Les mods sont-ils sûrs ?** Par défaut, LocalChunk les isole de ton PC : ils ne peuvent pas ouvrir tes fichiers personnels ou tes autres serveurs, ni lancer d'autres programmes. Ils gardent l'accès au réseau et, sous Windows, aux dossiers partagés entre tous les comptes. L'isolation poussée, en option sous Windows, ferme aussi le réseau local, les autres programmes et les autres disques. LocalChunk vérifie aussi leur empreinte et prévient s'ils sont modifiés, mais installe uniquement ce en quoi tu as confiance.

**Les joueurs voient-ils mon adresse IP ?** En P2P, les PC connectés voient mutuellement leur adresse IP publique. Chacun peut masquer la sienne avec une case : le trafic passe alors par un relais chiffré, et le jeu peut être moins réactif.

**Mon ami ne peut pas entrer ?** Si la whitelist est active, ajoute son pseudo Minecraft dans l'onglet Joueurs. Il doit aussi utiliser la même version de Minecraft (et les mêmes mods pour un serveur moddé), affichée dans son client.

## Sécurité

Programmes natifs écrits en Rust, aucun accès administrateur, mods et plugins isolés du PC, fichiers téléchargés vérifiés par empreinte (SHA-1/256/512 officiels), fichiers du serveur revérifiés à chaque démarrage, connexions P2P chiffrées et authentifiées par le code, mises à jour signées (Ed25519). Pour signaler une faille, voir [SECURITY.md](SECURITY.md).

## Code source

- [`rust/`](rust) : les deux applications, pour Windows et Linux. Son [README](rust/README.md) explique comment compiler : `cargo test --workspace`, puis `cargo build --release`.
- Les versions 1.x (Electron) restent dans l'[historique](https://github.com/adrien654/localchunk/tree/v1.2.8).

Bibliothèques et licences : [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). Les contributions sont les bienvenues : ouvre une issue ou une pull request.

## Liens

- 🌐 Site officiel : **[localchunk.com](https://localchunk.com)**
- ⬇ Téléchargements : [GitHub Releases](https://github.com/adrien654/localchunk/releases/latest)
- 🔒 Sécurité : [SECURITY.md](SECURITY.md)

## Licence

Copyright (C) 2026 Adrien654. LocalChunk est un logiciel libre sous licence [GPL-3.0-or-later](LICENSE) : tu peux l'utiliser, l'étudier, le modifier et le redistribuer, à condition que les versions redistribuées restent libres.

> LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.
