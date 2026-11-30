//! Détection des données locales d'Outlook classique (fichiers OST et PST).
//!
//! Lecture seule et sans effet de bord : on liste les fichiers (taille, date) et les
//! adresses des profils Outlook, rien n'est ouvert ni copié ici. Le contenu d'un OST/PST
//! est lu par le module `local` (propriétés MAPI converties en messages) ; un OST n'est
//! qu'un cache de la boîte du serveur, la sauvegarde par IMAP (voir `imap.rs`) reste la
//! plus complète. Ce module sert à repérer les boîtes et les fichiers à sauvegarder.
//!
//! Tout le parsing (adresse dans un nom de fichier, sortie de `reg query`) est en
//! fonctions pures pour pouvoir être testé sans Outlook ni Windows.

use std::path::{Path, PathBuf};

/// Clés de profils Outlook lues (Office 2016, 2019, 2021 et Microsoft 365 = 16.0).
#[cfg(windows)]
const PROFILE_KEYS: [&str; 2] = ["16.0", "15.0"];
/// Valeurs de registre qui contiennent une adresse de messagerie.
const ADDRESS_VALUES: [&str; 3] = ["Email", "Account Name", "SMTP Email Address"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Cache d'un compte Exchange, Microsoft 365 ou IMAP.
    Ost,
    /// Archive ou compte POP.
    Pst,
}

/// Un fichier de données Outlook trouvé sur le disque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalSource {
    pub path: PathBuf,
    pub kind: Kind,
    /// Adresse déduite du nom de fichier (Outlook nomme les OST d'après l'adresse).
    pub address: Option<String>,
    pub size: u64,
    /// Dernière modification, en secondes Unix.
    pub modified: Option<i64>,
}

/// Une adresse lue dans un profil Outlook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileAccount {
    pub profile: String,
    pub address: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Detection {
    pub files: Vec<LocalSource>,
    pub profiles: Vec<ProfileAccount>,
    /// Programmes de messagerie trouvés et leurs profils (voir `mail_apps`).
    pub apps: Vec<crate::mail_apps::AppAccounts>,
}

impl Detection {
    /// Adresses distinctes (fichiers puis profils), sans tenir compte de la casse.
    pub fn addresses(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let apps = self.apps.iter().flat_map(|a| a.profiles.iter().flat_map(|p| p.addresses.clone()));
        let all = self.files.iter().filter_map(|f| f.address.clone()).chain(self.profiles.iter().map(|p| p.address.clone())).chain(apps);
        for a in all {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&a)) {
                out.push(a);
            }
        }
        out
    }

    /// Vrai si Outlook classique conserve des données locales (donc un rappel de
    /// synchronisation a du sens). Le nouvel Outlook n'a aucun OST.
    pub fn has_local_data(&self) -> bool {
        !self.files.is_empty()
    }
}

/// Type d'un fichier d'après son extension (insensible à la casse).
pub fn kind_of(path: &Path) -> Option<Kind> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "ost" => Some(Kind::Ost),
        "pst" => Some(Kind::Pst),
        _ => None,
    }
}

/// Adresse contenue dans un nom de fichier : `nom@exemple.org.ost`,
/// `nom@exemple.org - Archive.pst`... `None` pour `Outlook.pst`, `archive.pst`.
pub fn address_from_file_name(file_name: &str) -> Option<String> {
    let stem = Path::new(file_name).file_stem()?.to_str()?;
    stem.split(|c: char| c.is_whitespace() || "()[]<>,;".contains(c)).find_map(|word| {
        let w = word.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
        looks_like_address(w).then(|| w.to_string())
    })
}

pub fn looks_like_address(s: &str) -> bool {
    let mut parts = s.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else { return false };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && s.chars().all(|c| c.is_alphanumeric() || "@.-_+".contains(c))
}

/// Répertoires où Outlook classique range ses fichiers, d'après les variables
/// d'environnement fournies (injectées pour les tests). Plusieurs emplacements pour
/// « Documents » : le dossier du profil et les synchronisations OneDrive.
pub fn candidate_dirs(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(local) = env("LOCALAPPDATA") {
        dirs.push(Path::new(&local).join("Microsoft").join("Outlook"));
    }
    for var in ["USERPROFILE", "OneDrive", "OneDriveConsumer", "OneDriveCommercial"] {
        if let Some(base) = env(var) {
            dirs.push(Path::new(&base).join("Documents").join("Outlook Files"));
            // Windows en français : le dossier peut porter le nom traduit.
            dirs.push(Path::new(&base).join("Documents").join("Fichiers Outlook"));
        }
    }
    let mut unique: Vec<PathBuf> = Vec::new();
    for d in dirs {
        if !unique.contains(&d) {
            unique.push(d);
        }
    }
    unique
}

