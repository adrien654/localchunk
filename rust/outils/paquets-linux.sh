#!/bin/sh
# Paquets Linux : AppImage et .deb du Serveur et du Client. À lancer dans une base Ubuntu 22.04 (glibc 2.35), pour que
# les programmes marchent aussi sur les distributions plus récentes.
# Usage : sh outils/paquets-linux.sh [--sans-compiler]     Résultat : paquets/sortie-linux/
set -eu
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out=$PWD/paquets/sortie-linux
runtime=$PWD/paquets/runtime-x86_64
# Lanceur AppImage officiel, sans dépendance à libfuse2 (github.com/AppImage/type2-runtime).
runtime_sha=617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46
# Un paquet par nom de la version 1.x : c'est une mise à jour, pas une seconde application.
deb_name() { if [ "$1" = serveur ]; then echo localchunk; else echo localchunk-client; fi; }
# LC_PROFIL=essai : paquets d'essai, jamais à publier.
profil=${LC_PROFIL:-release}
[ "${1:-}" = --sans-compiler ] || cargo build --release --locked -p lc-serveur -p lc-client
[ -f "$runtime" ] || curl -fsSL -o "$runtime" https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64
echo "$runtime_sha  $runtime" | sha256sum -c - >/dev/null
rm -rf "$out" && mkdir -p "$out"

for app in serveur client; do
  if [ $app = serveur ]; then name="LocalChunk Serveur"; about="Héberger des serveurs Minecraft Java, gratuitement"; mime=""; arg=""
  else name="LocalChunk Client"; about="Rejoindre le serveur Minecraft d'un ami par un code"; mime="MimeType=x-scheme-handler/localchunk;"; arg=" %u"; fi
  bin=target/$profil/lc-$app
  for s in LC_SERVEUR_TEST_ROOT LC_CLIENT_TEST_ROOT LC_ANNUAIRE LC_DISCRET; do
    if [ $profil = release ] && grep -q "$s" "$bin"; then echo "$bin : version d'essai ($s)" >&2; exit 1; fi
  done
  pkg=localchunk-$app
  root=$(mktemp -d)
  chmod 755 "$root"
  # Le programme est dans /usr/lib : le script de désinstallation de la version 1.x efface /usr/bin/$pkg juste après la
  # copie des nouveaux fichiers. Le lien est donc posé en dernier, par postinst.
  install -Dm755 "$bin" "$root/usr/lib/$pkg/$pkg"
  install -Dm644 paquets/icone.png "$root/usr/share/icons/hicolor/512x512/apps/$pkg.png"
  install -Dm644 LICENSE "$root/usr/share/doc/$pkg/copyright"
  gzip -9nc THIRD_PARTY_NOTICES.txt > "$root/usr/share/doc/$pkg/THIRD_PARTY_NOTICES.txt.gz"
  chmod 644 "$root/usr/share/doc/$pkg/THIRD_PARTY_NOTICES.txt.gz"
  mkdir -p "$root/usr/share/applications"
  # StartupWMClass : la fenêtre et son icône sont reliées dans la barre des tâches.
  cat > "$root/usr/share/applications/$pkg.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=$name
Comment=$about
Exec=$pkg$arg
Icon=$pkg
Terminal=false
Categories=Game;
StartupWMClass=com.localchunk.$app
$mime
DESKTOP
  sed -i '/^$/d' "$root/usr/share/applications/$pkg.desktop"

  # AppImage
  img=$(mktemp -d)
  chmod 755 "$img"
  cp -a "$root/usr" "$img/usr"
  cp "$img/usr/share/applications/$pkg.desktop" "$img/$pkg.desktop"
  cp paquets/icone.png "$img/$pkg.png"
  ln -s "$pkg.png" "$img/.DirIcon"
  ln -s "usr/lib/$pkg/$pkg" "$img/AppRun"
  label=$(echo "$name" | tr ' ' '-')
  mksquashfs "$img" "$out/$pkg.squashfs" -root-owned -noappend -comp zstd -quiet >/dev/null
  cat "$runtime" "$out/$pkg.squashfs" > "$out/$label-$version-x86_64.AppImage"
  chmod 755 "$out/$label-$version-x86_64.AppImage"
  rm "$out/$pkg.squashfs"

  # .deb : dépendances tirées des bibliothèques réellement liées, plus celles chargées au lancement.
  mkdir -p "$root/DEBIAN" debian
  printf 'Source: localchunk\n\nPackage: %s\nArchitecture: amd64\nDescription: x\n' "$pkg" > debian/control
  deps=$(dpkg-shlibdeps -O --ignore-missing-info "$bin" 2>/dev/null | sed -n 's/^shlibs:Depends=//p')
  rm -r debian
  cat > "$root/DEBIAN/control" <<CONTROL
Package: $(deb_name $app)
Version: $(echo "$version" | tr '-' '~')
Architecture: amd64
Maintainer: Adrien654 <Adrien654@users.noreply.github.com>
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: $deps, libvulkan1, fontconfig
Recommends: mesa-vulkan-drivers, gnome-keyring | kwalletmanager, xdg-utils
Section: games
Priority: optional
Homepage: https://localchunk.com
Description: $name
 $about. Logiciel libre (GPL-3.0-or-later).
CONTROL
  cat > "$root/DEBIAN/postinst" <<SCRIPT
#!/bin/sh
set -e
ln -sf /usr/lib/$pkg/$pkg /usr/bin/$pkg
if command -v update-desktop-database >/dev/null; then update-desktop-database -q /usr/share/applications || true; fi
SCRIPT
  cat > "$root/DEBIAN/postrm" <<SCRIPT
#!/bin/sh
set -e
if [ "\$1" = remove ] || [ "\$1" = purge ]; then rm -f /usr/bin/$pkg; fi
if command -v update-desktop-database >/dev/null; then update-desktop-database -q /usr/share/applications || true; fi
SCRIPT
  chmod 755 "$root/DEBIAN/postinst" "$root/DEBIAN/postrm"
  dpkg-deb --build --root-owner-group -Zxz "$root" "$out/${pkg}_${version}_amd64.deb" >/dev/null
  rm -rf "$root" "$img"
done
ls -l "$out" | awk 'NR>1 { printf "%6.1f Mo  %s\n", $5 / 1048576, $9 }'
