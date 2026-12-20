# LocalChunk 1.0.0 — Rapport de sécurité, tests et licences

Date : 17/12/2026 · Périmètre : LocalChunk Serveur et LocalChunk Client 1.0.0 (installeurs + portables), code source complet.

## 1. Résultats des tests

| Test | Résultat |
|---|---|
| Tests automatiques (`npm test`) | **69/69** |
| Test réel des 6 types (création, démarrage, backup à chaud, monde détruit, restauration, même seed) | **6/6** : Vanilla 26.4.1, Paper 26.4.1, Purpur 26.4, Fabric 26.4.1, Forge 26.4, NeoForge 26.3 |
| P2P réel (réseau public) : mauvais code refusé, connexion par code, ping Minecraft à travers le tunnel en IPv4 et IPv6 | OK |
| P2P entre deux réseaux différents (test de l'utilisateur, NeoForge 26.3) | OK |
| Tour automatique de l'interface (chaque serveur, chaque onglet, Paramètres, assistant pour chaque type) | **29 écrans, 0 erreur JavaScript** |
| Circuit de mise à jour (faux GitHub, vrais fichiers) : signature falsifiée, fichier altéré, version plus ancienne, même version, mise à jour valide | refusée / refusée / ignorée / ignorée / **appliquée** |
| Installeur réel : installation silencieuse d'une version → mise à jour silencieuse vers la suivante → relance automatique → désinstallation propre | OK (aucun fichier, raccourci ni entrée de registre restant) |
| Portables (serveur et client) : démarrage, réseau P2P | OK (prêts en ~150-200 ms après extraction) |
| `npm audit` des dépendances livrées | **0 vulnérabilité** |

**Non testable par moi :** une vraie publication sur GitHub (dépôt pas encore créé), un 2ᵉ PC réel pour la mise à jour d'une version portable, et l'alerte Windows SmartScreen.

## 2. Mises à jour automatiques

| Menace | Protection |
|---|---|
| Compte GitHub piraté, ou fausse release | Manifeste signé **Ed25519** avec une clé privée gardée hors du dépôt (`_SECRET cle de signature`). La clé publique est intégrée à l'app : sans la clé privée, aucune mise à jour n'est acceptée. |
| Fichier modifié en route ou sur le serveur | SHA-512 + taille de chaque exécutable, listés dans le manifeste signé. Le fichier est vérifié **avant** d'être lancé, et supprimé s'il ne correspond pas. |
| Retour forcé vers une vieille version vulnérable | Seule une version strictement plus récente est acceptée. |
| Nom de fichier piégé dans le manifeste | Nom validé (`.exe`, pas de chemin), taille bornée. |
| Source de téléchargement détournée | HTTPS uniquement, liste blanche (`api.github.com`, `github.com`, stockage GitHub), redirections vérifiées. |
| Interruption d'une partie | Rien ne s'installe pendant l'utilisation : téléchargement en arrière-plan, installation **à la fermeture** (serveurs arrêtés proprement d'avant). Désactivable dans les Paramètres. |
| Élévation administrateur | Installation par utilisateur : aucune demande administrateur, ni à l'installation ni aux mises à jour. |

