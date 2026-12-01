//! État de Rusty PST, tâches de fond et châssis de la charte.

use crate::export::Format;
use crate::imap::{Folder, Server};
use crate::job::{self, Event, Job, JobAccount, Source};
use crate::local::{self, access::TempCopy, LocalError};
use crate::lang::{self, Lang};
use crate::naming;
use crate::sources::{self, Detection};
use crate::wizard::{self, Step};
use rusty_core::settings::CommonSettings;
use rusty_core::update::{self, Release, UpdateStatus};
use rusty_ui::rusty_logo::{Logo, LogoAnim};
use crate::ui::new_op_logo;
use rusty_ui::{self as ui_kit, Tone};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use zeroize::{Zeroize, Zeroizing};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const APP_ID: &str = "rusty_pst";
pub const APP_NAME: &str = "Rusty PST";
pub const LICENSE: &str = env!("CARGO_PKG_LICENSE");
pub const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
pub const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");

pub fn user_agent() -> String {
    format!("{APP_ID}/{VERSION}")
}

/// Compte enregistré : jamais de mot de passe (redemandé à chaque session).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SavedAccount {
    pub label: String,
    pub server: Server,
    /// Compte Microsoft lu par Microsoft Graph (connexion Microsoft, pas d'IMAP).
    #[serde(default)]
    pub microsoft: bool,
    /// Compte POP3 (boîte de réception seule) au lieu d'IMAP.
    #[serde(default)]
    pub pop3: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub common: CommonSettings,
    #[serde(default)]
    pub accounts: Vec<SavedAccount>,
    #[serde(default = "default_format")]
    pub format: Format,
    #[serde(default)]
    pub destination: String,
    /// Identifiant de l'application enregistrée chez Microsoft (public, ce n'est pas un secret).
    #[serde(default)]
    pub ms_client_id: String,
}

/// PST par défaut : le but du programme est une sauvegarde qu'Outlook ouvre directement.
fn default_format() -> Format {
    Format::Pst
}

