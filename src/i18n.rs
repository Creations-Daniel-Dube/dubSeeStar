//! Textes de l’interface — français réel, pas d’étiquettes techniques brutes.

pub const WINDOW_TITLE: &str =
    concat!("dubSeeStar   v", env!("CARGO_PKG_VERSION"));
pub const APP_HEADING: &str = "dubSeeStar";
pub const APP_VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));
pub const APP_SUBTITLE: &str = "Pilotage Alpaca du SeeStar S30 Pro";

pub const SECTION_CONNECTION: &str = "Connexion";
pub const SECTION_STATUS: &str = "Statut";
pub const SECTION_GOTO: &str = "Pointage";
pub const SECTION_OPTICS: &str = "Optique";
pub const SECTION_FOCUS: &str = "Mise au point";
pub const SECTION_EXPOSURE: &str = "Pose";
pub const SECTION_PREVIEW: &str = "Aperçu";
pub const SECTION_LOG: &str = "Journal";

pub const MANUAL_IP: &str = "Adresse IP";
pub const PORT: &str = "Port Alpaca";
pub const SCAN: &str = "Rechercher sur le réseau";
pub const CONNECT: &str = "Connecter";
pub const DISCONNECT: &str = "Déconnecter";
pub const FOUND_DEVICES: &str = "Appareils trouvés";
pub const NO_DEVICE_YET: &str = "Aucun appareil listé pour le moment.";
pub const USE_THIS: &str = "Utiliser";

pub const BANNER_EMPTY: &str =
    "Lancez une recherche sur le réseau, ou saisissez l’adresse IP du SeeStar puis Connecter.";
pub const BANNER_SCANNING: &str =
    "Analyse du réseau local (UDP 32227, sonde 10.0.0.1:32323 et balayage IPv4 /24)…";
pub const BANNER_NOT_FOUND: &str = "Aucun SeeStar trouvé. Vérifiez qu’il est allumé, sur le même Wi‑Fi, et que Alpaca est activé.";
pub const BANNER_CONNECTING: &str = "Connexion Alpaca en cours…";
pub const BANNER_CONNECTED: &str = "Connecté.";
pub const BANNER_SLEWING: &str = "Pointage en cours…";
pub const BANNER_EXPOSING: &str = "Pose en cours…";
pub const BANNER_HTTP: &str = "Erreur HTTP";
pub const BANNER_ALPACA_OFF: &str = "Alpaca semble désactivé ou le télescope n’écoute pas le port 32323. Dans l’application officielle SeeStar : Moi → Gestion de l’appareil → Fonctions d’assistance → Alpaca. Activez Alpaca, quittez ensuite l’app officielle, puis réessayez.";

pub const RA: &str = "Ascension droite";
pub const DEC: &str = "Déclinaison";
pub const ALT: &str = "Altitude";
pub const AZ: &str = "Azimut";
pub const SLEWING: &str = "Pointage";
pub const TRACKING: &str = "Suivi";
pub const AT_PARK: &str = "Au parc";
pub const CCD_TEMP: &str = "Température du capteur";
pub const CAMERA_STATE: &str = "État de la caméra";
pub const YES: &str = "oui";
pub const NO: &str = "non";
pub const UNKNOWN: &str = "—";

pub const RA_HINT: &str = "Heures décimales (0–24) ou h:m:s  —  ex. 5,591 ou 5:35:27";
pub const DEC_HINT: &str = "Degrés décimaux (−90 à 90) ou d:m:s  —  ex. 22,02 ou 22:01:00";
pub const GOTO: &str = "Pointer vers ces coordonnées";
pub const ABORT_SLEW: &str = "Arrêter le pointage";
pub const SECTION_ALTAZ: &str = "Déplacement";
pub const ALTAZ_HINT: &str =
    "Un clic déplace l’axe du pas indiqué, puis s’arrête. Azimut + va vers l’est, Plus haut monte.";
pub const ALTAZ_STEP: &str = "Pas (°)";
pub const ALT_UP: &str = "Plus haut";
pub const ALT_DOWN: &str = "Plus bas";
pub const AZ_MINUS: &str = "Azimut −";
pub const AZ_PLUS: &str = "Azimut +";
pub const UNPARK_HINT: &str = "Le télescope est au parc : un déverrouillage (unpark) sera envoyé avant le pointage. Préférez « Ouvrir le bras » ci-dessous.";
pub const ARM: &str = "Bras du télescope";
pub const ARM_HINT: &str =
    "Ouvrir = déployer à l’horizontale (obligatoire avant un pointage). Fermer = ranger au parc.";
