//! Tâches de fond : lecture des dossiers d'un compte, export complet.
//!
//! L'export avance dossier par dossier ; une erreur sur un dossier est signalée et
//! l'export continue avec les suivants (une boîte partiellement exportée vaut mieux
//! que rien). L'annulation est vérifiée entre chaque lot de messages.

use crate::export::Format;
use crate::imap::{self, Folder, Server};
use crate::naming;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use zeroize::Zeroizing;

/// Liste des dossiers d'un compte (test de connexion compris).
pub fn list_folders(server: &Server, password: &str) -> Result<Vec<Folder>, imap::Error> {
    let mut session = imap::connect(server, password)?;
    let folders = session.folders();
    session.logout();
    folders
}

/// Un compte à exporter.
#[derive(Clone)]
pub struct JobAccount {
    pub label: String,
    pub server: Server,
    /// Effacé de la mémoire dès que le fil de l'export se termine.
    pub password: Zeroizing<String>,
    /// Nom du dossier de cette boîte sous la destination (déjà rendu sûr et unique).
    pub dir_name: String,
    pub folders: Vec<Folder>,
}

pub struct Job {
    pub accounts: Vec<JobAccount>,
    pub format: Format,
    pub dest: PathBuf,
}

/// Avancement envoyé à l'interface.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Début d'un dossier : compte, hiérarchie, nombre de messages.
    Folder { account: String, path: Vec<String>, total: u32 },
    /// Messages écrits dans le dossier en cours.
    Progress { done: u32 },
    /// Erreur sur un compte ou un dossier (clé de langue, détail, lieu).
    Error { key: &'static str, detail: String, place: String },
    /// Boîte terminée : messages écrits et erreurs de cette boîte seulement.
    AccountDone { label: String, messages: u64, errors: usize },
    /// Fin (annulée ou non) : messages écrits, erreurs, dossier de sortie.
    Finished { messages: u64, errors: usize, cancelled: bool, dest: PathBuf },
}

pub fn run(job: Job, tx: Sender<Event>, cancel: Arc<AtomicBool>) {
    let mut messages = 0u64;
    // Cell : le compteur est lu entre deux boîtes alors que `fail` le modifie.
    let errors = Cell::new(0usize);
    let fail = |tx: &Sender<Event>, key, detail: String, place: String| {
        errors.set(errors.get() + 1);
        log::warn!("Export : {key} {detail} ({place})");
        let _ = tx.send(Event::Error { key, detail, place });
    };

    'accounts: for acc in &job.accounts {
        let (messages_before, errors_before) = (messages, errors.get());
        let done = |tx: &Sender<Event>, messages: u64| {
            let _ = tx.send(Event::AccountDone { label: acc.label.clone(), messages: messages - messages_before, errors: errors.get() - errors_before });
        };
        // Une sauvegarde du même jour n'est jamais écrasée : le dossier est suffixé si besoin.
        let root = job.dest.join(naming::free_dir_name(&job.dest, &acc.dir_name));
        let mut session = match imap::connect(&acc.server, &acc.password) {
            Ok(s) => s,
            Err(e) => {
                let (key, detail) = e.key();
                fail(&tx, key, detail, acc.label.clone());
                done(&tx, messages);
                continue;
            }
        };
        let mut writer = job.format.writer(&root);
        for folder in acc.folders.iter().filter(|f| f.selectable) {
            if cancel.load(Ordering::Relaxed) {
                session.logout();
                done(&tx, messages);
                break 'accounts;
            }
            let place = format!("{} / {}", acc.label, folder.path.join(" / "));
            let total = match session.examine(folder) {
                Ok(n) => n,
                Err(e) => {
                    let (key, detail) = e.key();
                    fail(&tx, key, detail, place);
                    continue;
                }
            };
            let _ = tx.send(Event::Folder { account: acc.label.clone(), path: folder.path.clone(), total });
            if let Err(e) = writer.begin_folder(&folder.path) {
                fail(&tx, "error.write", e.to_string(), place);
                continue;
            }
            let mut done = 0u32;
            let mut from = 1u32;
            while from <= total {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let to = (from + imap::BATCH - 1).min(total);
                let mut write_error = None;
                let fetched = session.fetch_range(from, to, |raw, meta| {
                    if write_error.is_none() {
                        match writer.write_message(raw, meta) {
                            Ok(()) => done += 1,
                            Err(e) => write_error = Some(e.to_string()),
                        }
                    }
                });
                if let Err(e) = fetched {
                    let (key, detail) = e.key();
                    fail(&tx, key, detail, place.clone());
                    break;
                }
                if let Some(e) = write_error {
                    fail(&tx, "error.write", e, place.clone());
                    break;
                }
                let _ = tx.send(Event::Progress { done });
                from = to + 1;
            }
            messages += u64::from(done);
        }
        if let Err(e) = writer.finish() {
            fail(&tx, "error.write", e.to_string(), acc.label.clone());
        }
        session.logout();
        done(&tx, messages);
    }
    let errors = errors.get();
    let _ = tx.send(Event::Finished { messages, errors, cancelled: cancel.load(Ordering::Relaxed), dest: job.dest });
}