impl Default for Settings {
    fn default() -> Self {
        Self { common: CommonSettings::default(), accounts: vec![], format: default_format(), destination: String::new(), ms_client_id: String::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Accounts,
    Export,
}

pub const SECTIONS: [(Section, &str, &str); 2] = [
    (Section::Accounts, "nav.accounts", ui_kit::icons::DNS),
    (Section::Export, "nav.export", ui_kit::icons::DOWNLOAD),
];

/// Fichier Outlook local (PST/OST) utilisé comme source à la place d'IMAP. Propre à la
/// session : jamais enregistré dans les réglages.
pub struct LocalFile {
    pub path: PathBuf,
    /// Lire une copie temporaire plutôt que l'original (par défaut oui : Outlook réécrit
    /// son fichier en continu et le verrouille).
    pub use_copy: bool,
    /// Copie déjà faite pendant la lecture des dossiers, réutilisée par l'export.
    pub copy: Option<Arc<TempCopy>>,
    /// Annule la copie ou la lecture des dossiers en cours.
    pub cancel: Arc<AtomicBool>,
    /// Dossiers du fichier qui n'ont pas pu être ouverts.
    pub unreadable: usize,
}

/// État d'un compte pendant la session.
pub struct Account {
    pub saved: SavedAccount,
    /// Jamais enregistré ni écrit sur disque ; effacé dès que l'export est lancé.
    pub password: Zeroizing<String>,
    /// Inclus dans le prochain export.
    pub include: bool,
    /// Nom du dossier de cette boîte dans la sauvegarde (vide : nom par défaut).
    pub out_name: String,
    pub folders: Option<Vec<Folder>>,
    /// Dossiers cochés (même ordre que `folders`).
    pub checked: Vec<bool>,
    pub loading: Option<Receiver<Result<Vec<Folder>, crate::imap::Error>>>,
    /// Source locale (PST/OST) : pas de mot de passe ni de serveur.
    pub local: Option<LocalFile>,
    pub local_loading: Option<Receiver<Result<local::Listing, LocalError>>>,
    pub error: Option<String>,
    /// Indicateur de connexion (en cours, puis état final 1 s).
    pub logo: Logo,
    /// Compte Microsoft : jetons de la connexion, en mémoire seulement (jamais enregistrés).
    pub ms_token: Option<crate::graph::Token>,
}

impl Account {
    pub fn new(saved: SavedAccount) -> Self {
        Self { saved, password: Zeroizing::new(String::new()), include: true, out_name: String::new(), folders: None, checked: vec![], loading: None, local: None, local_loading: None, error: None, logo: new_op_logo(), ms_token: None }
    }

    /// Compte alimenté par un fichier PST/OST : le nom du fichier sert de libellé et
    /// l'adresse éventuelle qu'il contient d'identifiant (nom du dossier de sauvegarde).
    pub fn new_local(path: PathBuf) -> Self {
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let user = sources::address_from_file_name(&name).unwrap_or_default();
        let saved = SavedAccount { label: name, server: Server { host: String::new(), port: 0, user }, microsoft: false, pop3: false };
        let mut acc = Self::new(saved);
        acc.local = Some(LocalFile { path, use_copy: true, copy: None, cancel: Arc::new(AtomicBool::new(false)), unreadable: 0 });
        acc
    }

    /// Adresse de la boîte, si l'identifiant en est une.
    pub fn address(&self) -> Option<&str> {
        Some(self.saved.server.user.as_str()).filter(|u| u.contains('@'))
    }

    /// Nom par défaut du dossier de sauvegarde : adresse (ou nom du compte) + date.
    pub fn default_out_name(&self, date: chrono::NaiveDate) -> String {
        naming::default_name(self.address(), &self.saved.label, date)
    }

    /// Dossiers lus et mot de passe disponible : la boîte peut être exportée.
    pub fn is_ready(&self) -> bool {
        self.folders.is_some() && (self.local.is_some() || !self.password.is_empty() || self.ms_token.is_some())
    }

    pub fn selected_folders(&self) -> Vec<Folder> {
        self.folders
            .iter()
            .flatten()
            .zip(&self.checked)
            .filter(|(f, c)| **c && f.selectable)
            .map(|(f, _)| f.clone())
            .collect()
    }
}

/// Formulaire d'ajout de compte.
pub struct NewAccount {
    pub label: String,
    pub host: String,
    pub port: String,
    pub user: String,
    /// Index dans `ui::PRESETS` ; par défaut la saisie libre (dernier élément).
    pub preset: usize,
    /// POP3 au lieu d'IMAP.
    pub pop3: bool,
}

impl Default for NewAccount {
    fn default() -> Self {
        Self {
            label: String::new(),
            host: String::new(),
            port: "993".into(),
            user: String::new(),
            preset: crate::ui::PRESETS.len() - 1,
            pop3: false,
        }
    }
}

/// Avancement de l'export en cours.
#[derive(Default)]
pub struct Progress {
    pub folder: String,
    pub total: u32,
    pub done: u32,
    pub folders_done: usize,
    pub folders_total: usize,
    pub errors: Vec<String>,
    /// Éléments non exportés avec leur raison (ce ne sont pas des erreurs).
    pub notes: Vec<String>,
    /// Total des éléments non exportés.
    pub skipped: u64,
    /// Nombre de boîtes de l'export.
    pub mailboxes_total: usize,
}

/// Bilan d'une boîte exportée.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxSummary {
    pub label: String,
    pub messages: u64,
    pub errors: usize,
}

/// Connexion Microsoft en cours : code à afficher, puis résultat (adresse et jetons).
pub struct MsLogin {
    pub code: Option<crate::graph::DeviceCode>,
    code_rx: Receiver<crate::graph::DeviceCode>,
    done_rx: Receiver<Result<(String, crate::graph::Token), crate::graph::Error>>,
    stop: Arc<AtomicBool>,
}

/// Erreur Graph présentée comme une erreur de connexion de compte (même affichage).
fn graph_to_imap(e: crate::graph::Error) -> crate::imap::Error {
    match e {
        crate::graph::Error::Network(d) => crate::imap::Error::Connect(d),
        crate::graph::Error::Refused(d) => crate::imap::Error::Login(d),
        other => crate::imap::Error::Protocol(other.key().1),
    }
}

pub struct App {
    /// Connexion Microsoft en cours (fenêtre du code).
    pub ms_login: Option<MsLogin>,
    pub lang: Lang,
    pub work_dir: PathBuf,
    pub settings: Settings,
    pub logo: Logo,
    pub toasts: ui_kit::Toasts,
    pub zones: ui_kit::Zones,
    pub show_language: bool,
    pub show_about: bool,
    pub show_settings: bool,
    pub show_update: bool,
    pub online: Option<bool>,
    net_rx: Option<Receiver<bool>>,
    lang_rx: Option<Receiver<Result<usize, String>>>,
    pub update: Option<Release>,
    update_rx: Option<Receiver<UpdateStatus>>,
    /// Vérification demandée par le bouton « Vérifier maintenant » (résultat à afficher).
    manual_check: bool,
    pub update_msg: Option<String>,
    pub check_logo: Logo,
    pub scan_logo: Logo,
    /// Outlook classique est-il ouvert ? (`None` : pas encore vérifié)
    pub outlook_running: Option<bool>,
    outlook_rx: Option<Receiver<bool>>,
    pub export_logo: Logo,
    /// Bilan par boîte, conservé après la fin de l'export.
    pub summaries: Vec<MailboxSummary>,
    pub install_rx: Option<Receiver<Result<(), String>>>,
    args_rx: Receiver<Vec<String>>,

