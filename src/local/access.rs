//! Accès au fichier Outlook : détection d'Outlook en cours d'exécution, copie temporaire.
//!
//! Outlook garde son OST (et un PST ouvert) verrouillé et le réécrit en continu : lire le
//! fichier d'origine pendant qu'Outlook tourne peut échouer (verrou) ou donner une image
//! incohérente. On travaille donc sur une copie temporaire dès qu'Outlook tourne ou que le
//! fichier refuse d'être ouvert. Le fichier d'origine n'est jamais modifié ; la copie est
//! supprimée dès qu'elle n'est plus utilisée (`Drop`).

use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// Nom du processus d'Outlook classique.
pub const OUTLOOK_PROCESS: &str = "OUTLOOK.EXE";
/// Taille des blocs de copie : assez grands pour être rapides, assez petits pour que
/// l'annulation réagisse vite sur un OST de plusieurs Go.
const COPY_CHUNK: usize = 4 * 1024 * 1024;

/// Copie temporaire d'un fichier Outlook, supprimée à la libération.
#[derive(Debug)]
pub struct TempCopy {
    path: PathBuf,
}

impl TempCopy {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempCopy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Fichier prêt à être lu : l'original, ou une copie gardée en vie par `_copy`.
pub struct Opened {
    pub path: PathBuf,
    /// Présent si on lit une copie ; la supprime quand le dernier détenteur disparaît.
    pub copy: Option<Arc<TempCopy>>,
}

#[derive(Debug)]
pub enum AccessError {
    Io(std::io::Error),
    Cancelled,
}

impl std::fmt::Display for AccessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AccessError::Io(e) => write!(f, "{e}"),
            AccessError::Cancelled => write!(f, "cancelled"),
        }
    }
}

impl From<std::io::Error> for AccessError {
    fn from(e: std::io::Error) -> Self {
        AccessError::Io(e)
    }
}

/// Vrai si une sortie de `tasklist /FO CSV /NH` contient ce processus (insensible à la casse).
/// Fonction pure : la commande elle-même n'est lancée que par `outlook_running`.
pub fn tasklist_has_process(output: &str, name: &str) -> bool {
    output.lines().any(|l| {
        l.trim().trim_start_matches('"').split('"').next().is_some_and(|first| first.eq_ignore_ascii_case(name))
    })
}

/// Outlook classique est-il en cours d'exécution ? (toujours faux hors Windows)
pub fn outlook_running() -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {OUTLOOK_PROCESS}"), "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        out.map(|o| tasklist_has_process(&String::from_utf8_lossy(&o.stdout), OUTLOOK_PROCESS)).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Demande poliment à Outlook de se fermer (sans `/F` : il peut proposer d'enregistrer un
/// brouillon, rien n'est tué de force).
pub fn request_outlook_close() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("taskkill").args(["/IM", OUTLOOK_PROCESS]).creation_flags(CREATE_NO_WINDOW).output()?;
    }
    Ok(())
}

/// Dossier temporaire des copies et nom unique (processus + horloge) : plusieurs
/// exports ou instances ne se marchent pas dessus.
fn temp_path(source: &Path) -> PathBuf {
    let ext = source.extension().and_then(|e| e.to_str()).unwrap_or("dat");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    std::env::temp_dir().join(format!("rusty_pst_copy_{}_{nanos}.{ext}", std::process::id()))
}

/// Copie `src` vers `dst` par blocs, en vérifiant `cancel` entre deux blocs. En cas
/// d'erreur ou d'annulation, la copie partielle est supprimée.
pub fn copy_cancellable(src: &Path, dst: &Path, cancel: &AtomicBool) -> Result<(), AccessError> {
    let result = (|| {
        let mut input = File::open(src)?;
        let mut output = File::create(dst)?;
        let mut buf = vec![0u8; COPY_CHUNK];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(AccessError::Cancelled);
            }
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
        }
        output.flush()?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(dst);
    }
    result
}

/// Doit-on lire une copie ? Oui si l'utilisateur le demande, si Outlook tourne ou si le
/// fichier refuse de s'ouvrir (verrou). Séparé pour les tests.
pub fn needs_copy(want_copy: bool, outlook_is_running: bool, can_open: bool) -> bool {
    want_copy || outlook_is_running || !can_open
}

/// Prépare la lecture : original, ou copie temporaire (réutilise `existing` si fournie et
/// toujours présente, pour ne pas recopier un gros fichier deux fois).
pub fn prepare(
    source: &Path,
    want_copy: bool,
    existing: Option<Arc<TempCopy>>,
    cancel: &AtomicBool,
) -> Result<Opened, AccessError> {
    if let Some(copy) = existing.filter(|c| c.path().is_file()) {
        return Ok(Opened { path: copy.path().to_path_buf(), copy: Some(copy) });
    }
    let can_open = File::open(source).is_ok();
    // `tasklist` n'est lancé que si la copie n'est pas déjà décidée.
    if !want_copy && !needs_copy(false, outlook_running(), can_open) {
        return Ok(Opened { path: source.to_path_buf(), copy: None });
    }
    let dst = temp_path(source);
    copy_cancellable(source, &dst, cancel)?;
    let copy = Arc::new(TempCopy { path: dst });
    Ok(Opened { path: copy.path().to_path_buf(), copy: Some(copy) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasklist_output_is_parsed() {
        let running = "\"OUTLOOK.EXE\",\"12345\",\"Console\",\"1\",\"250 000 Ko\"\r\n";
        assert!(tasklist_has_process(running, OUTLOOK_PROCESS));
        assert!(tasklist_has_process(&running.to_lowercase(), OUTLOOK_PROCESS));
        let none = "INFO: Aucune tâche en service ne correspond aux critères spécifiés.\r\n";
        assert!(!tasklist_has_process(none, OUTLOOK_PROCESS));
        assert!(!tasklist_has_process("\"NOTOUTLOOK.EXE\",\"1\"", OUTLOOK_PROCESS));
    }

    #[test]
    fn copy_rules() {
        assert!(!needs_copy(false, false, true));
        assert!(needs_copy(true, false, true), "demande explicite");
        assert!(needs_copy(false, true, true), "Outlook tourne");
        assert!(needs_copy(false, false, false), "fichier verrouillé");
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rusty_pst_access_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn copy_is_exact_cancellable_and_removed_on_drop() {
        let dir = temp("copy");
        let src = dir.join("a.pst");
        let data: Vec<u8> = (0..COPY_CHUNK + 1000).map(|i| (i % 251) as u8).collect();
        std::fs::write(&src, &data).unwrap();

        let opened = prepare(&src, true, None, &AtomicBool::new(false)).unwrap();
        let copy = opened.copy.clone().expect("copie demandée");
        assert_ne!(opened.path, src);
        assert_eq!(std::fs::read(&opened.path).unwrap(), data);
        // Une copie existante est réutilisée, pas refaite.
        let again = prepare(&src, true, Some(copy.clone()), &AtomicBool::new(false)).unwrap();
        assert_eq!(again.path, opened.path);
        let path = opened.path.clone();
        drop((opened, again, copy));
        assert!(!path.exists(), "la copie doit disparaître");

        let dst = dir.join("cancelled.pst");
        let r = copy_cancellable(&src, &dst, &AtomicBool::new(true));
        assert!(matches!(r, Err(AccessError::Cancelled)));
        assert!(!dst.exists(), "copie partielle supprimée");
        assert_eq!(std::fs::read(&src).unwrap(), data, "l'original n'est jamais modifié");
        let _ = std::fs::remove_dir_all(dir);
    }
}