pub const ARM_OPEN: &str = "Ouvrir le bras";
pub const ARM_CLOSE: &str = "Fermer le bras (parc)";
pub const THIRD_PARTY_VOICE: &str =
    "Le vocal « Please update the app… » est un bug / avertissement firmware quand une appli tierce est connectée (JSON-RPC). Ce n’est pas une vraie mise à jour à faire — le contrôle peut quand même marcher. Coupez le volume du SeeStar dans l’app officielle si ça agace.";

pub const DURATION: &str = "Durée (s)";
pub const LIGHT_FRAME: &str = "Pose lumière";
pub const START_EXPOSURE: &str = "Démarrer la pose";
pub const STOP_EXPOSURE: &str = "Arrêter la pose";
pub const REFRESH_PREVIEW: &str = "Nouvelle pose d’aperçu";

pub const PREVIEW_EMPTY: &str = "Aucun aperçu pour le moment. Lancez une pose, ou rafraîchissez si une image est déjà prête côté caméra.";
pub const PREVIEW_LOADING: &str = "Téléchargement de l’aperçu…";
pub const PREVIEW_UNAVAILABLE: &str = "Aperçu indisponible : le firmware n’a pas renvoyé de JPEG ni d’ImageBytes Alpaca (le tableau JSON brut est trop lourd, il n’est pas téléchargé).";

pub const CAM_IDLE: &str = "repos";
pub const CAM_WAIT: &str = "attente";
pub const CAM_EXPOSE: &str = "pose";
pub const CAM_READ: &str = "lecture";
pub const CAM_DOWNLOAD: &str = "téléchargement";
pub const CAM_ERROR: &str = "erreur";

pub const LOG_CLEAR: &str = "Effacer le journal";

pub const FOCUS_0: &str = "Focuser 0 — téléobjectif";
pub const FOCUS_1: &str = "Focuser 1 — grand-angle";
pub const FOCUS_POSITION: &str = "Position";
pub const FOCUS_MOVING: &str = "En mouvement…";
pub const FOCUS_IDLE: &str = "À l’arrêt";
pub const FOCUS_STEP: &str = "Pas";
pub const FOCUS_IN: &str = "Rentrer (−)";
pub const FOCUS_OUT: &str = "Sortir (+)";
pub const FOCUS_HALT: &str = "Arrêter";
pub const FOCUS_ABS: &str = "Aller à";
pub const FOCUS_ABS_GO: &str = "Déplacer";
pub const FOCUS_MISSING: &str =
    "Aucun focuser Alpaca n’est disponible (focuser/0 et focuser/1 absents ou en erreur).";
pub const FOCUS_DISCONNECTED: &str = "Connectez le télescope pour commander la mise au point.";
pub const FOCUS_POS_UNKNOWN: &str = "Le firmware ne fournit pas la position.";
pub const FOCUS_HINT: &str =
    "Réglage manuel sur le viseur temps réel uniquement — aucune prise de vue Alpaca.";
pub const FOCUS_RELATIVE: &str = "Focuser relatif : chaque pas s’ajoute à la position courante.";
pub const FOCUS_MAX: &str = "Course max";

pub const PAGE_CONNECTION: &str = "Connexion";
pub const PAGE_SETTINGS: &str = "Réglages";
pub const PAGE_TRIALS: &str = "Essais";
pub const PAGE_DEEP_SKY: &str = "Ciel profond";
pub const PAGE_PLANETARY: &str = "Planétaire";
pub const PAGE_OTHER: &str = "Autres";
pub const NAV_SCREENS: &str = "Écrans";

pub const NOT_VIA_ALPACA: &str =
    "Non disponible via Alpaca (commande réservée à l’application officielle / JSON-RPC).";
pub const JSONRPC_REQUIRED: &str =
    "Nécessite JSON-RPC authentifié (port 4700). Reconnectez si besoin.";
