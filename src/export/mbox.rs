//! MBOX (variante mboxrd) : un fichier `.mbox` par dossier.
//!
//! - Séparateur `From MAILER-DAEMON <date asctime>` avant chaque message.
//! - mboxrd : toute ligne `From ` précédée de zéro ou plusieurs `>` reçoit un `>` de
//!   plus ; la transformation est réversible, le message d'origine est récupérable.
//! - Fins de ligne LF (convention Unix du format, comprise par tous les lecteurs).
//!
//! Un dossier `A/B` devient `A/B.mbox`, ses sous-dossiers vont dans `A/B/` : c'est la
//! disposition attendue par Thunderbird (dossier `.sbd`) une fois renommée, et lisible
//! telle quelle par les autres clients.

use super::{folder_dir, MessageMeta, Writer};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

pub struct MboxWriter {
    root: PathBuf,
    out: Option<BufWriter<std::fs::File>>,
}

impl MboxWriter {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), out: None }
    }
}

/// Date au format asctime (`Mon Jan  2 15:04:05 2006`), en UTC.
fn asctime(secs: i64) -> String {
    chrono::DateTime::from_timestamp(secs, 0)
        .unwrap_or_default()
        .format("%a %b %e %H:%M:%S %Y")
        .to_string()
}

/// Corps mboxrd d'un message : LF, lignes « From » protégées, ligne vide finale.
pub fn mboxrd_body(raw: &[u8]) -> Vec<u8> {
    let text = raw.split(|b| *b == b'\n');
    let mut out = Vec::with_capacity(raw.len() + 64);
    let mut lines: Vec<&[u8]> = text.collect();
    // `split` donne une dernière ligne vide si le message finit par un saut de ligne.
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    for line in lines {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let quotes = line.iter().take_while(|b| **b == b'>').count();
        if line[quotes..].starts_with(b"From ") {
            out.push(b'>');
        }
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    out.push(b'\n');
    out
}

impl Writer for MboxWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.finish()?;
        let dir = folder_dir(&self.root, path);
        let file = dir.with_extension(match dir.extension() {
            // Un nom comme « v1.2 » garde son point : on ajoute l'extension au lieu de la remplacer.
            Some(ext) => format!("{}.mbox", ext.to_string_lossy()),
            None => "mbox".into(),
        });
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        self.out = Some(BufWriter::new(std::fs::File::create(file)?));
        Ok(())
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        let out = self.out.as_mut().ok_or_else(|| std::io::Error::other("aucun dossier ouvert"))?;
        let date = asctime(meta.internal_date.unwrap_or(0));
        writeln!(out, "From MAILER-DAEMON {date}")?;
        out.write_all(&mboxrd_body(raw))
    }

    fn finish(&mut self) -> std::io::Result<()> {
        if let Some(mut out) = self.out.take() {
            out.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::{temp, MSG};

    #[test]
    fn from_lines_are_quoted_reversibly() {
        let body = String::from_utf8(mboxrd_body(MSG)).unwrap();
        assert!(body.contains("\n>From here on, quoted.\n"));
        assert!(body.contains("\n>>From already quoted\n"));
        assert!(!body.contains('\r'));
        assert!(body.ends_with("\n\n"));
    }

    #[test]
    fn one_file_per_folder_with_separators() {
        let root = temp("mbox");
        let mut w = MboxWriter::new(&root);
        w.begin_folder(&["Archives".into(), "v1.2".into()]).unwrap();
        let meta = MessageMeta { internal_date: Some(1_700_000_000), ..MessageMeta::default() };
        w.write_message(MSG, &meta).unwrap();
        w.write_message(MSG, &meta).unwrap();
        w.finish().unwrap();
        let text = std::fs::read_to_string(root.join("Archives").join("v1.2.mbox")).unwrap();
        assert_eq!(text.matches("From MAILER-DAEMON Tue Nov 14 22:13:20 2023\n").count(), 2);
        let _ = std::fs::remove_dir_all(root);
    }
}
