# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

## [0.8.2] - 2026-12-14

### Modifié
- Plus aucun lancement de `tasklist`, `taskkill` ni `reg` (les antivirus y voient un comportement suspect). Outlook en cours d'exécution est détecté et prié de se fermer par l'API de Windows (kit), les profils Outlook sont lus directement dans le registre.
- Kit Rusty Suite v0.26.0.

## [0.8.1] - 2026-12-04

### Modifié
- Kit Rusty Suite v0.14.0 : la mise à jour automatique sous Linux installe le paquet .deb publié (le binaire brut n'est plus publié).

### Corrigé
- Linux : le logo du programme s'affiche dans le dock et la barre des tâches (identifiant d'application = lanceur du paquet .deb).

## [0.8.0] - 2026-12-01

### Ajouté
- Sauvegarde au format **PST** (fichier de données Outlook, un par boîte), depuis toutes les sources (IMAP, POP3, compte Microsoft, fichiers OST/PST) : dossiers et sous-dossiers, expéditeur, destinataires À / Cc / Cci, texte et HTML, pièces jointes et images intégrées, date de réception. S'ouvre directement dans Outlook (Fichier > Ouvrir > Fichier de données Outlook).

### Modifié
- PST devient le format proposé par défaut (les réglages déjà enregistrés gardent leur format).

## [0.7.2] - 2026-11-30

### Modifié
- Recherche des mises à jour à chaque démarrage (et non plus une fois par jour) : une nouvelle version est proposée dès le lancement suivant (kit rusty_kit v0.7.0).

## [0.7.1] - 2026-11-30

### Modifié
- Mise à jour : animation de travail pendant le téléchargement et l'installation, fenêtre maintenue ouverte (kit rusty_kit v0.6.0).

## [0.7.0] - 2026-11-30

### Ajouté
- Nouveaux formats d'export : archive HTML consultable dans un navigateur (dossiers, pages des messages, pièces jointes, .eml d'origine ; scripts et images distantes bloqués), liste CSV pour tableur (une ligne par message) et liste JSON.
- Comptes POP3 (TLS, port 995) pour les fournisseurs sans IMAP : boîte de réception, rien n'est supprimé du serveur.
- Nouvel Outlook sans connexion : guide intégré (export PST d'Outlook.com, ou fichier OST d'Outlook classique) avec bouton d'ouverture du PST téléchargé.

### Modifié
- La connexion Microsoft devient une option avancée (enregistrement d'application nécessaire), repliée par défaut.

## [0.6.0] - 2026-11-30

### Ajouté
- Comptes Microsoft (nouvel Outlook, Outlook.com, Microsoft 365) : connexion Microsoft par code (OAuth 2.0, flux « code d'appareil »), lecture par Microsoft Graph, sans IMAP ni mot de passe dans le programme ; chaque message est exporté dans son format d'origine (EML, MBOX, Maildir), arborescence comprise. Jetons gardés en mémoire seulement, renouvelés pendant les longues sauvegardes, limitation de Microsoft respectée.
- Réglage de l'identifiant d'application Microsoft dans la page Comptes et instructions d'enregistrement (README).

### Modifié
- README : fichiers OST/PST et détection des programmes de messagerie décrits.

## [0.5.0] - 2026-11-30

### Ajouté
- Programmes de messagerie de l'ordinateur détectés : Outlook classique, nouvel Outlook et Thunderbird. Une carte par programme (symbole, nom, nombre de profils et d'adresses) ; un clic l'ouvre et montre les adresses à récupérer, chacune ajoutable comme compte IMAP.
- Animation de chargement bien visible pendant la recherche des comptes, puis « Recherche terminée » affiché un instant.

## [0.4.1] - 2026-11-30

### Corrigé
- Kit rusty_kit v0.5.1 : un fichier de réglages illisible est sauvegardé avant d'être remplacé.

## [0.4.0] - 2026-11-29

### Ajouté
- Source « Fichier Outlook local » dans l'assistant d'export, à côté des comptes IMAP : lecture directe d'un PST (ANSI et Unicode) ou d'un OST (Outlook 2013+ compris, non vérifié sur un vrai fichier) sans IMAP, en Rust pur (`outlook-pst-ost`, `mail-builder`), exportée en EML, MBOX ou Maildir avec toute la hiérarchie des dossiers.
- Reconstruction des messages : en-têtes de transport d'origine conservés quand ils existent, structure MIME refaite (texte, HTML, pièces jointes, images incrustées, messages joints en `.eml`), sujets encodés, indicateurs lu/répondu/marqué/brouillon.
- Fichier verrouillé ou Outlook ouvert : détection d'`OUTLOOK.EXE`, demande de fermeture propre, lecture d'une copie temporaire supprimée ensuite (l'original n'est jamais modifié) ; annulation possible pendant la copie, la lecture des dossiers et l'export.
- Bilan des éléments non exportés avec leur raison (rendez-vous, contacts, tâches ; messages illisibles).

### Modifié
- Les textes de la détection d'Outlook ne disent plus que les OST/PST ne sont pas lus.

## [0.3.0] - 2026-11-29

### Ajouté
- Détection d'Outlook classique sur Windows (lecture seule) : fichiers OST/PST de `%LOCALAPPDATA%\Microsoft\Outlook` et `Documents\Outlook Files`, avec adresse, taille et date, et adresses des profils Outlook (registre). Bouton « Ajouter comme compte IMAP » (fournisseur deviné d'après le domaine).
- Le contenu des OST/PST n'est pas lu : la sauvegarde complète passe par IMAP (le nouvel Outlook, sans OST, aussi).

