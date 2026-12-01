//! Formats d'export des messages : EML, MBOX, Maildir, PST (Outlook), et formats lisibles hors
//! messagerie : liste CSV (tableur), liste JSON, archive HTML (navigateur).
//!
//! Chaque format reçoit les messages bruts (RFC 5322, tels que le serveur les donne) et
//! la hiérarchie complète des dossiers : la structure de la boîte, sous-dossiers compris,
//! est toujours reproduite, ce que les exports intégrés aux clients de messagerie font mal.
//! Les messages ne sont jamais modifiés, sauf la protection des lignes « From » imposée
//! par le format MBOX.

mod eml;
mod html;
mod maildir;
mod mbox;
mod pst;
mod summary;
mod table;

pub use eml::EmlWriter;
pub use maildir::MaildirWriter;
pub use mbox::MboxWriter;
pub use pst::PstWriter;
pub use html::HtmlWriter;
pub use table::{CsvWriter, JsonWriter};

use std::path::{Path, PathBuf};

/// Formats proposés.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Format {
    /// Un fichier `.eml` par message, dossiers reproduits en répertoires.
    Eml,
    /// Un fichier `.mbox` par dossier (variante mboxrd, lue par Thunderbird, Apple Mail…).
    Mbox,
    /// Maildir++ (Dovecot, Courier, mutt…) : un répertoire par dossier.
    Maildir,
    /// Fichier PST d'Outlook (un par boîte), à ouvrir ou importer dans Outlook.
    Pst,
    /// Archive HTML consultable dans un navigateur (avec les `.eml` d'origine).
    Html,
    /// Liste des messages pour un tableur (une ligne par message).
    Csv,
    /// Liste des messages en JSON (autres programmes).
    Json,
}

impl Format {
    pub const ALL: [Format; 7] = [Format::Pst, Format::Eml, Format::Mbox, Format::Maildir, Format::Html, Format::Csv, Format::Json];

    /// Clé de langue du nom.
    pub fn key(self) -> &'static str {
        match self {
            Format::Eml => "format.eml",
            Format::Mbox => "format.mbox",
            Format::Maildir => "format.maildir",
            Format::Pst => "format.pst",
            Format::Html => "format.html",
            Format::Csv => "format.csv",
            Format::Json => "format.json",
        }
    }

    pub fn writer(self, root: &Path) -> Box<dyn Writer> {
        match self {
            Format::Eml => Box::new(EmlWriter::new(root)),
            Format::Mbox => Box::new(MboxWriter::new(root)),
            Format::Maildir => Box::new(MaildirWriter::new(root)),
            Format::Pst => Box::new(PstWriter::new(root)),
            Format::Html => Box::new(HtmlWriter::new(root)),
            Format::Csv => Box::new(CsvWriter::new(root)),
            Format::Json => Box::new(JsonWriter::new(root)),
        }
    }
}

/// Indicateurs IMAP d'un message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub seen: bool,
    pub answered: bool,
    pub flagged: bool,
    pub draft: bool,
    pub deleted: bool,
}

/// Informations d'un message utiles à l'écriture.
#[derive(Clone, Debug, Default)]
pub struct MessageMeta {
    pub flags: Flags,
    /// Date de réception (secondes Unix), pour la ligne de séparation MBOX et Maildir.
    pub internal_date: Option<i64>,
}

/// Écriture d'un export.
pub trait Writer {
    /// Ouvre un dossier ; `path` est la hiérarchie complète (ex. `["Archives", "2024"]`).
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()>;
    /// Ajoute un message brut au dossier ouvert.
    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()>;
    /// Termine l'export (vide les tampons).
    fn finish(&mut self) -> std::io::Result<()>;
}

/// Noms réservés par Windows, interdits comme nom de fichier ou de dossier.
const RESERVED: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1",
    "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Nom de fichier ou de dossier valide sur Windows, macOS et Linux.
pub fn safe_name(name: &str, max_chars: usize) -> String {
    let mut s: String = name
        .chars()
        .map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c })
        .collect();
    s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > max_chars {
        s = s.chars().take(max_chars).collect::<String>().trim_end_matches(['.', ' ']).to_string();
    }
    if s.is_empty() {
        s = "_".into();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        s.insert(0, '_');
    }
    s
}

/// Chemin d'un dossier de messagerie sous la racine, chaque niveau rendu sûr.
pub fn folder_dir(root: &Path, path: &[String]) -> PathBuf {
    path.iter().fold(root.to_path_buf(), |dir, part| dir.join(safe_name(part, 120)))
}

/// Sujet décodé d'un message (en-têtes MIME encodés compris), pour nommer les fichiers.
pub fn subject_of(raw: &[u8]) -> String {
    mailparse::parse_headers(raw)
        .ok()
        .and_then(|(headers, _)| {
            use mailparse::MailHeaderMap;
            headers.get_first_value("Subject")
        })
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusty_pst_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub const MSG: &[u8] = b"From: a@example.org\r\nTo: b@example.org\r\nSubject: =?UTF-8?Q?R=C3=A9union_/_projet?=\r\n\r\nBonjour\r\nFrom here on, quoted.\r\n>From already quoted\r\n";

    #[test]
    fn names_are_safe_everywhere() {
        assert_eq!(safe_name("Réunion / projet: v2?", 80), "Réunion _ projet_ v2_");
        assert_eq!(safe_name("CON", 80), "_CON");
        assert_eq!(safe_name("  dossier. ", 80), "dossier");
        assert_eq!(safe_name("", 80), "_");
        assert_eq!(safe_name("abcdef", 3), "abc");
    }

    #[test]
    fn subject_is_decoded() {
        assert_eq!(subject_of(MSG), "Réunion / projet");
    }

    #[test]
    fn folder_hierarchy_is_kept() {
        let root = Path::new("/out");
        let p = folder_dir(root, &["Archives".into(), "2024:Q1".into()]);
        assert_eq!(p, Path::new("/out").join("Archives").join("2024_Q1"));
    }
}
