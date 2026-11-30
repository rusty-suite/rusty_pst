//! Programmes de messagerie présents sur cet ordinateur et leurs profils : Outlook classique
//! (profils du registre, fichiers OST/PST), nouvel Outlook et Thunderbird.
//!
//! Lecture seule : on repère les programmes et les adresses de leurs comptes pour proposer
//! de les ajouter comme comptes IMAP. Les lectures de fichiers sont limitées aux petits
//! fichiers de configuration ; aucun message n'est lu ici.
//!
//! Les analyses (profiles.ini, prefs.js, adresses dans un texte) sont des fonctions pures,
//! testées sans les programmes installés.

use crate::sources::{self, Detection};
use std::path::{Path, PathBuf};

/// Taille maximale d'un fichier de configuration lu (les gros fichiers sont des données).
const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MailApp {
    OutlookClassic,
    NewOutlook,
    Thunderbird,
}

impl MailApp {
    /// Clé de langue du nom du programme.
    pub fn key(self) -> &'static str {
        match self {
            MailApp::OutlookClassic => "sources.app_outlook",
            MailApp::NewOutlook => "sources.app_new_outlook",
            MailApp::Thunderbird => "sources.app_thunderbird",
        }
    }
}

/// Un profil d'un programme et les adresses de ses comptes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppProfile {
    pub name: String,
    pub addresses: Vec<String>,
}

/// Un programme de messagerie trouvé.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppAccounts {
    pub app: MailApp,
    pub profiles: Vec<AppProfile>,
}

impl AppAccounts {
    pub fn address_count(&self) -> usize {
        self.profiles.iter().map(|p| p.addresses.len()).sum()
    }
}

/// Ajoute une adresse sans doublon (insensible à la casse).
fn push_unique(v: &mut Vec<String>, a: String) {
    if !v.iter().any(|o| o.eq_ignore_ascii_case(&a)) {
        v.push(a);
    }
}

/// Adresses de messagerie présentes dans un texte (configuration JSON, préférences…).
pub fn addresses_in_text(text: &str) -> Vec<String> {
    let mut out = vec![];
    for token in text.split(|c: char| !(c.is_alphanumeric() || "@.-_+".contains(c))) {
        let t = token.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
        if sources::looks_like_address(t) {
            push_unique(&mut out, t.to_string());
        }
    }
    out
}

/// Profils d'un `profiles.ini` de Thunderbird : (nom, chemin, chemin relatif ?).
pub fn parse_profiles_ini(text: &str) -> Vec<(String, String, bool)> {
    let mut out = vec![];
    let (mut name, mut path, mut relative, mut in_profile) = (String::new(), String::new(), true, false);
    let mut flush = |name: &mut String, path: &mut String, relative: bool, in_profile: bool| {
        if in_profile && !path.is_empty() {
            out.push((std::mem::take(name), std::mem::take(path), relative));
        }
        name.clear();
        path.clear();
    };
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            flush(&mut name, &mut path, relative, in_profile);
            in_profile = line.to_ascii_lowercase().starts_with("[profile");
            relative = true;
        } else if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "Name" => name = v.trim().to_string(),
                "Path" => path = v.trim().to_string(),
                "IsRelative" => relative = v.trim() != "0",
                _ => {}
            }
        }
    }
    flush(&mut name, &mut path, relative, in_profile);
    out
}

/// Adresses des identités d'un `prefs.js` de Thunderbird (`mail.identity.*.useremail`).
pub fn parse_prefs_addresses(text: &str) -> Vec<String> {
    let mut out = vec![];
    for line in text.lines() {
        if !line.contains("mail.identity.") || !line.contains(".useremail") {
            continue;
        }
        // user_pref("mail.identity.id1.useremail", "marie@example.org");
        if let Some(value) = line.rsplit(',').next() {
            let v = value.trim().trim_end_matches(';').trim_end_matches(')').trim().trim_matches('"');
            if sources::looks_like_address(v) {
                push_unique(&mut out, v.to_string());
            }
        }
    }
    out
}

fn read_small(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read(path).ok().map(|b| String::from_utf8_lossy(&b).to_string())
}

/// Thunderbird : profils de `profiles.ini` et adresses de chaque `prefs.js`.
pub fn thunderbird(base: &Path) -> Option<AppAccounts> {
    let ini = read_small(&base.join("profiles.ini"))?;
    let profiles = parse_profiles_ini(&ini)
        .into_iter()
        .map(|(name, path, relative)| {
            let dir = if relative { base.join(&path) } else { PathBuf::from(&path) };
            let addresses = read_small(&dir.join("prefs.js")).map(|t| parse_prefs_addresses(&t)).unwrap_or_default();
            let name = if name.is_empty() { path } else { name };
            AppProfile { name, addresses }
        })
        .collect();
    Some(AppAccounts { app: MailApp::Thunderbird, profiles })
}

/// Nouvel Outlook : dossier `Olk` présent ; adresses lues dans ses petits fichiers de
/// configuration JSON (le format n'est pas documenté, d'où une simple recherche d'adresses).
pub fn new_outlook(olk: &Path) -> Option<AppAccounts> {
    if !olk.is_dir() {
        return None;
    }
    let mut addresses = vec![];
    let mut files: Vec<PathBuf> = std::fs::read_dir(olk).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("json")).unwrap_or(false)).collect();
    files.sort();
    for f in files {
        for a in read_small(&f).map(|t| addresses_in_text(&t)).unwrap_or_default() {
            push_unique(&mut addresses, a);
        }
    }
    Some(AppAccounts { app: MailApp::NewOutlook, profiles: vec![AppProfile { name: String::new(), addresses }] })
}

