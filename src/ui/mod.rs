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

/// Fournisseur probable d'une adresse (index dans `PRESETS`), d'après son domaine ;
/// la saisie libre si on ne le reconnaît pas.
pub fn preset_for_address(address: &str) -> usize {
    let domain = address.rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    let is = |names: &[&str]| names.iter().any(|n| domain == *n || domain.ends_with(&format!(".{n}")));
    let host = if is(&["gmail.com", "googlemail.com"]) {
        "imap.gmail.com"
    } else if is(&["ik.me", "infomaniak.com"]) {
        "mail.infomaniak.com"
    } else if is(&["bluewin.ch"]) {
        "imaps.bluewin.ch"
    } else if is(&["icloud.com", "me.com", "mac.com"]) {
        "imap.mail.me.com"
    } else if is(&["yahoo.com", "yahoo.fr", "ymail.com"]) {
        "imap.mail.yahoo.com"
    } else if is(&["gmx.net", "gmx.ch", "gmx.de", "gmx.com"]) {
        "imap.gmx.net"
    } else if is(&["outlook.com", "hotmail.com", "hotmail.fr", "live.com", "live.fr", "msn.com", "office365.com"]) {
        "outlook.office365.com"
    } else {
        ""
    };
    PRESETS.iter().position(|(_, h, _)| *h == host).unwrap_or(PRESETS.len() - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_is_guessed_from_the_address() {
        let host = |a: &str| PRESETS[preset_for_address(a)].1;
        assert_eq!(host("marie@gmail.com"), "imap.gmail.com");
        assert_eq!(host("marie@HOTMAIL.fr"), "outlook.office365.com");
        assert_eq!(host("marie@mail.icloud.com"), "imap.mail.me.com");
        assert_eq!(host("marie@societe.example"), "");
        assert_eq!(host("pasdadresse"), "");
    }
}
