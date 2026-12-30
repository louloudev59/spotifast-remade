<p align="center">
  <img src="docs/assets/images/logo.svg" alt="Logo de Spotifast" width="88" height="88">
</p>

<h1 align="center">Spotifast Remade</h1>

<p align="center"><strong>Un client Spotify natif et léger, avec la découverte de nouveaux titres en plus.</strong><br>Windows · Linux · macOS</p>

<p align="center">
  <a href="https://github.com/louloudev59/spotifast-remade/releases/latest"><strong>Télécharger</strong></a> ·
  <a href="#installation">Installer</a> ·
  <a href="#premier-lancement">Premier lancement</a> ·
  <a href="#consommation">Consommation</a>
</p>

Spotifast Remade est une version modifiée, non officielle, de
[Spotifast](https://github.com/crmne/spotifast), créé par Carmine Paolino.
L'application est écrite en Rust et n'embarque pas de navigateur.

> **Spotify Premium est nécessaire pour écouter de la musique.** Ce projet n'est
> pas affilié à Spotify, ni maintenu par l'auteur de Spotifast.

## Ce que cette version ajoute

| Fonction | Détail |
|---|---|
| **Aléatoire intelligent** ✨ | Un titre sur trois (réglable) est une découverte, tirée des radios Spotify et visible à l'avance dans la file. |
| **File d'attente modifiable** | Glissez un titre pour changer l'ordre, ou retirez-le avec la croix qui apparaît au survol. Fonctionne aussi avec Soloist. |
| **Statistiques d'écoute** | Écoutes faites dans l'app, profil stats.fm public ou tendances mondiales, avec import, export et image à partager. |
| **Plein écran musical** | Pochette, paroles, commandes, horloge et titre suivant (touche `F`). |
| **Interface** | Pochette floutée en arrière-plan et bibliothèque qui apparaît quand la souris touche le bord gauche. |
| **Données séparées** | Réglages et connexion distincts de ceux du Spotifast officiel. |

Le reste vient de Spotifast : bibliothèque, recherche, paroles, Spotify Connect,
mini-lecteur Winamp, visualisations MilkDrop, thèmes et raccourcis clavier.

### Utiliser l'aléatoire intelligent

Le bouton aléatoire a trois états : **désactivé → aléatoire → aléatoire
intelligent ✨ → désactivé**. L'app laisse de côté les titres de la playlist et
ceux qu'elle sait déjà likés. Les titres que vous ajoutez vous-même à la file
passent toujours en premier.

Pour choisir la fréquence des découvertes, ouvrez les paramètres et réglez
**Nouveaux titres en aléatoire intelligent**, de 1 titre sur 2 à 1 sur 20.

Ce n'est pas le Smart Shuffle de Spotify, réservé à ses propres applications :
les suggestions sont donc différentes.

## Consommation

Mesures faites pendant la lecture d'un titre, avec le lecteur Soloist :

| Ressource | Mesure |
|---|---|
| **Mémoire (PSS)** | 313 à 316 Mio |
| **Mémoire (RSS)** | 363 à 366 Mio |
| **Processeur, moyenne** | 5,3 % d'un cœur, soit environ 0,4 % du processeur entier |
| **Processeur, variation** | 2,5 à 10 % d'un cœur |
| **Taille du programme** | 57,5 Mo |

<details>
<summary><strong>Conditions et méthode</strong></summary>

- **Machine :** Intel Core i7-10750H (12 threads), 14 Gio de mémoire
  utilisable, Ubuntu 26.04.1, session Wayland.
- **Date :** 30 décembre 2026, version de base 0.19.0.
- **Méthode :** 5 relevés de 30 secondes à la suite, lecture active au début et
  à la fin de chacun. Les chiffres additionnent Spotifast et les deux processus
  de Soloist.
- **PSS ou RSS :** le PSS répartit la mémoire partagée entre les programmes. Le
  RSS la compte en entier dans chacun, d'où un total plus élevé.
- **Limites :** une seule machine sous Linux. Rien n'a été mesuré sous Windows
  ou macOS, ni comparé à l'application officielle de Spotify. Le résultat change
  avec la page ouverte, les visualisations et la taille de la bibliothèque.

Sur cette machine, les données de Soloist occupaient aussi 434 Mio sur le disque
et le cache de l'app 51 Mio.

</details>

## Installation

Les fichiers prêts à l'emploi sont sur la page
[Releases](https://github.com/louloudev59/spotifast-remade/releases/latest).
S'il n'y a pas encore de version publiée, suivez
[Compiler depuis les sources](#compiler-depuis-les-sources).

> N'utilisez pas l'installateur de `spotifast.rocks` : il installe le Spotifast
> officiel, sans les ajouts de cette version.

### Windows

Pour Windows 64 bits (Intel ou AMD).

1. Téléchargez `spotifast-remade-windows-x86_64.zip`.
2. Faites un clic droit sur le fichier, puis **Extraire tout**.
3. Placez le dossier où vous voulez, par exemple dans `Documents`.
4. Ouvrez `spotifast.exe`.
5. Si Windows affiche un avertissement SmartScreen, c'est que le programme n'est
   pas signé. Si vous l'avez bien téléchargé depuis ce dépôt, cliquez sur
   **Informations complémentaires**, puis sur **Exécuter quand même**.

Pour un accès rapide, faites un clic droit sur `spotifast.exe` et créez un
raccourci.

### Linux

Pour les PC 64 bits (Intel ou AMD) avec une distribution récente : glibc 2.39 ou
plus, par exemple Ubuntu 24.04. Téléchargez
`spotifast-remade-linux-x86_64.tar.gz`, puis :

```bash
cd ~/Downloads   # ou ~/Téléchargements
tar xzf spotifast-remade-linux-x86_64.tar.gz
cd spotifast-remade-linux-x86_64

# Le programme et son icône
install -Dm755 spotifast ~/.local/opt/spotifast-remade/spotifast
install -Dm644 spotifast.svg ~/.local/share/icons/hicolor/scalable/apps/spotifast.svg

# Le raccourci dans le menu des applications
mkdir -p ~/.local/share/applications
sed "s|^Exec=.*|Exec=$HOME/.local/opt/spotifast-remade/spotifast %u|" \
  spotifast.desktop > ~/.local/share/applications/spotifast.desktop
```

Spotifast apparaît ensuite dans vos applications. Ce raccourci passe avant celui
du Spotifast officiel, s'il est installé.

S'il manque une bibliothèque sur Ubuntu 24.04 ou plus récent :

```bash
sudo apt install libasound2t64 libpipewire-0.3-0t64 libxkbcommon0 libwayland-client0
```

### macOS

Pour les Mac Intel et Apple Silicon.

1. Téléchargez `spotifast-remade-macos-universal.zip` et ouvrez-le.
2. Glissez `Spotifast.app` dans **Applications**. Si le Spotifast officiel y est
   déjà, renommez l'un des deux pour ne pas le remplacer.
3. Ouvrez l'app. macOS la bloque la première fois, car elle n'est pas signée par
   un développeur Apple.
4. Allez dans **Réglages Système → Confidentialité et sécurité**, puis cliquez
   sur **Ouvrir quand même**.

Si macOS indique que l'app est endommagée et que vous l'avez bien téléchargée
depuis ce dépôt :

```bash
xattr -dr com.apple.quarantine /Applications/Spotifast.app
```

## Premier lancement

1. Ouvrez le [tableau de bord développeur de Spotify](https://developer.spotify.com/dashboard)
   et cliquez sur **Create app**.
2. Dans **Redirect URI**, mettez exactement `http://127.0.0.1:8989/login`, et
   cochez **Web API**.
3. Copiez le **Client ID**. Le *Client secret* n'est pas nécessaire : ne le
   partagez jamais.
4. Collez le Client ID dans Spotifast et choisissez de vous connecter avec
   Spotify, puis acceptez dans le navigateur.
5. Pour écouter sur cet ordinateur, suivez la configuration proposée : Soloist,
   le lecteur de Spotify, ou le lecteur intégré.

Le guide de Spotifast détaille
[la connexion](https://spotifast.rocks/getting-started/) et
[Soloist](https://spotifast.rocks/soloist/) (en anglais).

### Afficher ses statistiques stats.fm

Par défaut, la page Statistiques montre ce que vous écoutez dans l'app. Pour y
voir votre profil stats.fm public, fermez Spotifast et mettez votre identifiant
dans `settings.json` :

```json
"statsfm_user": "votre-identifiant"
```

| Système | Emplacement de `settings.json` |
|---|---|
| Windows | `%APPDATA%\paolino\spotifast-custom\config` |
| Linux | `~/.config/spotifast-custom` |
| macOS | `~/Library/Application Support/me.paolino.spotifast-custom` |

## Compiler depuis les sources

Il faut Git et [Rust](https://rustup.rs) 1.98 ou plus récent. La première
compilation peut être longue.

### 1. Installer les outils

**Ubuntu et Debian**

```bash
sudo apt install git build-essential pkg-config cmake clang libclang-dev \
  libasound2-dev libpipewire-0.3-dev libxkbcommon-dev libwayland-dev libgl1-mesa-dev
```

**Fedora**

```bash
sudo dnf install git gcc-c++ cmake clang clang-devel alsa-lib-devel \
  pipewire-devel libxkbcommon-devel wayland-devel mesa-libGL-devel
```

**Arch**

```bash
sudo pacman -S --needed git base-devel cmake clang alsa-lib pipewire libxkbcommon wayland
```

**macOS**, avec [Homebrew](https://brew.sh)

```bash
xcode-select --install
brew install cmake
```

**Windows** : installez [Git](https://git-scm.com) et les
[Build Tools de Visual Studio 2022](https://visualstudio.microsoft.com/fr/downloads/)
avec **Développement Desktop en C++**.

### 2. Compiler et lancer

Sous Linux et macOS :

```bash
git clone https://github.com/louloudev59/spotifast-remade.git
cd spotifast-remade
cargo build --release --locked
./target/release/spotifast
```

Sous Windows, dans PowerShell. Cette commande laisse MilkDrop de côté, ce qui
évite d'installer CMake, LLVM et vcpkg :

```powershell
git clone https://github.com/louloudev59/spotifast-remade.git
cd spotifast-remade
cargo build --release --locked --no-default-features --features soloist-native-audio
.\target\release\spotifast.exe
```

## Mettre à jour et désinstaller

Les mises à jour automatiques sont coupées par défaut : elles viennent du projet
d'origine et remplaceraient cette version. **Laissez-les désactivées.** Pour
mettre à jour, fermez l'app et remplacez-la par le fichier de la dernière
[Release](https://github.com/louloudev59/spotifast-remade/releases/latest).

Pour désinstaller, supprimez l'application. Sous Linux :

```bash
rm -r ~/.local/opt/spotifast-remade
rm ~/.local/share/applications/spotifast.desktop
rm ~/.local/share/icons/hicolor/scalable/apps/spotifast.svg
```

Vos réglages restent dans les dossiers `spotifast-custom` indiqués plus haut.

## En cas de problème

| Problème | À essayer |
|---|---|
| La connexion échoue | Vérifiez que l'adresse de redirection est exactement `http://127.0.0.1:8989/login`. |
| Aucun son | Vérifiez que le compte est Premium et que la lecture sur cet ordinateur est configurée. |
| Pas de découverte ✨ | Attendez quelques secondes. Si vous avez ajouté des titres à la file, ils passent d'abord. |
| Mes changements n'apparaissent pas | Fermez complètement l'app, y compris l'icône près de l'horloge, puis rouvrez-la. |

Pour un bug de cette version, ouvrez une
[issue ici](https://github.com/louloudev59/spotifast-remade/issues), et non sur
le projet d'origine. Relisez les journaux avant de les publier.

## Crédits et licence

- [Spotifast](https://github.com/crmne/spotifast), de Carmine Paolino : le projet
  d'origine (MIT).
- [Listening Stats](https://github.com/Xndr2/listening-stats) : les règles et le
  format des statistiques (MIT).
- L'extension Full Screen de
  [Spicetify-stuff](https://github.com/daksh2k/Spicetify-stuff), de daksh2k :
  l'inspiration du plein écran (MIT).
- [librespot](https://github.com/librespot-org/librespot),
  [egui](https://www.egui.rs), [fastframe](https://fastframe.dev), la police
  [Inter](https://rsms.me/inter/) et les icônes [Lucide](https://lucide.dev).

Distribué sous [licence MIT](LICENSE). Spotify est une marque de Spotify AB.
