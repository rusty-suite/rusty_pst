//! EML : un fichier par message (`00001 Sujet.eml`), dossiers en répertoires.

use super::{folder_dir, safe_name, subject_of, MessageMeta, Writer};
use std::path::{Path, PathBuf};

pub struct EmlWriter {
    root: PathBuf,
    dir: PathBuf,
    count: usize,
}

impl EmlWriter {
    pub fn new(root: &Path) -> Self {
        Self { root: root.to_path_buf(), dir: root.to_path_buf(), count: 0 }
    }
}

impl Writer for EmlWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.dir = folder_dir(&self.root, path);
        std::fs::create_dir_all(&self.dir)?;
        self.count = 0;
        Ok(())
    }

    fn write_message(&mut self, raw: &[u8], _meta: &MessageMeta) -> std::io::Result<()> {
        self.count += 1;
        // Numéro en tête : ordre du serveur conservé et noms toujours uniques.
        let subject = safe_name(&subject_of(raw), 80);
        let file = self.dir.join(format!("{:05} {subject}.eml", self.count));
        std::fs::write(file, raw)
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
    fn writes_one_file_per_message_unchanged() {
        let root = temp("eml");
        let mut w = EmlWriter::new(&root);
        w.begin_folder(&["INBOX".into(), "Projets".into()]).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        let dir = root.join("INBOX").join("Projets");
        let first = dir.join("00001 Réunion _ projet.eml");
        assert_eq!(std::fs::read(&first).unwrap(), MSG);
        assert!(dir.join("00002 Réunion _ projet.eml").is_file());
        let _ = std::fs::remove_dir_all(root);
    }
}
