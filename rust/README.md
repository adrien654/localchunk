# LocalChunk 2 : le code

Les deux applications (Serveur et Client) sont des programmes natifs écrits en Rust, sans navigateur intégré.
Windows 10/11 et Linux, x64, 13 langues. Licence GPL-3.0-or-later.

| Dossier | Rôle |
|---|---|
| `coeur/` | codes, réseau P2P (hôte et invité), secrets chiffrés par le système, mises à jour signées |
| `gestion/` | serveurs Minecraft : installation, démarrage, backups, mods, protections, planning |
| `interface/` | pièces d'interface communes (champs, éditeur, graphiques, arabe) |
| `serveur/`, `client/` | les deux fenêtres |
| `outils/` | textes, licences, paquets |
| `paquets/` | installeur Windows (NSIS), icône et lanceur AppImage |

## Compiler

Il faut [Rust](https://rustup.rs) 1.100 ou plus récent.

    cargo test --workspace       tests, dont des attaques sur le réseau P2P (rien ne sort du PC)
    cargo build --release        target/release/lc-serveur et lc-client

Sous Linux, paquets nécessaires (noms Debian/Ubuntu) : `build-essential pkg-config cmake clang libxkbcommon-dev
libxkbcommon-x11-dev libwayland-dev libxcb1-dev libx11-xcb-dev libfontconfig-dev libfreetype-dev`.

Paquets : `node outils/paquets.mjs` (Windows, avec NSIS) et `sh outils/paquets-linux.sh` (dans une base Ubuntu 22.04).
Textes : tout est dans `outils/textes.json` ; `node outils/langues.mjs` échoue si une traduction manque.

La fonction `essai` (`--features lc-serveur/essai,lc-client/essai`) sert aux essais : dossier de données choisi par
`LC_SERVEUR_TEST_ROOT` ou `LC_CLIENT_TEST_ROOT`, fenêtre qui ne passe pas devant avec `LC_DISCRET`. Les outils
d'empaquetage refusent un programme compilé avec elle.

## Réseau

Connexion QUIC chiffrée (TLS 1.3) entre les deux PC, avec [iroh](https://iroh.computer). Le code `XXXX-XXXX` passe par
Argon2id ; l'hôte et le joueur prouvent chacun qu'ils le connaissent, sans l'envoyer. Si la connexion directe est
impossible, un relais prend la suite : il ne peut pas lire le trafic. Annuaire et relais sont ceux de la société n0.
L'annuaire ne reçoit pas l'adresse IP de l'hôte ; un relais voit l'adresse des PC qui l'utilisent.

La version 2 ne peut pas se connecter à une version 1.x : l'hôte et les joueurs doivent être à jour.

## Données

Mêmes dossiers que la version 1.x, dont tout est repris : serveurs, backups, réglages, codes, serveurs enregistrés du
Client. Avant la première ouverture, la configuration est copiée dans `Serveurs Minecraft - Backups/_application`.

## Limites connues

- Linux : pas de playit.gg, pas de règle de pare-feu automatique, mesure de la carte graphique seulement pour AMD.
- Linux avec KDE : les secrets de la version 1.x sont dans KWallet, non relu. Un nouveau code d'invitation est créé.
- Les programmes Windows ne sont pas signés par un certificat payant : SmartScreen avertit au premier lancement.