pub const JSONRPC_OK: &str = "JSON-RPC prêt";
pub const JSONRPC_DOWN: &str = "JSON-RPC indisponible";
pub const INTEROP_PEM: &str = "Clé interop JSON-RPC";
pub const INTEROP_PEM_HINT: &str =
    "Optionnel : une clé est déjà embarquée. Laissez vide, ou pointez un .pem perso / SEESTAR_KEY_PATH.";
pub const INTEROP_PEM_BROWSE: &str = "Choisir le .pem";
pub const SAVE_SETTINGS: &str = "Enregistrer";

pub const DURATION_FROM_SETTINGS: &str =
    "La même durée est mémorisée dans Réglages. Entre 1 ms et 30 s.";
pub const DURATION_SETTINGS_HINT: &str =
    "Poses d’essai / session uniquement. 1/1000, 8 ms ou 0,25 — entre 1 ms et 30 s.";
pub const AUTOFOCUS_HINT: &str =
    "Sept positions autour du focus courant, scorées sur le viseur (démarre le Live si besoin). Aucun JPEG.";
pub const TRIALS_INTRO: &str =
    "Optique, pointage, mise au point et pose d’essai : ces commandes parlent déjà au SeeStar.";

pub const DEW_HEATER: &str = "Antibuée";
pub const DEW_HEATER_HINT: &str =
    "Chauffage du correcteur via JSON-RPC (pi_output_set2). Indisponible sur Alpaca.";
pub const DEW_HEATER_ON: &str = "Activer l’antibuée";
pub const DEW_HEATER_OFF: &str = "Couper l’antibuée";
pub const DEW_HEATER_STATE_ON: &str = "Antibuée : allumée";
pub const DEW_HEATER_STATE_OFF: &str = "Antibuée : éteinte";

pub const SAVE_DIR: &str = "Images";
pub const SAVE_DIR_FIELD: &str = "Dossier de sauvegarde";
pub const SAVE_DIR_HINT: &str =
    "JPEG uniquement pour les prises / sessions que vous lancez, ou via Enregistrer. Jamais pendant le focus ni le viseur.";
pub const SAVE_DIR_BROWSE: &str = "Choisir un dossier";
pub const SAVE_PREVIEW: &str = "Enregistrer l’aperçu";
pub const SYNC_MOUNT: &str = "Sync monture (Stellarium → SeeStar)";
pub const SYNC_STELLARIUM: &str = "Aligner Stellarium sur la monture";

pub const STELLARIUM: &str = "Stellarium";
pub const STELLARIUM_PATH: &str = "Exécutable Stellarium";
pub const STELLARIUM_PORT: &str = "Port Remote Control";
pub const STELLARIUM_AUTOSTART: &str = "Lancer Stellarium au démarrage";
pub const STELLARIUM_CLOSE_ON_EXIT: &str =
    "Fermer Stellarium à la sortie de dubseestar";
pub const STELLARIUM_ENSURE: &str = "Lancer / rejoindre Stellarium";
pub const STELLARIUM_OFFLINE: &str = "Stellarium hors ligne";
pub const STELLARIUM_READY: &str = "Stellarium prêt";
pub const STELLARIUM_STARTING: &str = "Stellarium…";
pub const STELLARIUM_NO_OBJECT: &str = "Aucun objet sélectionné";
pub const STELLARIUM_GOTO: &str = "Pointer l’objet Stellarium";
pub const STELLARIUM_OBJECT: &str = "Objet Stellarium";

pub const DEEP_SKY_INTRO: &str =
    "Sélectionnez un objet dans Stellarium, pointez le SeeStar, puis enchaînez les poses. Autofocus et recentrage disponibles.";
pub const DEEP_SKY_CAPTURE: &str = "Session";
pub const DEEP_SKY_TOOLS: &str = "Outils";
pub const AUTOFOCUS: &str = "Mise au point automatique";
pub const DUAL_BAND: &str = "Filtre Dual-Band";
pub const DUAL_BAND_ON: &str = "Dual-Band : activé";
pub const DUAL_BAND_OFF: &str = "Dual-Band : IR-cut";
pub const LIVE_VIEW: &str = "Viseur temps réel";
pub const LIVE_VIEW_START: &str = "Démarrer le viseur";
pub const LIVE_VIEW_STOP: &str = "Arrêter le viseur";
pub const LIVE_VIEW_HINT: &str =
    "Télé : TCP 4800 · Grand-angle : TCP 4804. Pose initiale = temps choisi plus haut. Suit l’optique.";
