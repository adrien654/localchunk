<p align="center">
  <a href="https://localchunk.com/fr/"><img src="docs/images/banniere-fr.jpg" alt="LocalChunk : joue à Minecraft entre amis, sur ton propre serveur" width="100%"></a>
</p>

<p align="center"><a href="README.md">English</a> · <b>Français</b></p>

<p align="center">
  <a href="https://localchunk.com/fr/download"><img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger-7a3cff?style=for-the-badge" alt="Télécharger"></a>
  <a href="https://localchunk.com/fr/"><img src="https://img.shields.io/badge/Essayer-la%20d%C3%A9mo-1d2027?style=for-the-badge" alt="Essayer la démo"></a>
  <a href="https://discord.gg/KpbC3zSnzU"><img src="https://img.shields.io/badge/Discord-rejoindre-5865F2?style=for-the-badge&amp;logo=discord&amp;logoColor=white" alt="Discord"></a>
</p>

<p align="center">
  <a href="https://github.com/adrien654/localchunk/releases/latest"><img src="https://img.shields.io/github/v/release/adrien654/localchunk?style=flat&amp;label=Version&amp;color=7a3cff" alt="Version"></a>
  <a href="https://github.com/adrien654/localchunk/releases"><img src="https://img.shields.io/github/downloads/adrien654/localchunk/total?style=flat&amp;color=7a3cff&amp;label=T%C3%A9l%C3%A9chargements" alt="Télécharger"></a>
  <a href="https://github.com/adrien654/localchunk/actions/workflows/tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/adrien654/localchunk/tests.yml?branch=main&amp;style=flat&amp;label=tests" alt="Tests"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/adrien654/localchunk?style=flat&amp;label=Licence&amp;color=1d2027" alt="Licence"></a>
</p>

LocalChunk fait tourner ton serveur Minecraft Java **sur ton PC** et relie tes amis **directement** à toi, avec un simple code. Pas de serveur à louer, pas de port à ouvrir, pas de compte.

## Comment ça marche

<table>
  <tr>
    <td width="34%"><h3>1. Crée ton serveur</h3>Installe <b>LocalChunk Serveur</b> et choisis un type : Vanilla, Paper, Purpur, Fabric, Forge, NeoForge ou hybride. Java s’installe tout seul, dans la bonne version.</td>
    <td width="66%"><img src="docs/images/fr-creation.png" alt="Crée ton serveur"></td>
  </tr>
  <tr>
    <td width="34%"><h3>2. Donne le code</h3>Choisis le mode « LocalChunk P2P ». Un code <code>XXXX-XXXX</code> s’affiche : envoie-le à tes amis. Tu peux le changer à tout moment.</td>
    <td width="66%"><img src="docs/images/fr-code.png" alt="Donne le code"></td>
  </tr>
  <tr>
    <td width="34%"><h3>3. Tes amis rejoignent</h3>Ils installent <b>LocalChunk Client</b>, entrent le code, puis ajoutent l’adresse affichée dans Minecraft › Multijoueur.</td>
    <td width="66%"><img src="docs/images/fr-rejoindre.png" alt="Tes amis rejoignent"></td>
  </tr>
</table>

<details>
<summary><b>Détails de la connexion</b></summary>

```mermaid
flowchart LR
    A["LocalChunk Serveur"] -- "1. crée le serveur<br/>et obtient un code" --> C(("Code<br/>XXXX-XXXX"))
    C -- "2. l'hôte partage le code" --> B["LocalChunk Client"]
    B <== "3. connexion directe et chiffrée<br/>de PC à PC (P2P)" ==> A
```

Un réseau P2P public sert uniquement à ce que vos deux PC se trouvent. Ensuite, la connexion va **directement** de l'un à l'autre, chiffrée de bout en bout. Si la connexion directe est impossible, un relais prend la suite : il ne peut pas lire le trafic. Personne ne peut rejoindre sans le code, et l'hôte peut le changer à tout moment.

> **La version 2 est réécrite en Rust.** L'hôte et les joueurs doivent tous avoir la version 2 : elle ne se connecte pas aux versions 1.x.

</details>

## Pourquoi LocalChunk ?

- **Gratuit, pour toujours** : pas d'abonnement, pas de publicité, pas de version premium.
- **Aucune configuration réseau** : pas de redirection de port, pas d'IP à donner.
- **Un code suffit** : tu donnes `XXXX-XXXX` à tes amis, ils rejoignent.
- **Mods sous contrôle** : ils tournent isolés de tes fichiers personnels.
- **Open source** : tout le code est ici, vérifiable par tout le monde.

