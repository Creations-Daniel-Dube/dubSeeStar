//! Textes de l’interface — français réel, pas d’étiquettes techniques brutes.

pub const WINDOW_TITLE: &str = "dubSeeStar — SeeStar";
pub const APP_HEADING: &str = "dubSeeStar";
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
pub const UNPARK_HINT: &str = "Le télescope est au parc : un déverrouillage (unpark) sera envoyé avant le pointage. Si le bras ne se déploie pas, initialisez-le une fois dans l’app officielle.";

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
    "Réglage manuel. Après chaque pas, une pose courte met à jour l’aperçu (Alpaca n’offre pas de viseur temps réel).";
pub const FOCUS_RELATIVE: &str = "Focuser relatif : chaque pas s’ajoute à la position courante.";
pub const FOCUS_MAX: &str = "Course max";

pub const PAGE_CONNECTION: &str = "Connexion";
pub const PAGE_SETTINGS: &str = "Réglages";
pub const PAGE_TRIALS: &str = "Essais";
pub const PAGE_DEEP_SKY: &str = "Ciel profond";
pub const PAGE_PLANETARY: &str = "Planétaire";
pub const PAGE_OTHER: &str = "Autres";
pub const NAV_SCREENS: &str = "Écrans";

pub const COMING_SOON: &str = "Fonction à venir…";

pub const DURATION_FROM_SETTINGS: &str =
    "La même durée est mémorisée dans Réglages. Entre 1 ms et 30 s.";
pub const DURATION_SETTINGS_HINT: &str =
    "Poses d’essai et aperçu après la mise au point. 1/1000, 8 ms ou 0,25 — entre 1 ms et 30 s.";
pub const AUTOFOCUS_HINT: &str =
    "Sept poses autour de la position courante, avec le pas affiché. Chaque essai dure au plus 1 s.";
pub const TRIALS_INTRO: &str =
    "Optique, pointage, mise au point et pose d’essai : ces commandes parlent déjà au SeeStar.";

pub const DEW_HEATER: &str = "Antibuée";
pub const DEW_HEATER_HINT: &str =
    "Chauffage du correcteur. La commande n’est pas encore envoyée au télescope.";
pub const DEW_HEATER_ON: &str = "Activer l’antibuée";

pub const SAVE_DIR: &str = "Images";
pub const SAVE_DIR_FIELD: &str = "Dossier de sauvegarde";
pub const SAVE_DIR_HINT: &str =
    "Les poses ne sont pas encore écrites sur le disque. Le chemin est mémorisé pour la suite.";
pub const SAVE_DIR_BROWSE: &str = "Choisir un dossier";

pub const DEEP_SKY_INTRO: &str =
    "Session de ciel profond : séries de poses courtes, mise au point automatique et filtre Dual-Band.";
pub const DEEP_SKY_CAPTURE: &str = "Session";
pub const DEEP_SKY_TOOLS: &str = "Outils";
pub const AUTOFOCUS: &str = "Mise au point automatique";
pub const DUAL_BAND: &str = "Filtre Dual-Band";
pub const START_SESSION: &str = "Démarrer la session";
pub const STOP_SESSION: &str = "Arrêter la session";
pub const RECENTER: &str = "Recentrage";

pub const PLANETARY_INTRO: &str = "Soleil et Lune, en poses courtes.";
pub const SUN: &str = "Soleil";
pub const MOON: &str = "Lune";
pub const SUN_FILTER: &str =
    "Le filtre solaire physique doit être en place avant toute pose vers le Soleil.";
pub const START_SUN: &str = "Démarrer le Soleil";
pub const STOP_SUN: &str = "Arrêter le Soleil";
pub const START_MOON: &str = "Démarrer la Lune";
pub const STOP_MOON: &str = "Arrêter la Lune";

pub const OTHER_INTRO: &str = "Mosaïque et filé d’étoiles restent à venir.";
pub const MOSAIC: &str = "Mosaïque";
pub const LANDSCAPE: &str = "Paysage";
pub const STAR_TRAIL: &str = "Filé d’étoiles";
pub const LANDSCAPE_INTRO: &str =
    "Photo et vidéo de jour : poses courtes pour ne pas saturer le capteur. Le grand-angle est choisi s’il répond, et le suivi des étoiles est coupé.";
pub const LANDSCAPE_EXPOSURE: &str = "Temps de pose (jour)";
pub const LANDSCAPE_PHOTO: &str = "Photo";
pub const LANDSCAPE_VIDEO: &str = "Vidéo";
pub const LANDSCAPE_PHOTO_HINT: &str = "Une pose, puis l’aperçu.";
pub const LANDSCAPE_VIDEO_HINT: &str =
    "Enchaîne des poses courtes et rafraîchit l’aperçu jusqu’à l’arrêt. Aucun fichier vidéo n’est enregistré.";
pub const LANDSCAPE_EXPOSURE_HINT: &str =
    "Fraction (1/125), millisecondes (8 ms) ou secondes (0,25). Entre 1 ms et 2 s.";
pub const LANDSCAPE_RANGE: &str = "Temps de pose de jour : entre 1 ms et 2 s.";
pub const LANDSCAPE_APPLIED: &str = "Pose retenue";
pub const LANDSCAPE_TAKE_PHOTO: &str = "Prendre la photo";
pub const LANDSCAPE_START_VIDEO: &str = "Démarrer la vidéo";
pub const LANDSCAPE_STOP_VIDEO: &str = "Arrêter la vidéo";
pub const LANDSCAPE_VIDEO_LIVE: &str = "Vidéo en cours — l’aperçu se rafraîchit.";
pub const LANDSCAPE_FOV: &str = "Champ de vision";
pub const LANDSCAPE_FOV_HINT: &str =
    "Un clic déplace le bras du pas indiqué, puis s’arrête, pour cadrer le paysage.";
pub const LANDSCAPE_SHUTTER: &str = "Prise";

pub const CAMERA_0: &str = "Caméra 0 — téléobjectif";
pub const CAMERA_1: &str = "Caméra 1 — grand-angle";
pub const OPTICS_PAIR: &str =
    "La pose et l’aperçu utilisent cette caméra ; le focuser du même numéro est couplé (0 avec 0, 1 avec 1).";
pub const CAMERA_MISSING: &str = "Cette caméra n’est pas disponible.";
pub const CAMERA_WIDE_HINT: &str = "Grand-angle : caméra/1 + focuser/1.";
