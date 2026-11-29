//! Noms des sauvegardes : un dossier par boîte, nommé d'après son adresse et la date.
//!
//! Logique pure (aucune interface) pour pouvoir la tester ; la sanitisation des
//! caractères interdits est celle de `export::safe_name`, partagée avec les dossiers
//! de messagerie, afin qu'un nom soit valide sur Windows, macOS et Linux.

use crate::export::safe_name;
use chrono::NaiveDate;
use std::path::Path;

/// Longueur maximale d'un nom de dossier de sauvegarde.
pub const MAX_LEN: usize = 120;

/// Nom proposé par défaut : `adresse_AAAA-MM-JJ`. Sans adresse (nom de compte libre),
/// le nom du compte sert de base.
pub fn default_name(address: Option<&str>, label: &str, date: NaiveDate) -> String {
    let base = address.map(str::trim).filter(|a| a.contains('@')).unwrap_or(label.trim());
    let base = if base.is_empty() { "mailbox" } else { base };
    safe_name(&format!("{base}_{}", date.format("%Y-%m-%d")), MAX_LEN)
}

/// Rend les noms sûrs et distincts entre eux : deux boîtes qui portent le même nom
/// reçoivent un suffixe ` (2)`, ` (3)`... (comparaison sans tenir compte de la casse,
/// car Windows et macOS n'en tiennent pas compte).
pub fn unique_names(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(names.len());
    for name in names {
        let safe = safe_name(name, MAX_LEN);
        out.push(first_free(&safe, |candidate| out.iter().any(|o| o.eq_ignore_ascii_case(candidate))));
    }
    out
}

/// Dossier de destination qui n'existe pas encore : une sauvegarde précédente du même
/// jour n'est jamais écrasée ni mélangée avec la nouvelle.
pub fn free_dir_name(dest: &Path, name: &str) -> String {
    first_free(name, |candidate| dest.join(candidate).exists())
}

fn first_free(name: &str, taken: impl Fn(&str) -> bool) -> String {
    if !taken(name) {
        return name.to_string();
    }
    (2..)
        .map(|n| format!("{name} ({n})"))
        .find(|candidate| !taken(candidate))
        .expect("suite infinie")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 29).unwrap()
    }

    #[test]
    fn default_name_is_address_plus_date() {
        assert_eq!(default_name(Some("marie@example.org"), "Perso", day()), "marie@example.org_2026-11-29");
        assert_eq!(default_name(None, "Perso", day()), "Perso_2026-11-29");
        // Un « nom d'utilisateur » sans @ n'est pas une adresse : le nom du compte passe devant.
        assert_eq!(default_name(Some("marie"), "Perso", day()), "Perso_2026-11-29");
        assert_eq!(default_name(None, "  ", day()), "mailbox_2026-11-29");
    }

    #[test]
    fn forbidden_characters_are_replaced() {
        assert_eq!(default_name(None, "Bureau: a/b?*", day()), "Bureau_ a_b___2026-11-29");
        assert_eq!(default_name(None, "CON", day()), "CON_2026-11-29");
        let long = "x".repeat(300);
        assert!(default_name(None, &long, day()).chars().count() <= MAX_LEN);
    }

    #[test]
    fn duplicate_names_get_a_suffix() {
        let names = vec!["a@x.org_2026".to_string(), "A@X.org_2026".to_string(), "b".to_string(), "a@x.org_2026".to_string()];
        assert_eq!(unique_names(&names), vec!["a@x.org_2026", "A@X.org_2026 (2)", "b", "a@x.org_2026 (3)"]);
        assert_eq!(unique_names(&["a/b".to_string()]), vec!["a_b"]);
        assert!(unique_names(&[]).is_empty());
    }

    #[test]
    fn existing_backup_is_never_reused() {
        let dir = std::env::temp_dir().join(format!("rusty_pst_naming_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("m_2026-11-29")).unwrap();
        assert_eq!(free_dir_name(&dir, "m_2026-11-29"), "m_2026-11-29 (2)");
        assert_eq!(free_dir_name(&dir, "autre"), "autre");
        let _ = std::fs::remove_dir_all(dir);
    }
}
