# Rusty PST

Export one or several mailboxes cleanly, **every subfolder included**, choosing exactly
which accounts and folders to save. Part of the **Rusty Suite**.

*Français plus bas.*

## Features

- **IMAP accounts** (Gmail, Infomaniak, Swisscom, iCloud, Yahoo, GMX… or any server):
  add as many as needed, include or leave out each one, tick the folders to save.
- **Microsoft accounts** (advanced option): sign in with Microsoft (OAuth device code),
  read through Microsoft Graph. Requires an application registration: see below.
- **Classic Outlook data files** (OST, PST) read directly, without IMAP.
- **Mail programs detected** on the computer (classic Outlook, new Outlook, Thunderbird)
  with their profiles and addresses, ready to be added.
- **Full folder tree**: the hierarchy of the mailbox is reproduced, at any depth.
- **PST backup** (Outlook data file, one per mailbox): folders and subfolders, recipients,
  text and HTML, attachments and inline images; opens directly in Outlook. Messages are
  marked as read and empty folders are skipped (limits of the PST writer).
- **Other formats**: EML (one file per message), MBOX (one file per folder, mboxrd, read by
  Thunderbird and Apple Mail), Maildir++ (Dovecot, Courier, mutt), **HTML archive** (opens in
  any web browser; scripts and remote images blocked), **CSV** list (spreadsheet) and
  **JSON** list.
- **POP3 accounts** (TLS) for providers without IMAP: inbox only, nothing deleted.
- **New Outlook without sign-in**: built-in guide (Outlook.com mailbox export to PST, or the
  OST file of classic Outlook).
- **Safe**: TLS only, server certificates checked; read-only (EXAMINE and BODY.PEEK:
  nothing is changed or marked as read); **passwords are never saved**.
- Large mailboxes: messages are read in batches, memory use stays low; an error in one
  folder does not stop the export of the others; the export can be cancelled.
- 7 languages, Rusty Suite interface, built-in verified update, **portable**.

## Not available yet

- Password-protected PST files, read/unread state in PST files.

## Microsoft account (new Outlook)

Microsoft requires every program that reads e-mails to be registered. The registration is
free and done once; its *application ID* is public (it is not a password).

1. Open https://entra.microsoft.com (sign in with your Microsoft account), then
   **Applications > App registrations > New registration**.
2. Name: `Rusty PST`. Supported account types: **Accounts in any organizational directory
   and personal Microsoft accounts**. Redirect URI: none. Click **Register**.
3. **Authentication**: set **Allow public client flows** to **Yes**, then **Save**.
4. **API permissions > Add a permission > Microsoft Graph > Delegated permissions**: tick
   **Mail.Read** (User.Read is already there), then **Add permissions**.
5. Copy the **Application (client) ID** from the **Overview** page and paste it into
   Rusty PST (Accounts page, *Microsoft account*).

In a company (Microsoft 365), an administrator may have to approve the application once.
Access is read-only (`Mail.Read`): nothing is changed in the mailbox. The sign-in is kept
in memory only, never on disk.

## Licence

GNU GPL v3 or later.

---

# Rusty PST (français)

Exportez proprement une ou plusieurs boîtes mail, **sous-dossiers compris**, en
choisissant les comptes et les dossiers à sauvegarder.

- Comptes IMAP (Gmail, Infomaniak, Swisscom, iCloud, Yahoo, GMX… ou tout serveur).
- **Comptes Microsoft** (nouvel Outlook, Outlook.com, Microsoft 365) : connexion Microsoft,
  lecture par Microsoft Graph, sans IMAP ni mot de passe (réglage unique ci-dessous).
- **Fichiers d'Outlook classique** (OST, PST) lus directement, sans IMAP.
- **Programmes de messagerie détectés** (Outlook classique, nouvel Outlook, Thunderbird).
- Arborescence complète reproduite, à toute profondeur.
- **Sauvegarde PST** (fichier de données Outlook, un par boîte) : dossiers et sous-dossiers,
  destinataires, texte et HTML, pièces jointes et images intégrées ; s'ouvre directement
  dans Outlook. Messages marqués comme lus, dossiers vides non créés.
- Autres formats : EML, MBOX (mboxrd), Maildir++, **archive HTML** (navigateur), listes **CSV** et
  **JSON**.
- **Comptes POP3** (boîte de réception seule) pour les fournisseurs sans IMAP.
- **Nouvel Outlook sans connexion** : guide intégré (export PST d'Outlook.com, ou fichier OST).
- TLS uniquement, lecture seule, **mots de passe jamais enregistrés**.
- 7 langues, interface Rusty Suite, mise à jour vérifiée, **portable**.

Pas encore disponible : PST protégé par mot de passe, état lu / non lu dans le PST.

## Compte Microsoft (nouvel Outlook)

Microsoft exige que chaque programme qui lit des e-mails soit enregistré. L'enregistrement
est gratuit et se fait une fois ; son *identifiant d'application* est public (ce n'est pas
un mot de passe).

1. Ouvrez https://entra.microsoft.com (connexion avec votre compte Microsoft), puis
   **Applications > Inscriptions d'applications > Nouvelle inscription**.
2. Nom : `Rusty PST`. Types de comptes : **Comptes dans un annuaire organisationnel et
   comptes Microsoft personnels**. URI de redirection : aucune. Cliquez sur **Inscrire**.
3. **Authentification** : mettez **Autoriser les flux clients publics** sur **Oui**, puis
   **Enregistrer**.
4. **Autorisations d'API > Ajouter une autorisation > Microsoft Graph > Autorisations
   déléguées** : cochez **Mail.Read** (User.Read est déjà présent), puis **Ajouter**.
5. Copiez l'**ID d'application (client)** de la page **Vue d'ensemble** et collez-le dans
   Rusty PST (page Comptes, *Compte Microsoft*).

En entreprise (Microsoft 365), un administrateur peut devoir approuver l'application une
fois. L'accès est en lecture seule (`Mail.Read`) ; la connexion n'est gardée qu'en mémoire.