## Nouveautés

**LocalChunk Client 2.3, en préversion pour Windows.** Nouveau style et nouveau logo, en sombre et en clair. Il joue avec toutes les versions 2.x du Serveur et s’installe à la main. [Télécharger la préversion](https://github.com/adrien654/localchunk/releases/tag/v2.3.0-client)

**LocalChunk 2.2, la version stable, pour Windows et Linux.** Isolation poussée, mémoire plafonnée et ouverture avec le PC. [Télécharger la 2.2](https://localchunk.com/fr/download) · [Notes de version](https://github.com/adrien654/localchunk/releases/latest)

> Les captures de cette page montrent le style de la 2.3. La 2.2 a les mêmes fonctions, avec l’ancien style. Le Serveur 2.3 et les versions Linux arriveront ensuite.

## Ton PC reste protégé

Les mods et plugins tournent isolés de tes fichiers personnels. Les protections contre la triche se cochent une par une.

| Isolation des mods et plugins | Protections anti-triche |
|---|---|
| ![Isolation des mods et plugins](docs/images/fr-isolation.png) | ![Protections anti-triche](docs/images/fr-protections.png) |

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

Les deux applications existent en 13 langues : français, English, Español, Deutsch, Italiano, Polski, Русский, Türkçe, 中文（简体）, 日本語, 한국어, हिन्दी et العربية.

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

<details>
<summary><b>C'est vraiment gratuit ?</b></summary>

Oui. Pas de compte, pas d'abonnement, pas de publicité. Le serveur tourne sur ton PC.

</details>

<details>
<summary><b>Mon ami doit-il ouvrir quelque chose sur sa box ?</b></summary>

Non, ni lui ni toi. Si la connexion directe est impossible, par exemple quand vous êtes **tous les deux** en 4G/5G, un relais prend la suite. Le jeu peut alors être un peu moins réactif.

</details>

<details>
<summary><b>Le serveur reste-t-il en ligne si j'éteins mon PC ?</b></summary>

Non : il tourne sur ton PC. LocalChunk l'arrête proprement (monde sauvegardé) quand tu fermes l'app.

</details>

<details>
<summary><b>Les mods sont-ils sûrs ?</b></summary>

Par défaut, LocalChunk les isole de ton PC : ils ne peuvent pas ouvrir tes fichiers personnels ou tes autres serveurs, ni lancer d'autres programmes. Ils gardent l'accès au réseau et, sous Windows, aux dossiers partagés entre tous les comptes. L'isolation poussée, en option sous Windows, ferme aussi le réseau local, les autres programmes et les autres disques. LocalChunk vérifie aussi leur empreinte et prévient s'ils sont modifiés, mais installe uniquement ce en quoi tu as confiance.

</details>

<details>
<summary><b>Les joueurs voient-ils mon adresse IP ?</b></summary>

En P2P, les PC connectés voient mutuellement leur adresse IP publique. Chacun peut masquer la sienne avec une case : le trafic passe alors par un relais chiffré, et le jeu peut être moins réactif.

</details>

<details>
<summary><b>Mon ami ne peut pas entrer ?</b></summary>

Si la whitelist est active, ajoute son pseudo Minecraft dans l'onglet Joueurs. Il doit aussi utiliser la même version de Minecraft (et les mêmes mods pour un serveur moddé), affichée dans son client.

</details>

## Sécurité

Programmes natifs écrits en Rust, aucun accès administrateur, mods et plugins isolés du PC, fichiers téléchargés vérifiés par empreinte (SHA-1/256/512 officiels), fichiers du serveur revérifiés à chaque démarrage, connexions P2P chiffrées et authentifiées par le code, mises à jour signées (Ed25519). Pour signaler une faille, voir [SECURITY.md](SECURITY.md).

## Code source

- [`rust/`](rust) : les deux applications, pour Windows et Linux. Son [README](rust/README.md) explique comment compiler : `cargo test --workspace`, puis `cargo build --release`.
- Les versions 1.x (Electron) restent dans l'[historique](https://github.com/adrien654/localchunk/tree/v1.2.8).

Bibliothèques et licences : [THIRD_PARTY_NOTICES.txt](THIRD_PARTY_NOTICES.txt). Les contributions sont les bienvenues : ouvre une issue ou une pull request.

## Licence

Copyright (C) 2026 Adrien654. LocalChunk est un logiciel libre sous licence [GPL-3.0-or-later](LICENSE) : tu peux l'utiliser, l'étudier, le modifier et le redistribuer, à condition que les versions redistribuées restent libres.

> LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.
