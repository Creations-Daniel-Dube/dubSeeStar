# dubSeeStar

Client bureau **Rust** pour piloter un **ZWO SeeStar S30 Pro**.

- **ASCOM Alpaca** (port **32323**) : monture, caméras, focusers, poses, aperçu
- **JSON-RPC** (port **4700**) + flux image (**4800**) : antibuée, filtre Dual-Band, viseur temps réel

Windows en premier, même code compilable sous Ubuntu. Pas de CUDA, pas de dépendance GPL : client JSON-RPC maison. Sur firmware **≥ 7.18**, le port 4700 exige une **clé RSA d’interop** (`seestar.pem`) fournie par vous — dubSeeStar ne la bundle pas.

## Lancer l’application

Prérequis : [Rust](https://rustup.rs/) (édition 2021, rustc ≥ 1.80).

```bat
cd /d M:\0-CRDD\Rust\dubSeeStar
cargo run
```

En version optimisée :

```bat
cargo run --release
```

Au démarrage l’interface est **vide** (pas de sonde réseau automatique). Saisissez une IP ou cliquez **Rechercher sur le réseau**.

### Ubuntu

```bash
sudo apt install build-essential pkg-config libgtk-3-dev libxcb-shape0-dev libxcb-xfixes0-dev
cd /chemin/vers/dubSeeStar
cargo run
```

## Activer Alpaca et libérer le JSON-RPC

1. Allumez le SeeStar et joignez-le en Wi‑Fi :
   - **Mode station** : même réseau maison que le PC (IP DHCP, ex. `192.168.x.x`)
   - **Mode hotspot** : le télescope est en général à **`10.0.0.1`**
2. Ouvrez l’**application officielle SeeStar** (tablette / téléphone).
3. Allez dans **Moi → Gestion de l’appareil → Fonctions d’assistance → Alpaca** et **activez Alpaca**.
4. **Quittez complètement l’app officielle** — elle monopolise souvent le port **4700** (une seule session « maître »).
5. Dans dubSeeStar : **Rechercher sur le réseau**, ou saisissez l’IP puis **Connecter**.

Le serveur Alpaca écoute le port **32323**. Après connexion Alpaca, dubSeeStar ouvre aussi le **JSON-RPC :4700** (handshake `get_verify_str` → signature PEM → `verify_client`) pour antibuée / Dual-Band / viseur.

### Clé interop (`seestar.pem`) — obligatoire sur firmware récent

Sans cette clé, le TCP 4700 s’ouvre, des événements `PiStatus` arrivent, mais **aucune commande** (même `get_device_state`) n’est acquittée. Fermer l’app tablette ne suffit pas.

1. Obtenez un fichier `seestar.pem` (clé privée RSA d’interop — même approche que seestar_alp / seestarpy ; extraction depuis l’APK officielle que vous possédez, ou copie depuis une install seestar_alp déjà configurée).
2. Placez-le dans l’un de ces emplacements :
   - `%USERPROFILE%\.seestarpy\seestar.pem`
   - `%APPDATA%\offroy\dubSeeStar\seestar.pem`
   - ou indiquez le chemin dans **Réglages → Clé interop JSON-RPC**
   - ou variable d’environnement `SEESTAR_KEY_PATH`
3. Reconnectez dans dubSeeStar — le journal doit afficher **JSON-RPC authentifié**.

Diagnostic : `cargo run --release -- --jsonrpc-ping 192.168.x.x`

La découverte UDP (**32227**) est souvent silencieuse sur S30 Pro : **Rechercher sur le réseau** envoie aussi une sonde `10.0.0.1:32323` et un balayage HTTP des /24 IPv4 de ce PC (`/management/v1/configureddevices`). L’IP manuelle reste disponible.

Sans fenêtre (diagnostic) :

```bat
cargo run -- --scan-once
cargo run -- --jsonrpc-ping 10.0.0.1
```

Si le port 32323 refuse la connexion, l’application affiche un état **Alpaca désactivé** avec les instructions d’activation.

## Fonctions de cette version

- Découverte LAN : UDP 32227 (toutes les interfaces IPv4) + sonde `10.0.0.1:32323` + balayage /24 + IP manuelle
- Connexion `telescope/0`, `camera/0` (télé) et `camera/1` (grand-angle) s’il existe ; focusers 0/1 couplés à la même optique
- Pointage : `unpark` si besoin, `slewtocoordinatesasync`, `abortslew`, `park`, sync coordonnées
- Mise au point : pas rentrer/sortir (`move`), position, `ismoving`, `halt` ; autofocus contraste ; pose courte ou viseur pour juger
- Pose : `startexposure` / `stopexposure` ; sessions en boucle ; sauvegarde JPEG
- Aperçu JPEG ou ImageBytes Alpaca ; clic pour centrage alt-az (FOV S30 Pro 4,6° / 63°)
- **JSON-RPC 4700** : antibuée (`pi_output_set2`), filtre Dual-Band (`set_wheel_position` 2), démarrage de vue
- **Viseur temps réel** : flux binaire TCP **4800** (`begin_streaming`) après `iscope_start_view` — pas de RTSP dans cette version
- **Stellarium** : lancement auto, Remote Control (`:8090`), objet sélectionné → GOTO, sync vue
- Modes **Ciel profond** / **Planétaire** (Soleil/Lune) / **Paysage**
- Statut : AD/Déc, alt/az, pointage, suivi, au parc, température / gain / binning si exposés

Hors périmètre pour l’instant : mosaïque, filé d’étoiles, RTSP 4554/4555, stacking firmware avancé, CUDA, multi-télescope.

### Stellarium

1. Installez Stellarium et activez le plugin **Remote Control** (Auto-start recommandé — dubSeeStar peut aussi le forcer dans `config.ini`).
2. Au démarrage, dubSeeStar tente de lancer Stellarium et de joindre `http://127.0.0.1:8090`.
3. Sélectionnez un objet dans Stellarium, puis **Pointer l’objet Stellarium** dans Ciel profond / Planétaire.

La dernière IP / port / coordonnées sont mémorisés dans le dossier de config utilisateur (`%APPDATA%\offroy\dubSeeStar` sous Windows).

## États de l’interface

| État | Signification |
|---|---|
| Vide | Aucune recherche lancée ; IP manuelle disponible |
| Analyse | UDP 32227 + sonde hotspot + balayage /24 |
| Introuvable | Rien n’a répondu ; vérifiez Wi‑Fi, alimentation, Alpaca |
| Connecté | `telescope/0` + `camera/0` OK (JSON-RPC peut suivre) |
| Pointage | Slew en cours |
| Pose | Exposition en cours |
| Erreur HTTP | Réponse Alpaca ou HTTP en échec |
| Alpaca désactivé | Port 32323 injoignable — activer Alpaca dans l’app officielle |