### Modifié
- Vérification des mises à jour sans API GitHub, au plus une fois par 24 h, avec un bouton « Vérifier maintenant » dans les Paramètres (rusty_kit v0.5.0).
- Export : progression par boîte (« Boîte n sur N ») et bilan par boîte (messages sauvegardés, erreurs) qui reste affiché à la fin.
- L'onglet Export devient un assistant en étapes : rappel de synchronisation d'Outlook (si des données locales sont détectées) avec confirmation « C'est fait », liste de contrôle des boîtes, dossiers, puis format, destination et nom de chaque boîte.
- Le mot de passe IMAP n'est demandé que pour les boîtes cochées (plus dans Comptes), n'est jamais enregistré et est effacé de la mémoire (zeroize) dès que l'export démarre ou que le fil d'export se termine.
- Chaque boîte est écrite dans son propre dossier, nommé par défaut `adresse_AAAA-MM-JJ` (caractères interdits remplacés, noms rendus uniques) ; une sauvegarde existante du même nom n'est jamais écrasée.

### Corrigé
- Le statut final (point vert ou rouge) de la connexion, de la recherche d'Outlook, de l'export et de la vérification des mises à jour reste visible 1 s avant que l'indicateur disparaisse.

## [0.2.0] - 2026-11-29

### Ajouté
- Fenêtre Paramètres (rouage) avec le réglage « Rechercher les mises à jour », enregistré et respecté au démarrage.

### Modifié
- Nouvelle icône de l'application (fenêtre, exécutable Windows, SVG source dans `assets/img/logo-app.svg`).
- Kit rusty_kit passé en v0.4.0.

### Corrigé
- Après une mise à jour, la nouvelle version se relance correctement (rusty_kit v0.4.0).

## [0.1.0] - 2026-11-28

### Ajouté
- Première version : export de boîtes IMAP (TLS uniquement, lecture seule) en EML,
  MBOX (mboxrd) ou Maildir++, arborescence complète des dossiers reproduite.
- Plusieurs comptes, choix des comptes et des dossiers ; fournisseurs courants
  pré-remplis avec l'aide adaptée (mot de passe d'application…).
- Mots de passe jamais enregistrés ; lecture par lots ; une erreur de dossier
  n'arrête pas l'export ; annulation possible.
- Interface Rusty Suite (rusty_kit v0.3.1), 7 langues, mise à jour intégrée vérifiée
  (SHA-256) avec retour arrière, instance unique, programme portable.
