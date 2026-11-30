//! Assistant de sauvegarde : étapes et règles de passage (logique pure).
//!
//! L'interface (`ui/export_page.rs`) ne fait qu'afficher l'étape courante ; ce module
//! décide quelles étapes existent et quand on peut avancer, ce qui se teste sans fenêtre.

use crate::app::Account;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Rappel de synchroniser Outlook classique (seulement s'il a des données locales).
    Prepare,
    /// Case à cocher par boîte, mot de passe demandé seulement pour celles qui servent.
    Mailboxes,
    /// Dossiers de chaque boîte choisie.
    Folders,
    /// Format, dossier de destination, nom de chaque boîte.
    Destination,
}

impl Step {
    /// Clé de langue du titre.
    pub fn key(self) -> &'static str {
        match self {
            Step::Prepare => "wizard.step_prepare",
            Step::Mailboxes => "wizard.step_mailboxes",
            Step::Folders => "wizard.step_folders",
            Step::Destination => "wizard.step_destination",
        }
    }
}

/// Étapes à parcourir : la préparation n'a de sens que si Outlook classique conserve
/// des données locales (le nouvel Outlook n'a rien à synchroniser).
pub fn steps(show_prepare: bool) -> Vec<Step> {
    let mut v = Vec::new();
    if show_prepare {
        v.push(Step::Prepare);
    }
    v.extend([Step::Mailboxes, Step::Folders, Step::Destination]);
    v
}

/// Ce que l'assistant sait de la situation, pour décider si « Suivant » est permis.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub sync_confirmed: bool,
    /// Boîtes cochées.
    pub included: usize,
    /// Boîtes cochées prêtes : dossiers lus et mot de passe encore en mémoire.
    pub included_ready: usize,
    /// Dossiers cochés dans les boîtes cochées.
    pub folders_selected: usize,
}

impl Facts {
    pub fn from_accounts(accounts: &[Account], sync_confirmed: bool) -> Self {
        let included: Vec<&Account> = accounts.iter().filter(|a| a.include).collect();
        Self {
            sync_confirmed,
            included: included.len(),
            included_ready: included.iter().filter(|a| a.is_ready()).count(),
            folders_selected: included.iter().map(|a| a.selected_folders().len()).sum(),
        }
    }
}

/// Peut-on quitter cette étape vers la suivante ?
pub fn can_advance(step: Step, f: &Facts) -> bool {
    match step {
        Step::Prepare => f.sync_confirmed,
        Step::Mailboxes => f.included > 0 && f.included_ready == f.included,
        Step::Folders => f.folders_selected > 0,
        Step::Destination => false, // la dernière étape se termine par « Exporter »
    }
}

/// Étape suivante (ou la même si c'est la dernière / si l'étape n'est pas dans la liste).
pub fn next(list: &[Step], current: Step) -> Step {
    list.iter().position(|s| *s == current).and_then(|i| list.get(i + 1)).copied().unwrap_or(current)
}

/// Étape précédente (ou la même si c'est la première).
pub fn previous(list: &[Step], current: Step) -> Step {
    match list.iter().position(|s| *s == current) {
        Some(i) if i > 0 => list[i - 1],
        _ => current,
    }
}

/// Une étape absente de la liste (la préparation disparaît si la détection ne trouve
/// rien) est ramenée à la première étape existante.
pub fn clamp(list: &[Step], current: Step) -> Step {
    if list.contains(&current) {
        current
    } else {
        list[0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::SavedAccount;
    use crate::imap::{Folder, Server};

    fn account(user: &str, include: bool, folders: usize, password: &str) -> Account {
        let mut a = Account::new(SavedAccount { label: user.into(), server: Server { host: "h".into(), port: 993, user: user.into() }, microsoft: false, pop3: false });
        a.include = include;
        a.password = password.to_string().into();
        if folders > 0 {
            let list: Vec<Folder> =
                (0..folders).map(|i| Folder { raw: format!("F{i}"), path: vec![format!("F{i}")], selectable: true }).collect();
            a.checked = vec![true; list.len()];
            a.folders = Some(list);
        }
        a
    }

    #[test]
    fn prepare_step_only_when_outlook_has_local_data() {
        assert_eq!(steps(true), vec![Step::Prepare, Step::Mailboxes, Step::Folders, Step::Destination]);
        assert_eq!(steps(false), vec![Step::Mailboxes, Step::Folders, Step::Destination]);
        assert_eq!(clamp(&steps(false), Step::Prepare), Step::Mailboxes);
    }

    #[test]
    fn navigation_stays_inside_the_list() {
        let list = steps(true);
        assert_eq!(next(&list, Step::Prepare), Step::Mailboxes);
        assert_eq!(next(&list, Step::Destination), Step::Destination);
        assert_eq!(previous(&list, Step::Prepare), Step::Prepare);
        assert_eq!(previous(&list, Step::Folders), Step::Mailboxes);
    }

    #[test]
    fn only_checked_ready_mailboxes_count() {
        let accounts = vec![
            account("a@x.org", true, 3, "pw"),
            account("b@x.org", false, 5, "pw"), // décochée : ignorée
            account("c@x.org", true, 2, ""),    // cochée mais mot de passe absent
        ];
        let f = Facts::from_accounts(&accounts, true);
        assert_eq!((f.included, f.included_ready, f.folders_selected), (2, 1, 5));
        assert!(!can_advance(Step::Mailboxes, &f), "tous les mots de passe doivent être là");
        let f = Facts::from_accounts(&accounts[..1], true);
        assert!(can_advance(Step::Mailboxes, &f));
        assert!(can_advance(Step::Folders, &f));
    }

    #[test]
    fn nothing_selected_blocks_progress() {
        let none = Facts::from_accounts(&[], false);
        assert!(!can_advance(Step::Prepare, &none));
        assert!(!can_advance(Step::Mailboxes, &none));
        assert!(!can_advance(Step::Folders, &none));
        assert!(can_advance(Step::Prepare, &Facts { sync_confirmed: true, ..none }));
        // Dossiers tous décochés : on ne peut pas passer à la destination.
        let mut a = account("a@x.org", true, 2, "pw");
        a.checked = vec![false, false];
        assert!(!can_advance(Step::Folders, &Facts::from_accounts(&[a], true)));
    }
}