    pub section: Section,
    /// Données locales d'Outlook classique (OST/PST, profils) ; `None` pendant la recherche.
    pub detection: Option<Detection>,
    detect_rx: Option<Receiver<Detection>>,
    pub accounts: Vec<Account>,
    /// Étape de l'assistant de sauvegarde et confirmation du rappel de synchronisation
    /// (propres à la session : rien n'est enregistré).
    pub step: Step,
    pub sync_confirmed: bool,
    pub form: NewAccount,
    pub export_rx: Option<Receiver<Event>>,
    pub cancel: Arc<AtomicBool>,
    pub progress: Progress,
    /// Résultat du dernier export (messages, erreurs, annulé, dossier).
    pub last_result: Option<(u64, usize, bool, PathBuf)>,
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        lang: Lang,
        work_dir: PathBuf,
        settings: Settings,
        args_rx: Receiver<Vec<String>>,
        rolled_back: Option<String>,
    ) -> Self {
        ui_kit::install(&cc.egui_ctx);
        let tr = lang.clone();
        ui_kit::set_texts(&cc.egui_ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
        let mut logo = Logo::new(LogoAnim::Scan);
        logo.play_launch(0.0);
        let accounts = settings.accounts.iter().cloned().map(Account::new).collect();
        let mut app = Self {
            lang,
            work_dir,
            settings,
            logo,
            toasts: ui_kit::Toasts::default(),
            zones: ui_kit::Zones::default(),
            show_language: false,
            show_about: false,
            show_settings: false,
            show_update: false,
            online: None,
            net_rx: Some(rusty_core::net::check_in_background(user_agent())),
            lang_rx: None,
            update: None,
            update_rx: None,
            manual_check: false,
            update_msg: None,
            check_logo: new_op_logo(),
            scan_logo: new_op_logo(),
            outlook_running: None,
            outlook_rx: None,
            export_logo: new_op_logo(),
            summaries: vec![],
            install_rx: None,
            args_rx,
            section: Section::Accounts,
            detection: None,
            detect_rx: None,
            ms_login: None,
            accounts,
            step: Step::Mailboxes,
            sync_confirmed: false,
            form: NewAccount::default(),
            export_rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            progress: Progress::default(),
            last_result: None,
        };
        app.rescan_sources();
        if let Some(v) = rolled_back {
            let text = app.lang.tf("kit.update_restored_text", &[("version", &v)]);
            app.toasts.push(Tone::Warning, app.lang.t("kit.update_restored"), text);
        }
        app
    }

    /// Relance la détection d'Outlook classique (registre + disque) dans un fil séparé :
    /// l'interface ne doit pas attendre `reg.exe`.
    pub fn rescan_sources(&mut self) {
        let (tx, rx) = mpsc::channel();
        let files_label = self.lang.t("sources.loose_files");
        std::thread::spawn(move || {
            // Outlook classique, puis les autres programmes de messagerie (nouvel Outlook, Thunderbird).
            let mut d = sources::detect();
            d.apps = crate::mail_apps::detect(&d, &files_label);
            let _ = tx.send(d);
        });
        self.detection = None;
        self.detect_rx = Some(rx);
        self.scan_logo.start(0.0);
    }

    /// Étapes affichées : la préparation n'existe que si Outlook classique a des données locales.
    pub fn wizard_steps(&self) -> Vec<Step> {
        wizard::steps(self.detection.as_ref().is_some_and(Detection::has_local_data))
    }

    /// Donne un nom par défaut aux boîtes qui n'en ont pas encore (date du jour).
    pub fn ensure_out_names(&mut self) {
        let today = chrono::Local::now().date_naive();
        for a in self.accounts.iter_mut().filter(|a| a.out_name.trim().is_empty()) {
            a.out_name = a.default_out_name(today);
        }
    }

    pub fn exporting(&self) -> bool {
        self.export_rx.is_some()
    }

    pub fn save_settings(&mut self) {
        // Les sources locales (fichiers) ne sont pas des comptes à retenir d'une session à l'autre.
        self.settings.accounts = self.accounts.iter().filter(|a| a.local.is_none()).map(|a| a.saved.clone()).collect();
        if let Err(e) = rusty_core::settings::save(&self.work_dir, &self.settings) {
            log::warn!("Réglages non enregistrés : {e}");
        }
    }

    /// Connexion et lecture des dossiers d'un compte (fil séparé).
    pub fn load_folders(&mut self, idx: usize, now: f64) {
        let client_id = self.settings.ms_client_id.clone();
        let Some(acc) = self.accounts.get_mut(idx) else { return };
        let (tx, rx) = mpsc::channel();
        if acc.saved.microsoft {
            // Compte Microsoft : dossiers lus par Microsoft Graph avec le jeton de la connexion.
            let Some(token) = acc.ms_token.clone() else { return };
            std::thread::spawn(move || {
                let r = crate::graph::Session::new(&client_id, token).folders().map_err(graph_to_imap);
                let _ = tx.send(r);
            });
        } else {
            let (server, password, pop3) = (acc.saved.server.clone(), acc.password.clone(), acc.saved.pop3); // copie effacée à la fin du fil
            std::thread::spawn(move || {
                let _ = tx.send(if pop3 { job::pop3_folders(&server, &password) } else { job::list_folders(&server, &password) });
            });
        }
        acc.loading = Some(rx);
        acc.error = None;
        acc.logo.start(now);
        self.logo.start(now);
    }

    /// Ajoute un fichier PST/OST comme source (sans doublon) et vérifie si Outlook tourne.
    pub fn add_local_file(&mut self, path: PathBuf) {
        let known = |a: &Account| a.local.as_ref().is_some_and(|l| l.path == path);
        if !self.accounts.iter().any(known) {
            self.accounts.push(Account::new_local(path));
        }
        self.check_outlook();
    }

    /// Vérifie dans un fil séparé si Outlook classique est ouvert (`tasklist` prend un instant).
    pub fn check_outlook(&mut self) {
        if self.outlook_rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(local::access::outlook_running());
        });
        self.outlook_rx = Some(rx);
    }

    /// Demande à Outlook de se fermer proprement ; la vérification suivante dira s'il l'a fait.
    pub fn close_outlook(&mut self) {
        std::thread::spawn(|| {
            let _ = local::access::request_outlook_close();
        });
        self.outlook_running = None;
    }

    /// Lecture des dossiers d'un fichier PST/OST (copie temporaire éventuelle comprise),
    /// dans un fil séparé : un OST peut peser plusieurs Go.
    pub fn load_local(&mut self, idx: usize, now: f64) {
        let Some(acc) = self.accounts.get_mut(idx) else { return };
        let Some(l) = acc.local.as_mut() else { return };
        l.cancel = Arc::new(AtomicBool::new(false));
        let (path, use_copy, existing, cancel) = (l.path.clone(), l.use_copy, l.copy.clone(), l.cancel.clone());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(local::list_folders(&path, use_copy, existing, &cancel));
        });
        acc.local_loading = Some(rx);
        acc.error = None;
        acc.logo.start(now);
        self.logo.start(now);
    }

    /// Lance l'export des boîtes cochées, puis efface leurs mots de passe de la mémoire de
    /// l'interface : le fil de l'export garde sa propre copie, effacée à sa fin.
    pub fn start_export(&mut self, now: f64) {
        self.ensure_out_names();
        let chosen: Vec<&Account> = self.accounts.iter().filter(|a| a.include && a.is_ready() && !a.selected_folders().is_empty()).collect();
        let names: Vec<String> = chosen.iter().map(|a| a.out_name.clone()).collect();
        let accounts: Vec<JobAccount> = chosen
            .iter()
            .zip(naming::unique_names(&names))
            .map(|(a, dir_name)| JobAccount {
                label: a.saved.label.clone(),
                source: match (&a.local, &a.ms_token) {
                    (Some(l), _) => Source::File { path: l.path.clone(), use_copy: l.use_copy, copy: l.copy.clone() },
                    (None, Some(t)) if a.saved.microsoft => Source::Graph { client_id: self.settings.ms_client_id.clone(), token: t.clone() },
                    _ if a.saved.pop3 => Source::Pop3 { server: a.saved.server.clone(), password: a.password.clone() },
                    _ => Source::Imap { server: a.saved.server.clone(), password: a.password.clone() },
                },
                dir_name,
                folders: a.selected_folders(),
            })
            .collect();
        if accounts.is_empty() || self.settings.destination.trim().is_empty() {
            return;
        }
        self.summaries.clear();
        self.export_logo.start(now);
        self.progress = Progress {
            mailboxes_total: accounts.len(),
            folders_total: accounts.iter().map(|a| a.folders.len()).sum(),
            ..Progress::default()
        };
        self.last_result = None;
        self.cancel = Arc::new(AtomicBool::new(false));
        let job = Job { accounts, format: self.settings.format, dest: PathBuf::from(self.settings.destination.trim()) };
        let (tx, rx) = mpsc::channel();
        let cancel = self.cancel.clone();
        std::thread::spawn(move || job::run(job, tx, cancel));
        self.export_rx = Some(rx);
        self.logo.start(now);
        for a in &mut self.accounts {
            a.password.zeroize();
        }
        self.save_settings();
    }

    /// Démarre la connexion Microsoft : demande d'un code, puis attente de l'approbation
    /// dans le navigateur (fil séparé). Le compte est ajouté dès que la connexion aboutit.
    pub fn start_ms_login(&mut self) {
        let client_id = self.settings.ms_client_id.trim().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let (code_tx, code_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let stop_thread = stop.clone();
        std::thread::spawn(move || {
            let code = match crate::graph::start_login(&client_id) {
                Ok(c) => c,
                Err(e) => {
                    let _ = done_tx.send(Err(e));
                    return;
                }
            };
            let _ = code_tx.send(code.clone());
            let r = crate::graph::wait_login(&client_id, &code, &stop_thread).and_then(|token| {
                let mut s = crate::graph::Session::new(&client_id, token);
                let address = s.address()?;
                Ok((address, s.token().clone()))
            });
            let _ = done_tx.send(r);
        });
        self.ms_login = Some(MsLogin { code: None, code_rx, done_rx, stop });
    }

    /// Ferme la fenêtre de connexion (l'attente en arrière-plan s'arrête).
    pub fn cancel_ms_login(&mut self) {
        if let Some(l) = self.ms_login.take() {
            l.stop.store(true, Ordering::Relaxed);
        }
    }

    fn poll_ms_login(&mut self) {
        let Some(l) = self.ms_login.as_mut() else { return };
        if let Ok(c) = l.code_rx.try_recv() {
            l.code = Some(c);
        }
        let Ok(result) = l.done_rx.try_recv() else { return };
        self.ms_login = None;
        match result {
            Ok((address, token)) => {
                // Même adresse déjà présente (reconnexion) : le jeton remplace l'ancien.
                match self.accounts.iter_mut().find(|a| a.saved.microsoft && a.saved.server.user.eq_ignore_ascii_case(&address)) {
                    Some(a) => a.ms_token = Some(token),
                    None => {
                        let saved = SavedAccount { label: address.clone(), server: Server { host: "graph.microsoft.com".into(), port: 443, user: address.clone() }, microsoft: true, pop3: false };
                        let mut acc = Account::new(saved);
                        acc.ms_token = Some(token);
                        self.accounts.push(acc);
                        self.save_settings();
                    }
                }
                self.toasts.push(Tone::Success, self.lang.t("ms.connected"), address);
            }
            Err(e) => {
                let (key, detail) = e.key();
                if !matches!(e, crate::graph::Error::Declined) {
                    self.toasts.push(Tone::Error, self.lang.t(key), detail);
                }
            }
        }
    }

    pub fn cancel_export(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn reload_language(&mut self, ctx: &egui::Context) {
        self.lang = lang::load(&self.work_dir, &self.settings.common.language);
        let tr = self.lang.clone();
        ui_kit::set_texts(ctx, ui_kit::KitTexts::from_lookup(|k| tr.t(k)));
    }

    fn poll_work(&mut self, now: f64) {
        self.poll_ms_login();
        if let Some(d) = self.detect_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.detect_rx = None;
            // Outlook classique avec données locales : on commence par le rappel de synchronisation.
            if d.has_local_data() && !self.sync_confirmed && self.step == Step::Mailboxes {
                self.step = Step::Prepare;
            }
            self.detection = Some(d);
            self.scan_logo.finish(true, now);
        }
        if let Some(running) = self.outlook_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.outlook_rx = None;
            self.outlook_running = Some(running);
        }
        let mut finished_loading = None;
        for (i, acc) in self.accounts.iter_mut().enumerate() {
            if let Some(result) = acc.local_loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
                acc.local_loading = None;
                match result {
                    Ok(listing) => {
                        acc.logo.finish(true, now);
                        acc.checked = vec![true; listing.folders.len()];
                        acc.folders = Some(listing.folders);
                        if let Some(l) = acc.local.as_mut() {
                            l.copy = listing.copy;
                            l.unreadable = listing.unreadable;
                        }
                        finished_loading = Some((i, true));
                    }
                    Err(e) => {
                        acc.logo.finish(false, now);
                        // Annulation volontaire : pas de message d'erreur.
                        if let Some((key, detail)) = e.key() {
                            acc.error = Some(format!("{} ({detail})", self.lang.t(key)));
                        }
                        finished_loading = Some((i, false));
                    }
                }
            }
        }
        for (i, acc) in self.accounts.iter_mut().enumerate() {
            if let Some(result) = acc.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
                acc.loading = None;
                match result {
                    Ok(folders) => {
                        acc.logo.finish(true, now);
                        acc.checked = vec![true; folders.len()];
                        acc.folders = Some(folders);
                        finished_loading = Some((i, true));
                    }
                    Err(e) => {
                        acc.logo.finish(false, now);
                        let (key, detail) = e.key();
                        acc.error = Some(format!("{} ({detail})", self.lang.t(key)));
                        finished_loading = Some((i, false));
                    }
                }
            }
        }
        if let Some((_, ok)) = finished_loading {
            self.logo.finish(ok, now);
        }
        let events: Vec<Event> = self.export_rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for ev in events {
            match ev {
                Event::Folder { account, path, total } => {
                    self.progress.folders_done += usize::from(!self.progress.folder.is_empty());
                    self.progress.folder = format!("{account} / {}", path.join(" / "));
                    self.progress.total = total;
                    self.progress.done = 0;
                }
                Event::Progress { done } => self.progress.done = done,
                Event::Error { key, detail, place } => {
                    self.progress.errors.push(format!("{place} : {} ({detail})", self.lang.t(key)));
                }
                Event::Skipped { key, count, detail, place } => {
                    self.progress.skipped += u64::from(count);
                    let detail = if detail.is_empty() { String::new() } else { format!(" ({detail})") };
                    self.progress.notes.push(format!("{place} : {count} × {}{detail}", self.lang.t(key)));
                }
                Event::AccountDone { label, messages, errors } => {
                    self.summaries.push(MailboxSummary { label, messages, errors });
                }
                Event::Finished { messages, errors, cancelled, dest } => {
                    self.export_logo.finish(errors == 0 && !cancelled, now);
                    self.export_rx = None;
                    // Le dernier dossier commencé est terminé aussi.
                    self.progress.folders_done += usize::from(!self.progress.folder.is_empty());
                    self.logo.finish(errors == 0 && !cancelled, now);
                    self.last_result = Some((messages, errors, cancelled, dest));
                    // Les copies temporaires ne servent plus : on libère l'espace disque.
                    for l in self.accounts.iter_mut().filter_map(|a| a.local.as_mut()) {
                        l.copy = None;
                    }
                }
            }
        }
    }

    fn poll_kit(&mut self, ctx: &egui::Context) {
        if let Some(online) = self.net_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.net_rx = None;
            self.online = Some(online);
            if online {
                let (dir, ua) = (self.work_dir.clone(), user_agent());
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(rusty_core::lang::refresh_remote(APP_ID, lang::PACKS, &dir, &ua));
                });
                self.lang_rx = Some(rx);
                if self.settings.common.check_updates {
                    self.spawn_update_check(false);
                }
            }
        }
        if let Some(Ok(n)) = self.lang_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.lang_rx = None;
            if n > 0 {
                self.reload_language(ctx);
            }
        }
        if let Some(status) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            let manual = std::mem::take(&mut self.manual_check);
            let now = ctx.input(|i| i.time);
            self.check_logo.finish(!matches!(status, UpdateStatus::Failed(_)), now);
            match status {
                UpdateStatus::Available(release) => self.update = Some(release),
                UpdateStatus::UpToDate if manual => self.update_msg = Some(self.lang.t("kit.update_up_to_date")),
                UpdateStatus::UpToDate => {}
                UpdateStatus::RateLimited => {
                    let text = self.lang.t("kit.update_rate_limited");
                    if manual {
                        self.update_msg = Some(text);
                    } else {
                        // Non bloquant : un simple message, la vérification reprendra plus tard.
                        self.toasts.push(Tone::Warning, self.lang.t("kit.update_title"), text);
                    }
                }
                UpdateStatus::Failed(e) => {
                    log::warn!("Vérification des mises à jour impossible : {e}");
                    if manual {
                        self.update_msg = Some(e);
                    }
                }
            }
        }
        if let Some(result) = self.install_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.install_rx = None;
            match result {
                Ok(()) => {
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).spawn();
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => {
                    self.show_update = false;
                    self.toasts.push(Tone::Error, self.lang.t("kit.update_failed"), e);
                }
            }
        }
        if self.args_rx.try_iter().count() > 0 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    /// Vérification des mises à jour en tâche de fond. Automatique : au plus une fois par
    /// 24 h (`check_throttled`) ; manuelle : sans ce délai (`check_now`). Aucun appel direct
    /// à GitHub ici, tout passe par le kit.
    pub fn spawn_update_check(&mut self, manual: bool) {
        if self.update_rx.is_some() {
            return;
        }
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let check = if manual { update::check_now } else { update::check_throttled };
            let _ = tx.send(check(&dir, APP_ID, APP_ID, VERSION, &ua));
        });
        self.update_rx = Some(rx);
        self.manual_check = manual;
        if manual {
            self.update_msg = None;
            self.check_logo.start(0.0);
        }
    }

    fn start_install(&mut self) {
        let Some(release) = self.update.clone() else { return };
        let (dir, ua) = (self.work_dir.clone(), user_agent());
        let checksum_text = self.lang.t("kit.update_checksum");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = update::install(&release, VERSION, &dir, &ua).map_err(|e| match e {
                update::UpdateError::Checksum => checksum_text,
                other => other.to_string(),
            });
            let _ = tx.send(r);
        });
        self.install_rx = Some(rx);
    }

    fn app_info(&self) -> ui_kit::AppInfo {
        ui_kit::AppInfo { name: APP_NAME.into(), description: self.lang.t("app.description"), version: VERSION.into() }
    }

    fn kit_windows(&mut self, ctx: &egui::Context) {
        let lang = self.lang.clone();
        let tr = |k: &str| lang.t(k);
        let langs: Vec<(String, String)> = rusty_core::lang::STEMS
            .iter()
            .map(|s| (s.to_string(), rusty_core::lang::language_name(lang::PACKS, s)))
            .collect();
        let folder = self.work_dir.join("lang").display().to_string();
        if let Some(stem) = ui_kit::language_window(ctx, &mut self.show_language, &tr, &lang.stem, &langs, &folder) {
            self.settings.common.language = stem;
            self.save_settings();
            self.reload_language(ctx);
        }
        let info = self.app_info();
        ui_kit::about_window(ctx, &mut self.show_about, &tr, &info, LICENSE, REPOSITORY, AUTHORS);
        // Fenêtre Paramètres (rouage) : réglage « Rechercher les mises à jour », enregistré
        // avec les autres paramètres et lu au démarrage (voir `check_updates`).
        let mut show_settings = self.show_settings;
        let mut check_updates = self.settings.common.check_updates;
        let mut check_now = false;
        let checking = self.update_rx.is_some() && self.manual_check;
        let update_msg = self.update_msg.clone();
        let check_logo = &mut self.check_logo;
        ui_kit::dialog(
            ctx,
            "settings",
            ui_kit::icons::GEAR,
            &lang.t("kit.settings"),
            &mut show_settings,
            |ui| {
                ui_kit::update_toggle_row(
                    ui,
                    &mut check_updates,
                    &lang.t("kit.check_updates"),
                    &lang.t("kit.check_updates_help"),
                    &lang.t("kit.update_on"),
                    &lang.t("kit.update_off"),
                );
                ui.horizontal(|ui| {
                    if ui_kit::button_enabled(ui, !checking, &lang.t("kit.update_check_now"), ui_kit::ButtonKind::Secondary).clicked() {
                        check_now = true;
                    }
                    crate::ui::op_indicator(ui, check_logo);
                    if let Some(m) = &update_msg {
                        ui.label(ui_kit::Text::Caption.rich(m).color(ui_kit::tokens::TEXT_SECONDARY));
                    }
                });
            },
            |_| {},
        );
        self.show_settings = show_settings;
        if check_now {
            self.spawn_update_check(true);
        }
        if check_updates != self.settings.common.check_updates {
            self.settings.common.check_updates = check_updates;
            self.save_settings();
        }
        if let Some(v) = self.update.as_ref().map(|r| r.version.clone()) {
            let installing = self.install_rx.is_some();
            if ui_kit::update_window(ctx, &mut self.show_update, &tr, &v, installing) == ui_kit::UpdateChoice::Install && !installing {
                self.start_install();
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let now = ctx.input(|i| i.time);
        self.zones.begin_frame(ctx);
        self.poll_kit(ctx);
        self.poll_work(now);

        let languages = self.lang.tf("kit.languages_count", &[("count", &rusty_core::lang::STEMS.len().to_string())]);
        let update_version = self.update.as_ref().map(|r| r.version.clone());
        let mut action = ui_kit::status_bar(
            ctx,
            &ui_kit::StatusInfo { online: self.online, languages: &languages, update: update_version.as_deref(), version: VERSION },
        );
        let info = self.app_info();
        let labels: Vec<String> = SECTIONS.iter().map(|(_, key, _)| self.lang.t(key)).collect();
        let items: Vec<ui_kit::SidebarItem> =
            SECTIONS.iter().zip(&labels).map(|((_, _, icon), label)| ui_kit::SidebarItem { icon, label }).collect();
        let mut selected = SECTIONS.iter().position(|(s, _, _)| *s == self.section).unwrap_or(0);
        let collapsed_before = self.settings.common.sidebar_collapsed;
        let a = ui_kit::sidebar(ctx, &mut self.logo, &info, &items, &mut selected, &mut self.settings.common.sidebar_collapsed);
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        self.section = SECTIONS[selected.min(SECTIONS.len() - 1)].0;
        if self.settings.common.sidebar_collapsed != collapsed_before {
            self.save_settings();
        }
        let title = labels[selected.min(labels.len() - 1)].clone();
        let a = ui_kit::toolbar(ctx, &title, |_| {});
        if a != ui_kit::ChromeAction::None {
            action = a;
        }
        match action {
            ui_kit::ChromeAction::Settings => self.show_settings = true,
            ui_kit::ChromeAction::About => self.show_about = true,
            ui_kit::ChromeAction::Language => self.show_language = true,
            ui_kit::ChromeAction::Update => self.show_update = true,
            ui_kit::ChromeAction::None => {}
        }

        ui_kit::content(ctx, true, |ui| match self.section {
            Section::Accounts => crate::ui::accounts::show(self, ui),
            Section::Export => crate::ui::export_page::show(self, ui, now),
        });

        self.kit_windows(ctx);
        crate::ui::microsoft::login_window(self, ctx);
        self.toasts.show(ctx);
        self.zones.end_frame(ctx);
        if self.exporting() || self.update_rx.is_some() || self.detect_rx.is_some() || self.outlook_rx.is_some() || self.accounts.iter().any(|a| a.loading.is_some() || a.local_loading.is_some()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(user: &str, password: &str) -> Account {
        let mut a = Account::new(SavedAccount {
            label: "Perso".into(),
            server: Server { host: "imap.example.org".into(), port: 993, user: user.into() },
            microsoft: false,
            pop3: false,
        });
        a.password = Zeroizing::new(password.to_string());
        a
    }

    /// Aucun mot de passe dans les réglages : ni dans la structure sérialisée, ni dans le
    /// fichier réellement écrit sur le disque.
    #[test]
    fn password_is_never_written_to_settings() {
        const SECRET: &str = "s3cr3t-Passw0rd!";
        let dir = std::env::temp_dir().join(format!("rusty_pst_settings_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let acc = account("marie@example.org", SECRET);
        let mut settings = Settings::default();
        settings.accounts = vec![acc.saved.clone()];
        rusty_core::settings::save(&dir, &settings).unwrap();

        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                assert!(!text.contains(SECRET), "mot de passe trouvé dans {:?}", entry.path());
                assert!(!text.to_lowercase().contains("password"));
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn password_is_erased_on_zeroize() {
        let mut acc = account("marie@example.org", "secret");
        assert!(acc.password.len() == 6);
        acc.password.zeroize();
        assert!(acc.password.is_empty());
    }

    #[test]
    fn default_backup_name_uses_the_address() {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
        assert_eq!(account("marie@example.org", "").default_out_name(day), "marie@example.org_2026-11-29");
        assert_eq!(account("marie", "").default_out_name(day), "Perso_2026-11-29");
    }
}
