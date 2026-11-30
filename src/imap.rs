//! Lecture d'une boîte IMAP pour l'export.
//!
//! - Connexion TLS directe uniquement (port 993 habituel) : un mot de passe ne circule
//!   jamais en clair. Certificats vérifiés avec les autorités racines de Mozilla
//!   (`webpki-roots`), sans dépendre du magasin du système.
//! - Lecture seule : les dossiers sont ouverts avec EXAMINE et les messages lus avec
//!   `BODY.PEEK[]`, donc rien n'est marqué comme lu ni modifié sur le serveur.
//! - Messages lus par lots : la mémoire reste faible même pour une boîte de plusieurs Go.

use crate::export::{Flags, MessageMeta};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// Nombre de messages demandés par requête FETCH.
pub const BATCH: u32 = 50;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Paramètres de connexion d'un compte.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub user: String,
}

/// Un dossier de la boîte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// Nom exact côté serveur (UTF-7 modifié), à renvoyer tel quel à EXAMINE.
    pub raw: String,
    /// Hiérarchie décodée (ex. `["Archives", "2024"]`).
    pub path: Vec<String>,
    /// Dossier qu'on ne peut pas ouvrir (`\Noselect`), seulement parent d'autres dossiers.
    pub selectable: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Connect(String),
    Tls(String),
    Login(String),
    Protocol(String),
}

impl Error {
    pub fn key(&self) -> (&'static str, String) {
        match self {
            Error::Connect(e) => ("error.connect", e.clone()),
            Error::Tls(e) => ("error.tls", e.clone()),
            Error::Login(e) => ("error.login", e.clone()),
            Error::Protocol(e) => ("error.protocol", e.clone()),
        }
    }
}

pub(crate) type Stream = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;

/// Session IMAP ouverte.
pub struct Session {
    inner: imap::Session<Stream>,
}

/// Ouvre une session TLS et s'authentifie.
pub fn connect(server: &Server, password: &str) -> Result<Session, Error> {
    let client = open(server)?;
    let inner = client.login(&server.user, password).map_err(|(e, _)| Error::Login(e.to_string()))?;
    Ok(Session { inner })
}

/// Connexion TLS et accueil du serveur, sans authentification.
fn open(server: &Server) -> Result<imap::Client<Stream>, Error> {
    let stream = tls_connect(server)?;
    let mut client = imap::Client::new(stream);
    client.read_greeting().map_err(|e| Error::Protocol(e.to_string()))?;
    Ok(client)
}

/// Connexion TCP + TLS vérifiée (autorités racines de Mozilla), partagée avec POP3.
pub(crate) fn tls_connect(server: &Server) -> Result<Stream, Error> {
    let addr = (server.host.as_str(), server.port)
        .to_socket_addrs()
        .map_err(|e| Error::Connect(e.to_string()))?
        .next()
        .ok_or_else(|| Error::Connect(server.host.clone()))?;
    let tcp = TcpStream::connect_timeout(&addr, TIMEOUT).map_err(|e| Error::Connect(e.to_string()))?;
    tcp.set_read_timeout(Some(TIMEOUT)).ok();
    tcp.set_write_timeout(Some(TIMEOUT)).ok();

    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let config = rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(server.host.clone()).map_err(|e| Error::Tls(e.to_string()))?;
    let conn = rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| Error::Tls(e.to_string()))?;
    let mut stream = rustls::StreamOwned::new(conn, tcp);
    // Termine la poignée de main tout de suite : une erreur de certificat est signalée
    // comme telle, et non comme une erreur IMAP.
    while stream.conn.is_handshaking() {
        stream.conn.complete_io(&mut stream.sock).map_err(|e| Error::Tls(e.to_string()))?;
    }
    Ok(stream)
}

impl Session {
    /// Tous les dossiers, triés par hiérarchie.
    pub fn folders(&mut self) -> Result<Vec<Folder>, Error> {
        let names = self.inner.list(Some(""), Some("*")).map_err(|e| Error::Protocol(e.to_string()))?;
        let mut out: Vec<Folder> = names
            .iter()
            .map(|n| {
                let delim = n.delimiter().unwrap_or("/");
                let raw = n.name().to_string();
                let path = raw.split(delim).filter(|p| !p.is_empty()).map(decode_mutf7).collect();
                let selectable = !n.attributes().iter().any(|a| matches!(a, imap::types::NameAttribute::NoSelect));
                Folder { raw, path, selectable }
            })
            .collect();
        // INBOX en premier, puis ordre alphabétique de la hiérarchie.
        out.sort_by(|a, b| {
            let inbox = |f: &Folder| !f.raw.eq_ignore_ascii_case("INBOX");
            inbox(a).cmp(&inbox(b)).then_with(|| a.path.cmp(&b.path))
        });
        Ok(out)
    }

