//! Source « fichier Outlook local » : lecture d'un PST/OST sans passer par IMAP.
//!
//! Utile quand IMAP est refusé (comptes Microsoft sans mot de passe d'application) : on lit
//! directement les données qu'Outlook classique garde sur le disque et on les exporte avec
//! les mêmes écrivains (EML, MBOX, Maildir) que pour IMAP, hiérarchie des dossiers comprise.
//!
//! - `access` : Outlook en cours d'exécution, verrou, copie temporaire (l'original n'est jamais touché) ;
//! - `pst` : lecture des dossiers et des propriétés MAPI (crate `outlook-pst-ost`) ;
//! - `mime` : reconstruction du message RFC 5322 (logique pure).

pub mod access;
pub mod mime;
pub mod pst;

use crate::export::{MessageMeta, Writer};
use crate::imap::Folder;
use pst::{ItemRef, LocalFolder, LocalPst, ReadError};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Nombre de messages entre deux comptes rendus d'avancement.
const PROGRESS_STEP: u32 = 25;

#[derive(Debug)]
pub enum LocalError {
    Access(access::AccessError),
    Read(ReadError),
}

impl LocalError {
    /// Clé de langue et détail ; `None` si l'opération a simplement été annulée.
    pub fn key(&self) -> Option<(&'static str, String)> {
        match self {
            LocalError::Access(access::AccessError::Cancelled) => None,
            LocalError::Access(e) => Some(("error.copy", e.to_string())),
            LocalError::Read(e) => Some(e.key()),
        }
    }
}

impl From<ReadError> for LocalError {
    fn from(e: ReadError) -> Self {
        LocalError::Read(e)
    }
}

impl From<access::AccessError> for LocalError {
    fn from(e: access::AccessError) -> Self {
        LocalError::Access(e)
    }
}

/// Dossiers d'un fichier, au même format que ceux d'un compte IMAP : `raw` porte
/// l'identifiant de nœud, `path` la hiérarchie conservée dans l'export.
pub fn to_folders(list: &[LocalFolder]) -> Vec<Folder> {
    list.iter().map(|f| Folder { raw: f.id.to_string(), path: f.path.clone(), selectable: true }).collect()
}

/// Résultat de la lecture des dossiers d'un fichier.
pub struct Listing {
    pub folders: Vec<Folder>,
    /// Dossiers qui n'ont pas pu être ouverts.
    pub unreadable: usize,
    /// Copie temporaire créée (à réutiliser pour l'export, supprimée à sa libération).
    pub copy: Option<Arc<access::TempCopy>>,
}

/// Prépare l'accès (copie si besoin) puis liste les dossiers.
pub fn list_folders(
    source: &Path,
    want_copy: bool,
    existing: Option<Arc<access::TempCopy>>,
    cancel: &AtomicBool,
) -> Result<Listing, LocalError> {
    let opened = access::prepare(source, want_copy, existing, cancel)?;
    let file = LocalPst::open(&opened.path)?;
    let (folders, unreadable) = file.folders()?;
    log::info!("Fichier Outlook lu ({:?}) : {} dossier(s), {unreadable} illisible(s)", file.layout, folders.len());
    Ok(Listing { folders: to_folders(&folders), unreadable, copy: opened.copy })
}

/// Un élément de courrier ? Les rendez-vous, contacts, tâches, notes... ne sont pas des
/// messages RFC 5322 et sont ignorés (et comptés).
pub fn is_mail_class(class: Option<&str>) -> bool {
    let Some(class) = class.map(str::trim).filter(|c| !c.is_empty()) else { return true };
    let c = class.to_ascii_uppercase();
    ["IPM.NOTE", "IPM.SCHEDULE", "IPM.POST", "IPM.RECALL", "REPORT."].iter().any(|p| c.starts_with(p))
}

/// Source de messages : le fichier réel, ou un faux dans les tests.
pub trait MessageSource {
    fn items(&self, folder: u32) -> Result<Vec<ItemRef>, ReadError>;
    fn read(&self, id: u32) -> Result<mime::MapiMessage, ReadError>;
}

impl MessageSource for LocalPst {
    fn items(&self, folder: u32) -> Result<Vec<ItemRef>, ReadError> {
        LocalPst::items(self, folder)
    }
    fn read(&self, id: u32) -> Result<mime::MapiMessage, ReadError> {
        LocalPst::read(self, id)
    }
}