pub const LIVE_VIEW_ACTIVE: &str = "Viseur en cours";
pub const LIVE_VIEW_AE: &str = "Auto-exposition";
pub const LIVE_VIEW_AE_HINT: &str =
    "Ajuste pose continue et gain selon la luminosité des trames (pas d’AGC firmware).";
pub const START_SESSION: &str = "Démarrer la session";
pub const STOP_SESSION: &str = "Arrêter la session";
pub const RECENTER: &str = "Recentrage";
pub const SESSION_LIVE: &str = "Session en cours — poses enchaînées.";

pub const PLANETARY_INTRO: &str =
    "Soleil et Lune via Stellarium, puis poses courtes en boucle sur le téléobjectif.";
pub const SUN: &str = "Soleil";
pub const MOON: &str = "Lune";
pub const SUN_FILTER: &str =
    "Le filtre solaire physique doit être en place avant toute pose vers le Soleil.";
pub const START_SUN: &str = "Pointer le Soleil";
pub const STOP_SUN: &str = "Arrêter";
pub const START_MOON: &str = "Pointer la Lune";
pub const STOP_MOON: &str = "Arrêter";
pub const START_PLANETARY_SESSION: &str = "Démarrer les poses";
pub const STOP_PLANETARY_SESSION: &str = "Arrêter les poses";

pub const OTHER_INTRO: &str =
    "Mosaïque et filé d’étoiles ne sont pas exposés par Alpaca — hors périmètre de cette version.";
pub const MOSAIC: &str = "Mosaïque";
pub const LANDSCAPE: &str = "Paysage";
pub const STAR_TRAIL: &str = "Filé d’étoiles";
pub const LANDSCAPE_INTRO: &str =
    "Choisissez Photo ou Live, puis lancez la prise. Clic pour centrer, autofocus. Grand-angle si dispo ; suivi stellaire coupé.";
pub const LANDSCAPE_EXPOSURE: &str = "Temps de pose (jour)";
pub const LANDSCAPE_PHOTO: &str = "Photo";
pub const LANDSCAPE_VIDEO: &str = "Live";
pub const LANDSCAPE_PHOTO_HINT: &str = "Une pose, puis l’aperçu.";
pub const LANDSCAPE_VIDEO_HINT: &str =
    "Live Alpaca : poses courtes en boucle à l’écran uniquement — aucun JPEG écrit.";
pub const LANDSCAPE_EXPOSURE_HINT: &str =
    "Fraction (1/125), millisecondes (8 ms) ou secondes (0,25). Entre 1 ms et 2 s.";
pub const LANDSCAPE_RANGE: &str = "Temps de pose de jour : entre 1 ms et 2 s.";
pub const LANDSCAPE_APPLIED: &str = "Pose retenue";
pub const LANDSCAPE_TAKE_PHOTO: &str = "Prendre la photo";
pub const LANDSCAPE_START_VIDEO: &str = "Démarrer le live";
pub const LANDSCAPE_STOP_VIDEO: &str = "Arrêter le live";
pub const LANDSCAPE_VIDEO_LIVE: &str = "Live en cours — cliquez l’image pour centrer.";
pub const LANDSCAPE_FOV: &str = "Champ de vision";
pub const LANDSCAPE_FOV_HINT: &str =
    "Cliquez dans l’aperçu : le bras se déplace pour amener ce point au centre (FOV télé 4,6° / grand-angle 63°).";
pub const LANDSCAPE_SHUTTER: &str = "Prise";
pub const PREVIEW_CLICK_HINT: &str = "Clic = centrage auto";
pub const CAMERA_GAIN: &str = "Gain";
pub const CAMERA_BIN: &str = "Binning";
pub const CAMERA_COOLER: &str = "Refroidissement";

pub const CAMERA_0: &str = "Caméra 0 — téléobjectif";
pub const CAMERA_1: &str = "Caméra 1 — grand-angle";
pub const OPTICS_PAIR: &str =
    "La pose et l’aperçu utilisent cette caméra ; le focuser du même numéro est couplé (0 avec 0, 1 avec 1).";
pub const CAMERA_MISSING: &str = "Cette caméra n’est pas disponible.";
pub const CAMERA_WIDE_HINT: &str = "Grand-angle : caméra/1 + focuser/1.";
