# dubSeeStar

Client bureau **Rust** pour piloter un **ZWO SeeStar S30 Pro** via l’API **ASCOM Alpaca** du firmware (port **32323**).

Windows en premier, même code compilable sous Ubuntu. Pas de CUDA, pas de TCP 4700, pas de clé extraite de l’APK : uniquement Alpaca officiel.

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

## Activer Alpaca sur le S30 Pro

1. Allumez le SeeStar et joignez-le en Wi‑Fi :
   - **Mode station** : même réseau maison que le PC (IP DHCP, ex. `192.168.x.x`)
   - **Mode hotspot** : le télescope est en général à **`10.0.0.1`**
2. Ouvrez l’**application officielle SeeStar** (tablette / téléphone).
3. Allez dans **Moi → Gestion de l’appareil → Fonctions d’assistance → Alpaca** et **activez Alpaca**.
4. **Quittez l’app officielle** (ou libérez le contrôle) pour éviter un conflit avec le PC.
5. Dans dubSeeStar : **Rechercher sur le réseau**, ou saisissez l’IP puis **Connecter**.

Le serveur Alpaca écoute le port **32323**. La découverte UDP (**32227**) est souvent silencieuse sur S30 Pro : **Rechercher sur le réseau** envoie aussi une sonde `10.0.0.1:32323` et un balayage HTTP des /24 IPv4 de ce PC (`/management/v1/configureddevices`). L’IP manuelle reste disponible.

Sans fenêtre (diagnostic) : `cargo run -- --scan-once`

Si le port 32323 refuse la connexion, l’application affiche un état **Alpaca désactivé** avec ces mêmes instructions.

## Fonctions de cette version

- Découverte LAN : UDP 32227 (toutes les interfaces IPv4) + sonde `10.0.0.1:32323` + balayage /24 + IP manuelle
- Connexion `telescope/0`, `camera/0` (télé) et `camera/1` (grand-angle) s’il existe ; focusers 0/1 couplés à la même optique
- Pointage : `unpark` si besoin, `slewtocoordinatesasync`, `abortslew`
- Mise au point : pas rentrer/sortir (`move`), position, `ismoving`, `halt` ; pose courte ensuite pour rafraîchir l’aperçu (pas de viseur temps réel Alpaca)
- Pose : `startexposure` / `stopexposure`
- Aperçu JPEG ou ImageBytes Alpaca ; sinon message d’absence / d’erreur (pas de JSON `imagearray` de 8 MP)
- Statut : AD/Déc, alt/az, pointage, suivi, au parc, température du capteur

Hors périmètre : mosaïque, JSON-RPC 4700, CUDA, multi-télescope, compte utilisateur.

La dernière IP / port / coordonnées sont mémorisés dans le dossier de config utilisateur (`%APPDATA%\offroy\dubSeeStar` sous Windows).

## États de l’interface

| État | Signification |
|---|---|
| Vide | Aucune recherche lancée ; IP manuelle disponible |
| Analyse | UDP 32227 + sonde hotspot + balayage /24 |
| Introuvable | Rien n’a répondu ; vérifiez Wi‑Fi, alimentation, Alpaca |
| Connecté | `telescope/0` + `camera/0` OK |
| Pointage | Slew en cours |
| Pose | Exposition en cours |
| Erreur HTTP | Réponse Alpaca ou HTTP en échec |
| Alpaca désactivé | Port 32323 injoignable — activer Alpaca dans l’app officielle |
