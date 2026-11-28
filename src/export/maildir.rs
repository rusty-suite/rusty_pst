//! Maildir++ : la racine est la boîte de réception, chaque autre dossier est un
//! sous-répertoire `.Parent.Enfant` (disposition par défaut de Dovecot et Courier).
//!
//! Chaque message est écrit dans `tmp/` puis déplacé dans `cur/` (écriture atomique
//! exigée par le format) ; ses indicateurs IMAP deviennent le suffixe `:2,FRS…`.
//!
//! Windows interdit `:` dans les noms de fichiers : le séparateur y est `;`, comme le
//! fait mbsync. Pour copier l'export vers un serveur Unix, remplacer `;2,` par `:2,`.

use super::{safe_name, Flags, MessageMeta, Writer};
use std::path::{Path, PathBuf};

pub struct MaildirWriter {
    root: PathBuf,
    dir: PathBuf,
    seq: u64,
}

impl MaildirWriter {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), dir: root.to_path_buf(), seq: 0 }
    }
}

/// Répertoire Maildir++ d'un dossier. INBOX (quelle que soit la casse) est la racine ;
/// les points d'un nom sont remplacés, le point étant le séparateur de hiérarchie.
pub fn maildir_path(root: &Path, path: &[String]) -> PathBuf {
    let parts: Vec<&String> = match path.first() {
        Some(first) if first.eq_ignore_ascii_case("INBOX") => path[1..].iter().collect(),
        _ => path.iter().collect(),
    };
    if parts.is_empty() {
        return root.to_path_buf();
    }
    let name: Vec<String> = parts.iter().map(|p| safe_name(&p.replace('.', "_"), 120)).collect();
    root.join(format!(".{}", name.join(".")))
}

/// Séparateur des informations dans un nom de fichier Maildir.
pub const INFO_SEP: char = if cfg!(windows) { ';' } else { ':' };

/// Suffixe d'indicateurs Maildir, lettres dans l'ordre ASCII imposé par le format.
pub fn flag_suffix(f: &Flags) -> String {
    let mut s = format!("{INFO_SEP}2,");
    for (on, c) in [(f.draft, 'D'), (f.flagged, 'F'), (f.answered, 'R'), (f.seen, 'S'), (f.deleted, 'T')] {
        if on {
            s.push(c);
        }
    }
    s
}

impl Writer for MaildirWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.dir = maildir_path(&self.root, path);
        for sub in ["cur", "new", "tmp"] {
            std::fs::create_dir_all(self.dir.join(sub))?;
        }
        // Marqueur Dovecot / Courier d'un sous-dossier de messagerie.
        if self.dir != self.root {
            std::fs::write(self.dir.join("maildirfolder"), b"")?;
        }
        Ok(())
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        self.seq += 1;
        let time = meta.internal_date.unwrap_or_else(|| chrono::Utc::now().timestamp());
        // Nom unique : date, numéro de processus et séquence (pas de nom de machine,
        // pour ne rien révéler de l'ordinateur qui a fait l'export).
        let base = format!("{time}.P{}Q{}.rusty_pst", std::process::id(), self.seq);
        let tmp = self.dir.join("tmp").join(&base);
        std::fs::write(&tmp, raw)?;
        let dest = self.dir.join("cur").join(format!("{base}{}", flag_suffix(&meta.flags)));
        std::fs::rename(tmp, dest)
    }

    fn finish(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::{temp, MSG};

    #[test]
    fn inbox_is_root_and_children_are_dotted() {
        let root = Path::new("/m");
        assert_eq!(maildir_path(root, &["INBOX".into()]), Path::new("/m"));
        assert_eq!(maildir_path(root, &["Inbox".into(), "Clients".into()]), Path::new("/m").join(".Clients"));
        assert_eq!(maildir_path(root, &["Archives".into(), "v1.2".into()]), Path::new("/m").join(".Archives.v1_2"));
    }

    #[test]
    fn flags_follow_ascii_order() {
        let f = Flags { seen: true, answered: true, flagged: true, draft: false, deleted: false };
        assert_eq!(flag_suffix(&f), format!("{INFO_SEP}2,FRS"));
        assert_eq!(flag_suffix(&Flags::default()), format!("{INFO_SEP}2,"));
    }

    #[test]
    fn messages_land_in_cur_with_flags() {
        let root = temp("maildir");
        let mut w = MaildirWriter::new(&root);
        w.begin_folder(&["Sent".into()]).unwrap();
        let meta = MessageMeta { flags: Flags { seen: true, ..Flags::default() }, internal_date: Some(1_700_000_000) };
        w.write_message(MSG, &meta).unwrap();
        let cur = root.join(".Sent").join("cur");
        let files: Vec<_> = std::fs::read_dir(&cur).unwrap().flatten().collect();
        assert_eq!(files.len(), 1);
        let name = files[0].file_name().to_string_lossy().into_owned();
        assert!(name.starts_with("1700000000.") && name.ends_with(&format!("{INFO_SEP}2,S")), "{name}");
        assert_eq!(std::fs::read(files[0].path()).unwrap(), MSG);
        assert!(std::fs::read_dir(root.join(".Sent").join("tmp")).unwrap().next().is_none());
        assert!(root.join(".Sent").join("maildirfolder").is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}