**Points d'attention :**
- **Tant que `GITHUB_REPO` est vide dans `src/shared/project.ts`, les mises à jour sont désactivées** (rien n'est alors contacté). Il faut le renseigner **puis recompiler avant la première publication** : une version publiée sans dépôt renseigné ne se mettra jamais à jour toute seule.
- **La clé privée est le point le plus sensible du projet.** Si elle fuit, quelqu'un peut pousser une mise à jour malveillante à tous les utilisateurs ; si elle est perdue, plus aucune mise à jour automatique n'est possible. Sauvegarde-la hors ligne et ne la mets jamais dans le dépôt (`.gitignore` l'exclut).
- Entre la vérification et le lancement de l'installeur, un programme malveillant **déjà présent sur le PC** pourrait remplacer le fichier. Hors périmètre : un tel programme a déjà les droits de l'utilisateur.

## 3. Corrections avant publication

| Gravité | Constat | Correction |
|---|---|---|
| Moyenne | Pas de mécanisme de mise à jour : les correctifs de sécurité n'atteignaient personne | Mises à jour signées (§2) |
| Faible | Identité P2P (et code) d'un serveur supprimé restée sur le disque | Supprimée avec le serveur |
| Faible | Chemin de l'exe portable lu dans l'environnement sans contrôle | Doit être un `.exe` existant, chemin absolu |
| Bug | Serveur enregistré dans le client : message obscur après un « Nouveau code » | Message explicite |
| Bug | Journal de l'hôte : une ligne par connexion Minecraft | Une ligne par invité toutes les 10 min |
| Bug | Test de statut du client : fausse alerte « injoignable » | Corrigé et testé en réel |
| Bug | Assistant : erreur 404 en passant sur Purpur (cause du « Purpur ne marche pas ») | Corrigé ; vérifié par le tour d'interface |
| Confidentialité | Notes internes (matériel, chemins) dans le dossier source | Sorties du dossier publiable |

Autres corrections faites avant publication : playit exposé sur le Wi-Fi, commande administrateur détournable, Fabric sans empreinte, bibliothèques non revérifiées.

## 4. Licences

- **LocalChunk : GPL-3.0-or-later.** Le texte officiel (gnu.org) est dans `LICENSE`, affiché par l'installeur et livré avec les apps.
- **63 composants livrés** : 27 MIT, 4 ISC, 32 Apache-2.0 (famille HyperDHT, chiffrement, réseau). Tous compatibles avec la GPL-3.0. Leurs textes de licence et fichiers NOTICE (exigés par Apache-2.0) sont regroupés dans `THIRD_PARTY_NOTICES.txt`, livré avec les apps. Le script de génération **bloque le build** si une licence non validée apparaît. Un paquet ISC sans fichier de licence (`noise-curve-ed`) reçoit le texte ISC standard.
- Electron / Chromium : leurs licences (`LICENSE.electron.txt`, `LICENSES.chromium.html`) sont livrées à côté de l'exe.
- **Rien n'est redistribué de Mojang** : le serveur Minecraft est téléchargé depuis Mojang sur le PC de l'utilisateur, qui accepte l'EULA dans l'app. Même chose pour Java (Adoptium), Paper, Purpur, Fabric, Forge, NeoForge, playit et les mods/plugins (GrimAC, CoreProtect…) : rien n'est inclus dans les installeurs.
- **Marque Minecraft** : mention « pas un produit officiel… » dans les deux apps et le README ; nom (LocalChunk) et logo original (`build/logo.svg`, icônes générées par `scripts/icon.cjs`) sans reprise des visuels de Minecraft. Les noms Paper, Fabric, etc. sont utilisés seulement pour désigner ces logiciels.
- Les outils de compilation (electron-builder, TypeScript, Vite) ne sont pas livrés : leurs licences n'imposent rien aux utilisateurs.

## 5. Sécurité générale (vérifié, inchangé)

Rendu sandboxé + CSP stricte + aucune requête réseau depuis l'interface ; IPC en liste blanche avec schémas stricts et expéditeur vérifié ; aucun `shell: true`, `eval` ni HTML injecté ; refus de tourner en administrateur ; téléchargements vérifiés ; fichiers du serveur et bibliothèques revérifiés à chaque démarrage ; zip et explorateur de fichiers confinés (liens et jonctions refusés) ; P2P : code étiré par scrypt, preuve mutuelle, limites anti-force-brute, identité client différente par serveur, pont local en boucle locale uniquement.

## 6. Risques résiduels

1. **Mods / plugins** : du code qui s'exécute avec les droits de l'utilisateur. Inhérent.
2. **Exécutables non signés** : Windows SmartScreen affichera « Windows a protégé votre ordinateur » aux premiers téléchargements. Solution gratuite pour l'open source : **SignPath Foundation** (certificat de signature offert aux projets libres, sur dossier).
3. **P2P** : les PC connectés voient l'IP publique l'un de l'autre ; un invité qui connaît le code peut piéger la **première** connexion d'un autre invité (ensuite l'identité du serveur est mémorisée) ; pas de relais si les deux sont en 4G/5G.
4. **Modules natifs** (P2P) hors de l'archive vérifiée par Electron.
5. **APIs `safeStorage` synchrones** dépréciées par Electron : à migrer avant leur suppression.
6. **Dépendances de compilation** (tar, minimatch…) avec alertes `npm audit` : non livrées, mais à mettre à jour sur la machine qui compile.

## 7. Avant la première publication

1. Créer le dépôt GitHub, renseigner `GITHUB_REPO` dans `src/shared/project.ts`, recompiler (`npm run dist`).
2. Sauvegarder `_SECRET cle de signature` hors ligne.
3. Activer « Private vulnerability reporting » dans les réglages du dépôt (utilisé par `SECURITY.md`).
4. `npm run release`, puis publier la release `vX.Y.Z` avec les fichiers de `release/upload`.
5. Ne publier ni `notes internes`, ni `_SECRET cle de signature`.
