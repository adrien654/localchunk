# LocalChunk

Héberge gratuitement tes serveurs Minecraft Java sur ton PC Windows, et laisse tes amis les rejoindre de n'importe où avec un simple code, **sans serveur tiers, sans ouvrir de port, sans compte**.

Copyright (C) 2026 Adrien654. Logiciel libre et gratuit sous licence **GPL-3.0-or-later**.

> LocalChunk n'est pas un produit officiel Minecraft. Il n'est ni approuvé par Mojang ou Microsoft, ni associé à eux.

## Deux applications

| | Pour qui | Rôle |
|---|---|---|
| **LocalChunk Serveur** | la personne qui héberge | crée et gère les serveurs, génère le code `XXXX-XXXX` |
| **LocalChunk Client** | les amis | entrent le code, puis rejoignent `127.0.0.1` dans Minecraft |

Chaque app existe en **installeur** (mises à jour automatiques) et en **version portable** (aucune installation, mises à jour automatiques aussi).

## Fonctionnalités

- Vanilla, Paper, Purpur, Fabric, Forge, NeoForge ; Java installé automatiquement ; serveurs hybrides (Arclight, Youer).
- Chaque fichier téléchargé est vérifié (SHA-1/256/512 officiels ; Purpur : MD5, seule empreinte publiée), et les fichiers du serveur sont revérifiés à chaque démarrage.
- **LocalChunk P2P** : connexion directe et chiffrée de bout en bout entre PC (HyperDHT + Noise), authentifiée par le code de l'hôte. Le réseau P2P public sert uniquement à se trouver.
- Modes : ce PC, Wi-Fi local, playit.gg, LocalChunk P2P.
- Console, joueurs, whitelist, fichiers, réglages, mods et plugins (Modrinth), déploiements avec retour arrière, backups à chaud vérifiés, planning.
- Protections décochables : anti-xray, anti-AFK, anti-vol, chat signé, limiteur de paquets, masquage des objets, anti-seed-cracking, GrimAC, CoreProtect.

## Sécurité

Interface isolée (sandbox, CSP stricte), messages internes validés, refus de tourner en administrateur, mises à jour signées (Ed25519) et vérifiées (SHA-512). Détails : `RAPPORT-SECURITE.md`. Signaler une faille : voir [SECURITY.md](SECURITY.md).

Les mods et plugins sont du code qui s'exécute sur ton PC : installe uniquement ce en quoi tu as confiance.

## Linux

Testé sur Ubuntu 26.04 (x64). Deux formats par app :

- **.deb** (installé, recommandé) : `sudo apt install ./localchunk-serveur_X.Y.Z_amd64.deb`. Mises à jour : l'app prévient et ouvre la page de téléchargement (l'installation système demande ton mot de passe).
- **AppImage** (portable) : `chmod +x LocalChunk-*.AppImage` puis lancer. Mises à jour automatiques. Si rien ne se passe : installe `libfuse2` (`sudo apt install libfuse2t64`) ou lance avec `--appimage-extract-and-run`. Sur Ubuntu 24.04+, si l'AppImage refuse de démarrer (« No usable sandbox »), préfère le .deb, qui installe le profil AppArmor nécessaire.

Différences avec Windows : pas d'intégration playit.gg (utilise LocalChunk P2P), pas de règle de pare-feu automatique en mode « Wi-Fi local » (autorise le port dans ufw/firewalld si besoin), pas de mesure GPU. Le serveur P2P et l’enregistrement durable des codes exigent un trousseau de clés de bureau fonctionnel (GNOME Keyring ou KWallet). Sans trousseau réel, le client peut rejoindre sans enregistrer, mais aucun secret n’est écrit en clair. Les anciennes données en clair sont migrées lorsque le trousseau est disponible ; régénérez les codes précédemment exposés. En mode Wi-Fi local sous Linux, LocalChunk se lie à une adresse IPv4 privée et exige une liste blanche active. Le pare-feu système reste à configurer par l’utilisateur.

## Compiler depuis les sources

Prérequis : Windows 10/11 x64 (ou Linux x64 pour les paquets Linux), Node.js 24.

```powershell
npm ci
node node_modules/electron/install.js
npm test
npm run dist
```

Les exécutables sont créés dans `release/serveur` et `release/client`. Linux (sur une machine Linux ou WSL, Node.js 24) : `npm ci && node node_modules/electron/install.js && npm run dist:linux` (AppImage + .deb).

## Publier une version (mainteneur)

1. Une seule fois : renseigner `GITHUB_REPO` dans `src/shared/project.ts`.
2. Augmenter `version` dans `package.json`, puis `npm run dist`.
3. `npm run release -- --notes "Nouveautés…"` : signe le manifeste avec la clé privée (gardée **hors** du dépôt).
4. Créer une release GitHub `vX.Y.Z` (ni brouillon ni pré-version) et y déposer les 6 fichiers de `release/upload`.

Les apps installées la détectent, la téléchargent, vérifient la signature et l'empreinte, puis l'installent à la fermeture.

## Licence

Copyright (C) 2026 Adrien654

Ce programme est un logiciel libre : vous pouvez le redistribuer et/ou le modifier selon les termes de la GNU General Public License publiée par la Free Software Foundation, version 3 ou (à votre choix) toute version ultérieure. Il est distribué dans l'espoir qu'il sera utile, mais SANS AUCUNE GARANTIE, ni explicite ni implicite, y compris de qualité marchande ou d'adéquation à un usage particulier. Voir le texte complet dans `LICENSE`. Les composants tiers et leurs licences sont listés dans `THIRD_PARTY_NOTICES.txt`, généré à chaque compilation (`npm run notices`).
