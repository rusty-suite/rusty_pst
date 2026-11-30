//! Listes de messages : CSV (tableur : Excel, LibreOffice) et JSON (autres programmes).
//!
//! Un seul fichier pour toute la boîte (`messages.csv` / `messages.json`), une ligne ou
//! un objet par message, avec le dossier d'origine. Les messages eux-mêmes ne sont pas
//! dans ces fichiers : c'est un inventaire (date, expéditeur, destinataires, sujet, taille,
//! pièces jointes, indicateurs).

use super::summary::summarize;
use super::{MessageMeta, Writer};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

/// Séparateur CSV : le point-virgule, que les tableurs en français et en allemand ouvrent
/// directement en colonnes (la virgule y sert de séparateur décimal).
const SEP: char = ';';

fn csv_field(s: &str) -> String {
    let flat = s.replace(['\r', '\n'], " ");
    if flat.contains([SEP, '"', ',']) {
        format!("\"{}\"", flat.replace('"', "\"\""))
    } else {
        flat
    }
}

/// Ouverture paresseuse : le fichier n'est créé qu'au premier dossier.
struct Out {
    path: PathBuf,
    file: Option<BufWriter<File>>,
}

impl Out {
    fn new(path: PathBuf) -> Self {
        Out { path, file: None }
    }

    fn get(&mut self, header: &[u8]) -> std::io::Result<&mut BufWriter<File>> {
        if self.file.is_none() {
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut f = BufWriter::new(File::create(&self.path)?);
            f.write_all(header)?;
            self.file = Some(f);
        }
        Ok(self.file.as_mut().expect("fichier ouvert"))
    }
}

pub struct CsvWriter {
    out: Out,
    folder: String,
}

impl CsvWriter {
    pub fn new(root: &Path) -> Self {
        CsvWriter { out: Out::new(root.join("messages.csv")), folder: String::new() }
    }
}

/// En-tête : UTF-8 avec BOM (Excel reconnaît alors les accents), puis les colonnes.
const CSV_HEADER: &str = "\u{feff}dossier;date;expediteur;destinataires;copie;sujet;taille_octets;pieces_jointes;lu;suivi\r\n";

impl Writer for CsvWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.folder = path.join("/");
        self.out.get(CSV_HEADER.as_bytes()).map(|_| ())
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        let s = summarize(raw, meta.internal_date);
        let row = [
            csv_field(&self.folder),
            csv_field(&s.date),
            csv_field(&s.from),
            csv_field(&s.to),
            csv_field(&s.cc),
            csv_field(&s.subject),
            s.size.to_string(),
            csv_field(&s.attachment_names().join(" | ")),
            (meta.flags.seen as u8).to_string(),
            (meta.flags.flagged as u8).to_string(),
        ];
        let f = self.out.get(CSV_HEADER.as_bytes())?;
        writeln!(f, "{}\r", row.join(&SEP.to_string()))
    }

    fn finish(&mut self) -> std::io::Result<()> {
        match self.out.file.as_mut() {
            Some(f) => f.flush(),
            None => Ok(()),
        }
    }
}

pub struct JsonWriter {
    out: Out,
    folder: Vec<String>,
    first: bool,
}

impl JsonWriter {
    pub fn new(root: &Path) -> Self {
        JsonWriter { out: Out::new(root.join("messages.json")), folder: vec![], first: true }
    }
}

impl Writer for JsonWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.folder = path.to_vec();
        self.out.get(b"[\n").map(|_| ())
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        let s = summarize(raw, meta.internal_date);
        let obj = serde_json::json!({
            "folder": self.folder,
            "date": s.date,
            "from": s.from,
            "to": s.to,
            "cc": s.cc,
            "subject": s.subject,
            "size": s.size,
            "attachments": s.attachment_names(),
            "seen": meta.flags.seen,
            "flagged": meta.flags.flagged,
            "answered": meta.flags.answered,
            "draft": meta.flags.draft,
        });
        let sep = if self.first { "" } else { ",\n" };
        self.first = false;
        let f = self.out.get(b"[\n")?;
        write!(f, "{sep}  {obj}")
    }

    fn finish(&mut self) -> std::io::Result<()> {
        match self.out.file.as_mut() {
            Some(f) => {
                f.write_all(b"\n]\n")?;
                f.flush()
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::{temp, MSG};

    #[test]
    fn csv_lists_messages_with_their_folder() {
        let root = temp("csv");
        let mut w = CsvWriter::new(&root);
        w.begin_folder(&["INBOX".into(), "Projets".into()]).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.finish().unwrap();
        let text = std::fs::read_to_string(root.join("messages.csv")).unwrap();
        let mut lines = text.lines();
        assert!(lines.next().unwrap().starts_with("\u{feff}dossier;date"));
        let row = lines.next().unwrap();
        assert!(row.starts_with("INBOX/Projets;"), "{row}");
        assert_eq!(row.split(SEP).count(), 10);
        assert_eq!(csv_field("a;b \"c\""), "\"a;b \"\"c\"\"\"");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn json_is_a_valid_array() {
        let root = temp("json");
        let mut w = JsonWriter::new(&root);
        w.begin_folder(&["INBOX".into()]).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.finish().unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root.join("messages.json")).unwrap()).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 2);
        assert_eq!(v[0]["folder"][0], "INBOX");
        let _ = std::fs::remove_dir_all(root);
    }
}
