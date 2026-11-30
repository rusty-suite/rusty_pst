//! Tâches de fond : lecture des dossiers d'un compte, export complet.
//!
//! L'export avance dossier par dossier ; une erreur sur un dossier est signalée et
//! l'export continue avec les suivants (une boîte partiellement exportée vaut mieux
//! que rien). L'annulation est vérifiée entre chaque lot de messages.

use crate::export::Format;
use crate::imap::{self, Folder, Server};
use crate::local::{self, access, pst::LocalPst};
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

/// Signalement d'une erreur pendant l'export : (canal, clé de langue, détail, lieu).
type Fail<'a> = dyn Fn(&Sender<Event>, &'static str, String, String) + 'a;

/// Compte POP3 : connexion vérifiée ; un seul dossier, la boîte de réception.
pub fn pop3_folders(server: &Server, password: &str) -> Result<Vec<Folder>, imap::Error> {
    crate::pop3::Session::connect(server, password)?.quit();
    Ok(vec![crate::pop3::inbox()])
}

/// D'où viennent les messages d'une boîte.
#[derive(Clone)]
pub enum Source {
    Imap {
        server: Server,
        /// Effacé de la mémoire dès que le fil de l'export se termine.
        password: Zeroizing<String>,
    },
    /// Fichier PST/OST local, lu sans IMAP.
    File { path: PathBuf, use_copy: bool, copy: Option<Arc<access::TempCopy>> },
    /// Compte POP3 (boîte de réception seule, rien n'est supprimé du serveur).
    Pop3 {
        server: Server,
        password: Zeroizing<String>,
    },
    /// Compte Microsoft lu par Microsoft Graph (nouvel Outlook, Outlook.com, Microsoft 365).
    Graph { client_id: String, token: crate::graph::Token },
}