/// Liste les OST/PST directement présents dans ces répertoires (ceux qui n'existent pas
/// sont ignorés). Triés par date de modification décroissante.
pub fn scan_dirs(dirs: &[PathBuf]) -> Vec<LocalSource> {
    let mut files = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(kind) = kind_of(&path) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.is_file() {
                continue;
            }
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            let address = path.file_name().and_then(|n| n.to_str()).and_then(address_from_file_name);
            files.push(LocalSource { path, kind, address, size: meta.len(), modified });
        }
    }
    files.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
    files
}

/// Extrait les adresses d'une sortie de `reg query <clé> /s`. Les valeurs sont soit en
/// texte (`REG_SZ`), soit en binaire UTF-16 (`REG_BINARY`), selon la version d'Office.
pub fn parse_reg_profiles(output: &str) -> Vec<ProfileAccount> {
    let mut out: Vec<ProfileAccount> = Vec::new();
    let mut profile = String::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !line.starts_with(char::is_whitespace) {
            // Ligne de clé : le nom du profil suit « \Profiles\ ».
            profile = trimmed
                .split_once("\\Profiles\\")
                .map(|(_, rest)| rest.split('\\').next().unwrap_or("").to_string())
                .unwrap_or_default();
            continue;
        }
        let Some(pos) = trimmed.find("    REG_") else { continue };
        let name = trimmed[..pos].trim();
        if !ADDRESS_VALUES.iter().any(|v| v.eq_ignore_ascii_case(name)) {
            continue;
        }
        let rest = trimmed[pos..].trim_start();
        let (kind, data) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let value = match kind {
            "REG_SZ" | "REG_EXPAND_SZ" => data.trim().to_string(),
            "REG_BINARY" => utf16_from_hex(data.trim()),
            _ => continue,
        };
        let value = value.trim_matches('\0').trim().to_string();
        if looks_like_address(&value) && !out.iter().any(|p| p.address.eq_ignore_ascii_case(&value)) {
            out.push(ProfileAccount { profile: profile.clone(), address: value });
        }
    }
    out
}

/// Texte UTF-16 petit-boutiste écrit en hexadécimal (« 7500... »).
fn utf16_from_hex(hex: &str) -> String {
    let bytes: Vec<u8> =
        (0..hex.len() / 2).filter_map(|i| hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok())).collect();
    let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect();
    String::from_utf16_lossy(&units)
}

