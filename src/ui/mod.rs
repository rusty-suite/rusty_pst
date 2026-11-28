//! Écrans de Rusty PST.

pub mod accounts;
pub mod export_page;

/// Fournisseurs courants : (nom affiché, serveur IMAP, clé de langue de l'aide).
/// Le dernier élément est la saisie libre.
pub const PRESETS: [(&str, &str, &str); 8] = [
    ("Gmail", "imap.gmail.com", "preset.gmail"),
    ("Infomaniak", "mail.infomaniak.com", "preset.generic"),
    ("Swisscom (bluewin)", "imaps.bluewin.ch", "preset.generic"),
    ("iCloud", "imap.mail.me.com", "preset.app_password"),
    ("Yahoo", "imap.mail.yahoo.com", "preset.app_password"),
    ("GMX", "imap.gmx.net", "preset.generic"),
    ("Outlook.com / Microsoft 365", "outlook.office365.com", "preset.microsoft"),
    ("", "", "preset.other"),
];
