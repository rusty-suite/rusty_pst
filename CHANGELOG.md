# Changelog

Toutes les modifications notables de ce projet sont documentées ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sémantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques à la version de `Cargo.toml`.

## [Non publié]

### Ajouté
- Détection d'Outlook classique sur Windows (lecture seule) : fichiers OST/PST de `%LOCALAPPDATA%\Microsoft\Outlook` et `Documents\Outlook Files`, avec adresse, taille et date, et adresses des profils Outlook (registre). Bouton « Ajouter comme compte IMAP » (fournisseur deviné d'après le domaine).
- Le contenu des OST/PST n'est pas lu : la sauvegarde complète passe par IMAP (le nouvel Outlook, sans OST, aussi).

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