/// Taille lisible, en unités neutres (Ko/Mo/Go se traduisent mal d'une langue à l'autre).
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[0])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Détection complète sur cette machine. Hors Windows : rien (Outlook classique n'y existe pas).
pub fn detect() -> Detection {
    #[cfg(windows)]
    {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let files = scan_dirs(&candidate_dirs(&env));
        let mut profiles: Vec<ProfileAccount> = Vec::new();
        for version in PROFILE_KEYS {
            for p in read_profiles(version) {
                if !profiles.iter().any(|o| o.address.eq_ignore_ascii_case(&p.address)) {
                    profiles.push(p);
                }
            }
        }
        Detection { files, profiles, apps: vec![] }
    }
    #[cfg(not(windows))]
    {
        Detection::default()
    }
}

/// Interroge le registre en lecture seule (`reg query`), sans fenêtre de console.
#[cfg(windows)]
fn read_profiles(version: &str) -> Vec<ProfileAccount> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let key = format!("HKCU\\Software\\Microsoft\\Office\\{version}\\Outlook\\Profiles");
    std::process::Command::new("reg")
        .args(["query", &key, "/s"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_reg_profiles(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusty_pst_src_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn address_is_read_from_file_names() {
        assert_eq!(address_from_file_name("marie.dupont@example.org.ost").as_deref(), Some("marie.dupont@example.org"));
        assert_eq!(address_from_file_name("marie@example.org - Archive.pst").as_deref(), Some("marie@example.org"));
        assert_eq!(address_from_file_name("Marie@Example.ORG.OST").as_deref(), Some("Marie@Example.ORG"));
        assert_eq!(address_from_file_name("Outlook.pst"), None);
        assert_eq!(address_from_file_name("archives 2019.pst"), None);
        assert_eq!(address_from_file_name("a@b.pst"), None, "un domaine sans point n'est pas une adresse");
    }

    #[test]
    fn kind_follows_extension() {
        assert_eq!(kind_of(Path::new("x.OST")), Some(Kind::Ost));
        assert_eq!(kind_of(Path::new("x.pst")), Some(Kind::Pst));
        assert_eq!(kind_of(Path::new("x.nst")), None);
        assert_eq!(kind_of(Path::new("noext")), None);
    }

    #[test]
    fn candidate_dirs_follow_the_environment() {
        let env = |k: &str| match k {
            "LOCALAPPDATA" => Some("C:/Users/u/AppData/Local".to_string()),
            "USERPROFILE" | "OneDrive" => Some("C:/Users/u".to_string()),
            _ => None,
        };
        let dirs = candidate_dirs(&env);
        assert!(dirs.contains(&Path::new("C:/Users/u/AppData/Local").join("Microsoft").join("Outlook")));
        assert!(dirs.contains(&Path::new("C:/Users/u").join("Documents").join("Outlook Files")));
        // USERPROFILE et OneDrive identiques : pas de doublon.
        assert_eq!(dirs.iter().filter(|d| d.ends_with("Outlook Files")).count(), 1);
        assert!(candidate_dirs(&|_| None).is_empty());
    }

    #[test]
    fn scan_lists_only_outlook_files_with_details() {
        let root = temp("scan");
        let outlook = root.join("Outlook");
        std::fs::create_dir_all(&outlook).unwrap();
        std::fs::write(outlook.join("marie@example.org.ost"), vec![0u8; 2048]).unwrap();
        std::fs::write(outlook.join("Archive.pst"), b"x").unwrap();
        std::fs::write(outlook.join("notes.txt"), b"x").unwrap();
        std::fs::create_dir_all(outlook.join("dossier.pst")).unwrap(); // un dossier n'est pas un fichier
        let found = scan_dirs(&[outlook.clone(), root.join("absent")]);
        assert_eq!(found.len(), 2);
        let ost = found.iter().find(|f| f.kind == Kind::Ost).unwrap();
        assert_eq!(ost.address.as_deref(), Some("marie@example.org"));
        assert_eq!(ost.size, 2048);
        assert!(ost.modified.is_some());
        assert_eq!(found.iter().find(|f| f.kind == Kind::Pst).unwrap().address, None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn registry_output_is_parsed() {
        // « Email » en REG_BINARY : "marie@example.org" en UTF-16 petit-boutiste.
        let hex: String = "marie@example.org\0".encode_utf16().flat_map(|u| u.to_le_bytes()).map(|b| format!("{b:02X}")).collect();
        let output = format!(
            "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Office\\16.0\\Outlook\\Profiles\\Outlook\\9375CFF0413111d3B88A00104B2A6676\\00000002\r\n    Account Name    REG_SZ    paul@example.net\r\n    Display Name    REG_SZ    Paul\r\n    Email    REG_BINARY    {hex}\r\n\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Office\\16.0\\Outlook\\Profiles\\Outlook\\00000003\r\n    Account Name    REG_SZ    PAUL@example.net\r\n    Identity Eid    REG_BINARY    00112233\r\n"
        );
        let accounts = parse_reg_profiles(&output);
        assert_eq!(
            accounts,
            vec![
                ProfileAccount { profile: "Outlook".into(), address: "paul@example.net".into() },
                ProfileAccount { profile: "Outlook".into(), address: "marie@example.org".into() },
            ]
        );
        assert!(parse_reg_profiles("").is_empty());
    }

    #[test]
    fn detection_merges_addresses_without_duplicates() {
        let d = Detection {
            files: vec![LocalSource {
                path: "a.ost".into(),
                kind: Kind::Ost,
                address: Some("Marie@example.org".into()),
                size: 1,
                modified: None,
            }],
            profiles: vec![
                ProfileAccount { profile: "p".into(), address: "marie@example.org".into() },
                ProfileAccount { profile: "p".into(), address: "paul@example.net".into() },
            ],
            apps: vec![],
        };
        assert_eq!(d.addresses(), vec!["Marie@example.org".to_string(), "paul@example.net".to_string()]);
        assert!(d.has_local_data());
        assert!(!Detection::default().has_local_data());
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3.0 GB");
    }
}