/// Outlook classique : un profil par profil du registre ; les adresses des fichiers OST/PST
/// sans profil connu sont regroupées à part.
pub fn outlook_classic(det: &Detection, files_label: &str) -> Option<AppAccounts> {
    if det.files.is_empty() && det.profiles.is_empty() {
        return None;
    }
    let mut profiles: Vec<AppProfile> = vec![];
    for p in &det.profiles {
        match profiles.iter_mut().find(|x| x.name == p.profile) {
            Some(x) => push_unique(&mut x.addresses, p.address.clone()),
            None => profiles.push(AppProfile { name: p.profile.clone(), addresses: vec![p.address.clone()] }),
        }
    }
    let known: Vec<String> = profiles.iter().flat_map(|p| p.addresses.clone()).collect();
    let mut loose = vec![];
    for a in det.files.iter().filter_map(|f| f.address.clone()) {
        if !known.iter().any(|k| k.eq_ignore_ascii_case(&a)) {
            push_unique(&mut loose, a);
        }
    }
    if !loose.is_empty() {
        profiles.push(AppProfile { name: files_label.to_string(), addresses: loose });
    }
    Some(AppAccounts { app: MailApp::OutlookClassic, profiles })
}

/// Tous les programmes trouvés sur cette machine. `det` = détection d'Outlook classique.
pub fn detect(det: &Detection, files_label: &str) -> Vec<AppAccounts> {
    let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let mut apps = vec![];
    apps.extend(outlook_classic(det, files_label));
    if let Some(local) = env("LOCALAPPDATA") {
        apps.extend(new_outlook(&Path::new(&local).join("Microsoft").join("Olk")));
    }
    // Thunderbird : %APPDATA%\Thunderbird sous Windows, ~/.thunderbird sous Linux.
    let tb = env("APPDATA").map(|a| Path::new(&a).join("Thunderbird")).or_else(|| env("HOME").map(|h| Path::new(&h).join(".thunderbird")));
    if let Some(tb) = tb {
        apps.extend(thunderbird(&tb));
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dossier temporaire propre à un test (supprimé avant usage).
    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusty_pst_apps_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn addresses_are_found_in_json() {
        let t = r#"{"accounts":[{"email":"marie@example.org","name":"Marie"},{"upn":"MARIE@example.org"},{"x":"a@b"}],"v":"1.2.3"}"#;
        assert_eq!(addresses_in_text(t), vec!["marie@example.org".to_string()]);
    }

    #[test]
    fn thunderbird_profiles_and_identities() {
        let ini = "[General]\nStartWithLastProfile=1\n\n[Profile0]\nName=default-release\nIsRelative=1\nPath=Profiles/abcd.default-release\n\n[Profile1]\nName=travail\nIsRelative=0\nPath=D:\\Mail\\travail\n[Install123]\nDefault=x\n";
        let p = parse_profiles_ini(ini);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], ("default-release".into(), "Profiles/abcd.default-release".into(), true));
        assert!(!p[1].2);
        let prefs = "user_pref(\"mail.identity.id1.useremail\", \"marie@example.org\");\nuser_pref(\"mail.identity.id2.useremail\", \"Marie@Example.org\");\nuser_pref(\"mail.server.server1.hostname\", \"imap.example.org\");\nuser_pref(\"mail.identity.id3.useremail\", \"paul@example.net\");\n";
        assert_eq!(parse_prefs_addresses(prefs), vec!["marie@example.org".to_string(), "paul@example.net".to_string()]);
    }

    #[test]
    fn thunderbird_folder_is_read() {
        let d = temp("tb");
        std::fs::create_dir_all(d.join("Profiles/p1")).unwrap();
        std::fs::write(d.join("profiles.ini"), "[Profile0]\nName=perso\nIsRelative=1\nPath=Profiles/p1\n").unwrap();
        std::fs::write(d.join("Profiles/p1/prefs.js"), "user_pref(\"mail.identity.id1.useremail\", \"a@example.org\");\n").unwrap();
        let tb = thunderbird(&d).unwrap();
        assert_eq!(tb.profiles, vec![AppProfile { name: "perso".into(), addresses: vec!["a@example.org".into()] }]);
        assert!(thunderbird(&d.join("absent")).is_none());
    }

    #[test]
    fn new_outlook_reads_its_json_files() {
        let d = temp("olk");
        std::fs::write(d.join("UserSettings.json"), r#"{"Identities":{"x":{"EmailAddress":"b@example.com"}}}"#).unwrap();
        std::fs::write(d.join("cache.bin"), "c@example.com").unwrap();
        let no = new_outlook(&d).unwrap();
        assert_eq!(no.profiles[0].addresses, vec!["b@example.com".to_string()]);
        assert!(new_outlook(&d.join("absent")).is_none());
    }

    #[test]
    fn outlook_classic_groups_by_profile() {
        let det = Detection {
            files: vec![sources::LocalSource { path: "x@example.org.ost".into(), kind: sources::Kind::Ost, address: Some("x@example.org".into()), size: 1, modified: None }],
            profiles: vec![sources::ProfileAccount { profile: "Outlook".into(), address: "m@example.org".into() }, sources::ProfileAccount { profile: "Outlook".into(), address: "n@example.org".into() }],
            apps: vec![],
        };
        let app = outlook_classic(&det, "Fichiers").unwrap();
        assert_eq!(app.profiles.len(), 2);
        assert_eq!(app.profiles[0].addresses.len(), 2);
        assert_eq!(app.profiles[1].name, "Fichiers");
        assert_eq!(app.address_count(), 3);
        assert!(outlook_classic(&Detection::default(), "F").is_none());
    }
}