/// Un compte à exporter.
#[derive(Clone)]
pub struct JobAccount {
    pub label: String,
    pub source: Source,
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
    /// Éléments non exportés (clé de la raison, nombre, détail éventuel, lieu) : ce n'est
    /// pas une erreur de l'export, mais l'utilisateur doit pouvoir le savoir.
    Skipped { key: &'static str, count: u32, detail: String, place: String },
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
        let (server, password) = match &acc.source {
            Source::Imap { server, password } => (server, password),
            Source::Pop3 { server, password } => {
                let cancelled = export_pop3(acc, server, password, &root, job.format, &tx, &cancel, &mut messages, &fail);
                done(&tx, messages);
                if cancelled {
                    break 'accounts;
                }
                continue;
            }
            Source::Graph { client_id, token } => {
                let cancelled = export_graph(acc, client_id, token.clone(), &root, job.format, &tx, &cancel, &mut messages, &fail);
                done(&tx, messages);
                if cancelled {
                    break 'accounts;
                }
                continue;
            }
            Source::File { path, use_copy, copy } => {
                let cancelled = export_file(acc, path, *use_copy, copy.clone(), &root, job.format, &tx, &cancel, &mut messages, &fail);
                done(&tx, messages);
                if cancelled {
                    break 'accounts;
                }
                continue;
            }
        };
        let mut session = match imap::connect(server, password) {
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

/// Exporte un compte POP3 : la boîte de réception, message par message.
/// Renvoie vrai si l'export a été annulé.
#[allow(clippy::too_many_arguments)]
fn export_pop3(
    acc: &JobAccount,
    server: &Server,
    password: &str,
    root: &std::path::Path,
    format: Format,
    tx: &Sender<Event>,
    cancel: &AtomicBool,
    messages: &mut u64,
    fail: &Fail<'_>,
) -> bool {
    let mut session = match crate::pop3::Session::connect(server, password) {
        Ok(s) => s,
        Err(e) => {
            let (key, detail) = e.key();
            fail(tx, key, detail, acc.label.clone());
            return false;
        }
    };
    let total = match session.count() {
        Ok(n) => n,
        Err(e) => {
            let (key, detail) = e.key();
            fail(tx, key, detail, acc.label.clone());
            session.quit();
            return false;
        }
    };
    let folder = crate::pop3::inbox();
    let place = format!("{} / {}", acc.label, folder.path.join(" / "));
    let _ = tx.send(Event::Folder { account: acc.label.clone(), path: folder.path.clone(), total });
    let mut writer = format.writer(root);
    let mut done = 0u32;
    if let Err(e) = writer.begin_folder(&folder.path) {
        fail(tx, "error.write", e.to_string(), place.clone());
    } else {
        for n in 1..=total {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            match session.retrieve(n) {
                Ok((raw, meta)) => {
                    if let Err(e) = writer.write_message(&raw, &meta) {
                        fail(tx, "error.write", e.to_string(), place.clone());
                        break;
                    }
                    done += 1;
                }
                Err(e) => {
                    let (key, detail) = e.key();
                    fail(tx, key, detail, place.clone());
                    break;
                }
            }
            if done.is_multiple_of(25) {
                let _ = tx.send(Event::Progress { done });
            }
        }
    }
    let _ = tx.send(Event::Progress { done });
    *messages += u64::from(done);
    if let Err(e) = writer.finish() {
        fail(tx, "error.write", e.to_string(), acc.label.clone());
    }
    session.quit();
    cancel.load(Ordering::Relaxed)
}

/// Exporte un compte Microsoft par Microsoft Graph : chaque message est récupéré dans son
/// format d'origine et écrit tel quel. Renvoie vrai si l'export a été annulé.
#[allow(clippy::too_many_arguments)]
fn export_graph(
    acc: &JobAccount,
    client_id: &str,
    token: crate::graph::Token,
    root: &std::path::Path,
    format: Format,
    tx: &Sender<Event>,
    cancel: &AtomicBool,
    messages: &mut u64,
    fail: &Fail<'_>,
) -> bool {
    let mut session = crate::graph::Session::new(client_id, token);
    let mut writer = format.writer(root);
    for folder in acc.folders.iter().filter(|f| f.selectable) {
        if cancel.load(Ordering::Relaxed) {
            return true;
        }
        let place = format!("{} / {}", acc.label, folder.path.join(" / "));
        // `raw` porte l'identifiant Graph du dossier.
        let list = match session.messages(&folder.raw) {
            Ok(l) => l,
            Err(e) => {
                let (key, detail) = e.key();
                fail(tx, key, detail, place);
                continue;
            }
        };
        let _ = tx.send(Event::Folder { account: acc.label.clone(), path: folder.path.clone(), total: list.len() as u32 });
        if let Err(e) = writer.begin_folder(&folder.path) {
            fail(tx, "error.write", e.to_string(), place);
            continue;
        }
        let mut done = 0u32;
        for (id, meta) in &list {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            match session.mime(id) {
                Ok(raw) => {
                    if let Err(e) = writer.write_message(&raw, meta) {
                        fail(tx, "error.write", e.to_string(), place.clone());
                        break;
                    }
                    done += 1;
                }
                // Un message illisible n'arrête pas le dossier : il est signalé.
                Err(e) => {
                    let (key, detail) = e.key();
                    fail(tx, key, detail, place.clone());
                }
            }
            if done.is_multiple_of(25) {
                let _ = tx.send(Event::Progress { done });
            }
        }
        let _ = tx.send(Event::Progress { done });
        *messages += u64::from(done);
    }
    if let Err(e) = writer.finish() {
        fail(tx, "error.write", e.to_string(), acc.label.clone());
    }
    cancel.load(Ordering::Relaxed)
}

/// Exporte un fichier PST/OST (copie temporaire éventuelle comprise). Renvoie vrai si
/// l'export a été annulé. Le fichier est ouvert dans ce fil : la lecture n'est pas `Send`.
#[allow(clippy::too_many_arguments)]
fn export_file(
    acc: &JobAccount,
    path: &std::path::Path,
    use_copy: bool,
    copy: Option<Arc<access::TempCopy>>,
    root: &std::path::Path,
    format: Format,
    tx: &Sender<Event>,
    cancel: &AtomicBool,
    messages: &mut u64,
    fail: &Fail<'_>,
) -> bool {
    let label = acc.label.clone();
    // Copie temporaire : supprimée à la fin de cette fonction (dernier détenteur).
    let opened = match access::prepare(path, use_copy, copy, cancel) {
        Ok(o) => o,
        Err(e) => {
            let err = local::LocalError::Access(e);
            if let Some((key, detail)) = err.key() {
                fail(tx, key, detail, label);
            }
            return cancel.load(Ordering::Relaxed);
        }
    };
    let file = match LocalPst::open(&opened.path) {
        Ok(f) => f,
        Err(e) => {
            let (key, detail) = e.key();
            fail(tx, key, detail, label);
            return false;
        }
    };
    let mut writer = format.writer(root);
    let (written, cancelled) = local::export(&file, &acc.folders, writer.as_mut(), cancel, &mut |r| {
        let place = |p: &[String]| format!("{label} / {}", p.join(" / "));
        match r {
            local::Report::Folder { path, total } => {
                let _ = tx.send(Event::Folder { account: label.clone(), path, total });
            }
            local::Report::Progress { done } => {
                let _ = tx.send(Event::Progress { done });
            }
            local::Report::Skipped { path, key, count, detail } => {
                let _ = tx.send(Event::Skipped { key, count, detail, place: place(&path) });
            }
            local::Report::FolderError { path, key, detail } => fail(tx, key, detail, place(&path)),
        }
    });
    *messages += written;
    if let Err(e) = writer.finish() {
        fail(tx, "error.write", e.to_string(), label);
    }
    cancelled
}
