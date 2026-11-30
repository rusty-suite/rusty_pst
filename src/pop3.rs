//! POP3 sur TLS (port 995) : pour les fournisseurs qui ne proposent pas IMAP.
//!
//! POP3 ne connaît qu'une boîte de réception, sans dossiers ni indicateurs. Lecture seule :
//! les messages sont lus (`RETR`) et la session est fermée sans `DELE` ; rien n'est
//! supprimé du serveur. (SMTP, lui, ne sert qu'à envoyer : il ne permet pas de récupérer
//! des e-mails.)

use crate::export::MessageMeta;
use crate::imap::{tls_connect, Error, Folder, Server, Stream};
use std::io::{BufRead, BufReader, Write};

/// Port POP3 sur TLS.
pub const PORT: u16 = 995;

/// Le seul « dossier » d'une boîte POP3.
pub fn inbox() -> Folder {
    Folder { raw: "INBOX".into(), path: vec!["INBOX".into()], selectable: true }
}

pub struct Session {
    io: BufReader<Stream>,
}

/// Réponse d'une ligne : `+OK …` ou erreur `-ERR …`.
pub fn status(line: &str) -> Result<&str, String> {
    let l = line.trim_end();
    if let Some(rest) = l.strip_prefix("+OK") {
        Ok(rest.trim())
    } else {
        Err(l.strip_prefix("-ERR").unwrap_or(l).trim().to_string())
    }
}

/// Corps multiligne : lignes jusqu'au « . » final, points de tête retirés (« .. » → « . »).
pub fn unstuff(lines: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in lines {
        let l = l.strip_prefix(b".").unwrap_or(l);
        out.extend_from_slice(l);
    }
    out
}

impl Session {
    /// Connexion TLS, accueil, puis USER / PASS.
    pub fn connect(server: &Server, password: &str) -> Result<Session, Error> {
        let mut s = Session { io: BufReader::new(tls_connect(server)?) };
        s.read_status().map_err(Error::Protocol)?;
        s.command(&format!("USER {}", server.user)).map_err(Error::Login)?;
        s.command(&format!("PASS {password}")).map_err(Error::Login)?;
        Ok(s)
    }

    fn read_line(&mut self) -> Result<Vec<u8>, String> {
        let mut buf = Vec::new();
        let n = self.io.read_until(b'\n', &mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("connexion fermée".into());
        }
        Ok(buf)
    }

    fn read_status(&mut self) -> Result<String, String> {
        let line = self.read_line()?;
        status(&String::from_utf8_lossy(&line)).map(str::to_string)
    }

    fn command(&mut self, cmd: &str) -> Result<String, String> {
        let stream = self.io.get_mut();
        stream.write_all(format!("{cmd}\r\n").as_bytes()).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        self.read_status()
    }

    /// Nombre de messages (`STAT`).
    pub fn count(&mut self) -> Result<u32, Error> {
        let r = self.command("STAT").map_err(Error::Protocol)?;
        let n = r.split_whitespace().next().and_then(|n| n.parse().ok());
        n.ok_or(Error::Protocol(r))
    }

    /// Message `n` (à partir de 1), dans son format d'origine.
    pub fn retrieve(&mut self, n: u32) -> Result<(Vec<u8>, MessageMeta), Error> {
        self.command(&format!("RETR {n}")).map_err(Error::Protocol)?;
        let mut lines = Vec::new();
        loop {
            let line = self.read_line().map_err(Error::Protocol)?;
            if line == b".\r\n" || line == b".\n" {
                break;
            }
            lines.push(line);
        }
        Ok((unstuff(&lines), MessageMeta::default()))
    }

    /// Fin de session sans rien supprimer.
    pub fn quit(mut self) {
        let _ = self.command("QUIT");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_lines() {
        assert_eq!(status("+OK 2 320\r\n"), Ok("2 320"));
        assert_eq!(status("-ERR mot de passe invalide\r\n"), Err("mot de passe invalide".into()));
    }

    #[test]
    fn dot_stuffing_is_removed() {
        let lines = vec![b"Subject: x\r\n".to_vec(), b"\r\n".to_vec(), b"..ligne avec point\r\n".to_vec(), b".pas double\r\n".to_vec()];
        assert_eq!(unstuff(&lines), b"Subject: x\r\n\r\n.ligne avec point\r\npas double\r\n");
    }
}