    /// Ouvre un dossier en lecture seule ; renvoie le nombre de messages.
    pub fn examine(&mut self, folder: &Folder) -> Result<u32, Error> {
        let mb = self.inner.examine(&folder.raw).map_err(|e| Error::Protocol(e.to_string()))?;
        Ok(mb.exists)
    }

    /// Lit les messages `from..=to` (numéros de séquence) et appelle `each` pour chacun.
    pub fn fetch_range(&mut self, from: u32, to: u32, mut each: impl FnMut(&[u8], &MessageMeta)) -> Result<(), Error> {
        let fetches = self
            .inner
            .fetch(format!("{from}:{to}"), "(FLAGS INTERNALDATE BODY.PEEK[])")
            .map_err(|e| Error::Protocol(e.to_string()))?;
        for f in fetches.iter() {
            let Some(body) = f.body() else { continue };
            let meta = MessageMeta { flags: flags_of(f.flags()), internal_date: f.internal_date().map(|d| d.timestamp()) };
            each(body, &meta);
        }
        Ok(())
    }

    pub fn logout(mut self) {
        let _ = self.inner.logout();
    }
}

fn flags_of(flags: &[imap::types::Flag]) -> Flags {
    use imap::types::Flag;
    let mut f = Flags::default();
    for flag in flags {
        match flag {
            Flag::Seen => f.seen = true,
            Flag::Answered => f.answered = true,
            Flag::Flagged => f.flagged = true,
            Flag::Draft => f.draft = true,
            Flag::Deleted => f.deleted = true,
            _ => {}
        }
    }
    f
}

/// Décode un nom de dossier en UTF-7 modifié (RFC 3501, 5.1.3) : `&AOk-t&AOk-` → `été`.
pub fn decode_mutf7(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('-') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let chunk = &after[..end];
        if chunk.is_empty() {
            out.push('&');
        } else {
            out.push_str(&decode_base64_utf16(chunk).unwrap_or_else(|| format!("&{chunk}-")));
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Base64 modifié (`,` au lieu de `/`, sans remplissage) contenant de l'UTF-16 BE.
fn decode_base64_utf16(chunk: &str) -> Option<String> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
    let mut bits: u32 = 0;
    let mut nbits = 0;
    let mut bytes = Vec::new();
    for c in chunk.bytes() {
        let v = ALPHABET.iter().position(|a| *a == c)? as u32;
        bits = (bits << 6) | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            bytes.push((bits >> nbits) as u8);
            bits &= (1 << nbits) - 1;
        }
    }
    let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
    String::from_utf16(&units).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modified_utf7_names_are_decoded() {
        assert_eq!(decode_mutf7("INBOX"), "INBOX");
        assert_eq!(decode_mutf7("&AMk-l&AOk-ments envoy&AOk-s"), "Éléments envoyés");
        assert_eq!(decode_mutf7("Tom &- Jerry"), "Tom & Jerry");
        assert_eq!(decode_mutf7("&ZeVnLIqe-"), "日本語");
    }

    /// Réseau : poignée de main TLS (certificat vérifié) et accueil d'un vrai serveur
    /// IMAP, sans envoyer d'identifiant. `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn tls_handshake_and_greeting_with_a_real_server() {
        let server = Server { host: "imap.gmail.com".into(), port: 993, user: String::new() };
        assert!(open(&server).is_ok());
        let wrong_name = Server { host: "wrong.host.invalid".into(), port: 993, user: String::new() };
        assert!(matches!(open(&wrong_name), Err(Error::Connect(_))));
    }

    #[test]
    fn imap_flags_are_mapped() {
        use imap::types::Flag;
        let f = flags_of(&[Flag::Seen, Flag::Flagged, Flag::Custom("$Label1".into())]);
        assert!(f.seen && f.flagged && !f.answered && !f.draft);
    }
}
