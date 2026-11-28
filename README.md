# Rusty PST

Export one or several mailboxes cleanly, **every subfolder included**, choosing exactly
which accounts and folders to save. Part of the **Rusty Suite**.

*Français plus bas.*

## Features

- **IMAP accounts** (Gmail, Infomaniak, Swisscom, iCloud, Yahoo, GMX… or any server):
  add as many as needed, include or leave out each one, tick the folders to save.
- **Full folder tree**: the hierarchy of the mailbox is reproduced, at any depth.
- **Formats**: EML (one file per message), MBOX (one file per folder, mboxrd, read by
  Thunderbird and Apple Mail), Maildir++ (Dovecot, Courier, mutt).
- **Safe**: TLS only, server certificates checked; read-only (EXAMINE and BODY.PEEK:
  nothing is changed or marked as read); **passwords are never saved**.
- Large mailboxes: messages are read in batches, memory use stays low; an error in one
  folder does not stop the export of the others; the export can be cancelled.
- 7 languages, Rusty Suite interface, built-in verified update, **portable**.

## Not available yet

- Writing **PST** files (Outlook's format, with optional password) and reading accounts
  directly from **Outlook**: planned. Until then, an MBOX or EML export can be imported
  into Outlook with a free converter, and Outlook accounts can be exported through IMAP.
- Microsoft accounts (Outlook.com, Microsoft 365) mostly refuse IMAP passwords and
  require modern sign-in (OAuth), which is not supported yet.

## Licence

GNU GPL v3 or later.

---

# Rusty PST (français)

Exportez proprement une ou plusieurs boîtes mail, **sous-dossiers compris**, en
choisissant les comptes et les dossiers à sauvegarder.

- Comptes IMAP (Gmail, Infomaniak, Swisscom, iCloud, Yahoo, GMX… ou tout serveur).
- Arborescence complète reproduite, à toute profondeur.
- Formats EML, MBOX (mboxrd), Maildir++.
- TLS uniquement, lecture seule, **mots de passe jamais enregistrés**.
- 7 langues, interface Rusty Suite, mise à jour vérifiée, **portable**.

Pas encore disponible : écriture PST (avec mot de passe facultatif), lecture directe des
comptes Outlook, connexion moderne Microsoft (OAuth).
