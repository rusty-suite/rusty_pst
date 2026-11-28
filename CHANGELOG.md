# Changelog

Toutes les modifications notables de ce projet sont documentÃ©es ici.

Le format suit [Keep a Changelog](https://keepachangelog.com/fr/1.1.0/)
et le projet respecte le [Versionnage sÃ©mantique](https://semver.org/lang/fr/) :
`MAJEUR.MINEUR.CORRECTIF`, tags Git `vX.Y.Z` identiques Ã  la version de `Cargo.toml`.

## [Non publiÃ©]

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