/// Ce que l'export raconte à l'interface.
#[derive(Debug, PartialEq, Eq)]
pub enum Report {
    /// Début d'un dossier et nombre de messages à écrire.
    Folder { path: Vec<String>, total: u32 },
    Progress { done: u32 },
    /// Éléments non exportés dans un dossier, avec la raison (clé de langue) et, pour une
    /// erreur de lecture, le détail de la première.
    Skipped { path: Vec<String>, key: &'static str, count: u32, detail: String },
    /// Dossier entier non exporté.
    FolderError { path: Vec<String>, key: &'static str, detail: String },
}

/// Exporte les dossiers choisis ; renvoie le nombre de messages écrits et si on a annulé.
/// L'annulation est vérifiée entre deux messages.
pub fn export(
    source: &dyn MessageSource,
    folders: &[Folder],
    writer: &mut dyn Writer,
    cancel: &AtomicBool,
    report: &mut dyn FnMut(Report),
) -> (u64, bool) {
    let mut written = 0u64;
    for folder in folders.iter().filter(|f| f.selectable) {
        if cancel.load(Ordering::Relaxed) {
            return (written, true);
        }
        let path = folder.path.clone();
        let Ok(id) = folder.raw.parse::<u32>() else { continue };
        let items = match source.items(id) {
            Ok(i) => i,
            Err(e) => {
                let (key, detail) = e.key();
                report(Report::FolderError { path, key, detail });
                continue;
            }
        };
        let (mail, other): (Vec<&ItemRef>, Vec<&ItemRef>) = items.iter().partition(|i| is_mail_class(i.class.as_deref()));
        report(Report::Folder { path: path.clone(), total: mail.len() as u32 });
        if let Err(e) = writer.begin_folder(&path) {
            report(Report::FolderError { path, key: "error.write", detail: e.to_string() });
            continue;
        }
        if !other.is_empty() {
            report(Report::Skipped { path: path.clone(), key: "skip.not_mail", count: other.len() as u32, detail: String::new() });
        }
        let (mut done, mut failed, mut first_error) = (0u32, 0u32, String::new());
        for item in mail {
            if cancel.load(Ordering::Relaxed) {
                report(Report::Progress { done });
                return (written, true);
            }
            let raw = source.read(item.id).map_err(|e| e.key().1).and_then(|m| {
                mime::build(&m).map(|raw| (raw, m)).map_err(|e| e.to_string())
            });
            match raw {
                Ok((raw, m)) => {
                    let meta = MessageMeta { flags: m.flags.clone(), internal_date: m.received };
                    match writer.write_message(&raw, &meta) {
                        Ok(()) => {
                            done += 1;
                            written += 1;
                        }
                        Err(e) => {
                            // Disque plein, droits... : inutile d'insister sur ce dossier.
                            report(Report::FolderError { path: path.clone(), key: "error.write", detail: e.to_string() });
                            break;
                        }
                    }
                }
                Err(e) => {
                    failed += 1;
                    if first_error.is_empty() {
                        first_error = e;
                    }
                }
            }
            if done % PROGRESS_STEP == 0 && done > 0 {
                report(Report::Progress { done });
            }
        }
        report(Report::Progress { done });
        if failed > 0 {
            report(Report::Skipped { path, key: "skip.unreadable", count: failed, detail: first_error });
        }
    }
    (written, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{MboxWriter, EmlWriter};
    use std::cell::RefCell;

    struct Fake {
        /// (dossier, éléments)
        items: Vec<(u32, Vec<ItemRef>)>,
        /// Identifiants dont la lecture échoue.
        broken: Vec<u32>,
        cancel_after: Option<(usize, Arc<AtomicBool>)>,
        reads: RefCell<usize>,
    }

    impl MessageSource for Fake {
        fn items(&self, folder: u32) -> Result<Vec<ItemRef>, ReadError> {
            self.items.iter().find(|(f, _)| *f == folder).map(|(_, i)| i.clone()).ok_or(ReadError::Io("absent".into()))
        }
        fn read(&self, id: u32) -> Result<mime::MapiMessage, ReadError> {
            *self.reads.borrow_mut() += 1;
            if let Some((n, flag)) = &self.cancel_after {
                if *self.reads.borrow() >= *n {
                    flag.store(true, Ordering::Relaxed);
                }
            }
            if self.broken.contains(&id) {
                return Err(ReadError::Io("bloc endommagé".into()));
            }
            Ok(mime::MapiMessage {
                subject: Some(format!("Message {id}")),
                from: Some(mime::Address { name: None, email: "a@example.org".into() }),
                text: Some("corps".into()),
                sent: Some(1_700_000_000),
                received: Some(1_700_000_100),
                ..Default::default()
            })
        }
    }

    fn item(id: u32, class: &str) -> ItemRef {
        ItemRef { id, class: Some(class.into()).filter(|c: &String| !c.is_empty()) }
    }

    fn folder(id: u32, path: &[&str]) -> Folder {
        Folder { raw: id.to_string(), path: path.iter().map(|s| s.to_string()).collect(), selectable: true }
    }

    fn temp(name: &str) -> std::path::PathBuf {
        crate::export::tests::temp(name)
    }

    #[test]
    fn mail_classes() {
        assert!(is_mail_class(None));
        assert!(is_mail_class(Some("IPM.Note")));
        assert!(is_mail_class(Some("ipm.note.smime.multipartsigned")));
        assert!(is_mail_class(Some("REPORT.IPM.Note.NDR")));
        assert!(!is_mail_class(Some("IPM.Appointment")));
        assert!(!is_mail_class(Some("IPM.Contact")));
        assert!(!is_mail_class(Some("IPM.StickyNote")));
    }

    #[test]
    fn folder_paths_are_kept_for_the_export() {
        let list = vec![LocalFolder { id: 7, path: vec!["Boîte de réception".into(), "Projets".into()], items: 3 }];
        let f = to_folders(&list);
        assert_eq!((f[0].raw.as_str(), f[0].path.len(), f[0].selectable), ("7", 2, true));
    }

    #[test]
    fn export_writes_mail_skips_the_rest_and_reports() {
        let source = Fake {
            items: vec![
                (1, vec![item(10, "IPM.Note"), item(11, "IPM.Appointment"), item(12, ""), item(13, "IPM.Note")]),
                (2, vec![item(20, "IPM.Note")]),
            ],
            broken: vec![13],
            cancel_after: None,
            reads: RefCell::new(0),
        };
        let dir = temp("local_export");
        let mut writer = MboxWriter::new(&dir);
        let mut reports = Vec::new();
        let flag = AtomicBool::new(false);
        let (n, cancelled) = export(
            &source,
            &[folder(1, &["Inbox", "Projets"]), folder(2, &["Sent"])],
            &mut writer,
            &flag,
            &mut |r| reports.push(r),
        );
        writer.finish().unwrap();
        assert_eq!((n, cancelled), (3, false));
        assert!(reports.contains(&Report::Folder { path: vec!["Inbox".into(), "Projets".into()], total: 3 }));
        assert!(reports.contains(&Report::Skipped { path: vec!["Inbox".into(), "Projets".into()], key: "skip.not_mail", count: 1, detail: String::new() }));
        assert!(reports.iter().any(|r| matches!(r, Report::Skipped { key: "skip.unreadable", count: 1, detail, .. } if detail.contains("endommagé"))));
        // La hiérarchie est reproduite sur le disque.
        assert!(dir.join("Inbox").join("Projets.mbox").exists() || dir.join("Inbox").join("Projets").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn export_can_be_cancelled_between_messages() {
        let flag = Arc::new(AtomicBool::new(false));
        let source = Fake {
            items: vec![(1, (10..20).map(|i| item(i, "IPM.Note")).collect())],
            broken: vec![],
            cancel_after: Some((3, flag.clone())),
            reads: RefCell::new(0),
        };
        let dir = temp("local_cancel");
        let mut writer = EmlWriter::new(&dir);
        let (n, cancelled) = export(&source, &[folder(1, &["Inbox"])], &mut writer, &flag, &mut |_| {});
        assert!(cancelled);
        assert_eq!(n, 3, "les messages lus avant l'annulation sont écrits, pas les suivants");
        assert_eq!(*source.reads.borrow(), 3);
        let _ = std::fs::remove_dir_all(dir);
    }
}
