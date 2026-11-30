//! Comptes Microsoft (nouvel Outlook, Outlook.com, Microsoft 365) sans IMAP ni mot de passe :
//! connexion Microsoft (« code d'appareil » OAuth 2.0) puis lecture par Microsoft Graph.
//!
//! - Connexion : Rusty PST affiche un code, l'utilisateur l'entre sur la page de Microsoft
//!   dans son navigateur et y approuve l'accès en lecture à ses e-mails. Aucun mot de passe
//!   ne passe par le programme.
//! - Jetons : gardés en mémoire seulement (comme les mots de passe IMAP), effacés à la fin.
//! - Lecture seule : `Mail.Read` ; chaque message est récupéré dans son format d'origine
//!   (MIME, `$value`) et écrit par les mêmes écrivains que l'IMAP (EML, MBOX, Maildir).
//!
//! L'application doit être enregistrée chez Microsoft (Azure, gratuit) : son identifiant
//! (« client ID », public, pas un secret) est saisi dans les paramètres. Voir le README.
//!
//! Toutes les analyses de réponses JSON sont des fonctions pures, testées sans réseau.

use crate::export::{Flags, MessageMeta};
use crate::imap::Folder;
use serde::Deserialize;
use std::time::Duration;
use zeroize::Zeroizing;

const AUTHORITY: &str = "https://login.microsoftonline.com/common/oauth2/v2.0";
const GRAPH: &str = "https://graph.microsoft.com/v1.0";
/// Lecture des e-mails, profil (adresse) et jeton de renouvellement.
pub const SCOPES: &str = "offline_access User.Read Mail.Read";
/// Messages demandés par page de liste.
const PAGE: u32 = 100;
/// Attente maximale imposée par Microsoft (en-tête Retry-After) que l'on accepte.
const MAX_RETRY_WAIT: u64 = 120;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Pas d'identifiant d'application dans les paramètres.
    NoClientId,
    Network(String),
    /// Refus de Microsoft (code d'erreur OAuth / Graph et message).
    Refused(String),
    Expired,
    Declined,
    Protocol(String),
}

impl Error {
    pub fn key(&self) -> (&'static str, String) {
        match self {
            Error::NoClientId => ("ms.no_client_id", String::new()),
            Error::Network(e) => ("error.connect", e.clone()),
            Error::Refused(e) => ("ms.refused", e.clone()),
            Error::Expired => ("ms.expired", String::new()),
            Error::Declined => ("ms.declined", String::new()),
            Error::Protocol(e) => ("error.protocol", e.clone()),
        }
    }
}

/// Code à afficher pour la connexion.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    #[serde(default = "default_interval")]
    pub interval: u64,
    #[serde(default)]
    pub expires_in: u64,
}

fn default_interval() -> u64 {
    5
}

/// Jetons d'accès (en mémoire seulement).
#[derive(Clone)]
pub struct Token {
    pub access: Zeroizing<String>,
    pub refresh: Zeroizing<String>,
}

#[derive(Deserialize)]
struct TokenJson {
    access_token: Option<String>,
    refresh_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Réponse pendant l'attente de l'approbation.
#[derive(Debug, PartialEq)]
pub enum Poll {
    Pending,
    SlowDown,
    Done,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(120)).user_agent(&format!("rusty_pst/{}", env!("CARGO_PKG_VERSION"))).build()
}

/// Corps d'une réponse, y compris en cas d'erreur HTTP (Microsoft y met l'explication).
fn body(r: Result<ureq::Response, ureq::Error>) -> Result<(u16, String, Option<u64>), Error> {
    match r {
        Ok(resp) => {
            let status = resp.status();
            Ok((status, resp.into_string().map_err(|e| Error::Network(e.to_string()))?, None))
        }
        Err(ureq::Error::Status(status, resp)) => {
            let retry = resp.header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok());
            Ok((status, resp.into_string().unwrap_or_default(), retry))
        }
        Err(ureq::Error::Transport(t)) => Err(Error::Network(t.to_string())),
    }
}

/// Explication d'une erreur OAuth ou Graph (code + première ligne du message).
fn refusal(json: &str) -> String {
    #[derive(Deserialize)]
    struct GraphErr {
        error: Option<serde_json::Value>,
        error_description: Option<String>,
    }
    let Ok(e) = serde_json::from_str::<GraphErr>(json) else { return json.chars().take(200).collect() };
    let code = match &e.error {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(v) => v.get("code").and_then(|c| c.as_str()).unwrap_or("").to_string(),
        None => String::new(),
    };
    let msg = e.error_description.or_else(|| e.error.as_ref().and_then(|v| v.get("message")).and_then(|m| m.as_str()).map(String::from)).unwrap_or_default();
    let first = msg.lines().next().unwrap_or("").trim().to_string();
    if first.is_empty() {
        code
    } else {
        format!("{code} : {first}")
    }
}

/// Analyse la réponse du jeton : jeton, attente, ou refus.
pub fn parse_token(json: &str) -> Result<(Poll, Option<Token>), Error> {
    let t: TokenJson = serde_json::from_str(json).map_err(|e| Error::Protocol(e.to_string()))?;
    match (t.access_token, t.error.as_deref()) {
        (Some(a), _) => Ok((Poll::Done, Some(Token { access: Zeroizing::new(a), refresh: Zeroizing::new(t.refresh_token.unwrap_or_default()) }))),
        (None, Some("authorization_pending")) => Ok((Poll::Pending, None)),
        (None, Some("slow_down")) => Ok((Poll::SlowDown, None)),
        (None, Some("expired_token")) => Err(Error::Expired),
        (None, Some("authorization_declined")) => Err(Error::Declined),
        (None, Some(code)) => Err(Error::Refused(format!("{code} : {}", t.error_description.unwrap_or_default().lines().next().unwrap_or("")))),
        (None, None) => Err(Error::Protocol(json.chars().take(200).collect())),
    }
}

/// Étape 1 : demande d'un code à afficher.
pub fn start_login(client_id: &str) -> Result<DeviceCode, Error> {
    if client_id.trim().is_empty() {
        return Err(Error::NoClientId);
    }
    let r = agent().post(&format!("{AUTHORITY}/devicecode")).send_form(&[("client_id", client_id.trim()), ("scope", SCOPES)]);
    let (status, text, _) = body(r)?;
    if status != 200 {
        return Err(Error::Refused(refusal(&text)));
    }
    serde_json::from_str(&text).map_err(|e| Error::Protocol(e.to_string()))
}

/// Étape 2 : attend l'approbation dans le navigateur (appel bloquant, sur un fil à part).
/// `stop` permet d'abandonner (fenêtre fermée).
pub fn wait_login(client_id: &str, code: &DeviceCode, stop: &std::sync::atomic::AtomicBool) -> Result<Token, Error> {
    let mut interval = code.interval.max(1);
    let deadline = std::time::Instant::now() + Duration::from_secs(code.expires_in.max(60));
    loop {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(Error::Declined);
        }
        if std::time::Instant::now() > deadline {
            return Err(Error::Expired);
        }
        std::thread::sleep(Duration::from_secs(interval));
        let r = agent().post(&format!("{AUTHORITY}/token")).send_form(&[
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", client_id.trim()),
            ("device_code", &code.device_code),
        ]);
        let (_, text, _) = body(r)?;
        match parse_token(&text)? {
            (Poll::Done, Some(t)) => return Ok(t),
            (Poll::SlowDown, _) => interval += 5,
            _ => {}
        }
    }
}

/// Nouveau jeton d'accès (une sauvegarde longue dépasse la durée d'un jeton : une heure).
pub fn refresh(client_id: &str, token: &Token) -> Result<Token, Error> {
    let r = agent().post(&format!("{AUTHORITY}/token")).send_form(&[
        ("grant_type", "refresh_token"),
        ("client_id", client_id.trim()),
        ("refresh_token", token.refresh.as_str()),
        ("scope", SCOPES),
    ]);
    let (_, text, _) = body(r)?;
    match parse_token(&text)? {
        (Poll::Done, Some(mut t)) => {
            if t.refresh.is_empty() {
                t.refresh = token.refresh.clone();
            }
            Ok(t)
        }
        _ => Err(Error::Expired),
    }
}

/// Session Graph : jeton renouvelé automatiquement, attentes de limitation respectées.
pub struct Session {
    client_id: String,
    token: Token,
}

impl Session {
    pub fn new(client_id: &str, token: Token) -> Session {
        Session { client_id: client_id.to_string(), token }
    }

    /// Jeton courant (renouvelé si besoin), pour le rendre au compte après l'export.
    pub fn token(&self) -> &Token {
        &self.token
    }

    /// GET authentifié : renouvelle le jeton une fois sur 401, attend sur 429 / 503.
    fn get(&mut self, url: &str) -> Result<ureq::Response, Error> {
        let mut renewed = false;
        let mut waited = 0;
        loop {
            let r = agent().get(url).set("Authorization", &format!("Bearer {}", self.token.access.as_str())).call();
            match r {
                Ok(resp) => return Ok(resp),
                Err(ureq::Error::Status(401, _)) if !renewed => {
                    self.token = refresh(&self.client_id, &self.token)?;
                    renewed = true;
                }
                Err(ureq::Error::Status(code @ (429 | 503), resp)) if waited < 5 => {
                    let wait = resp.header("Retry-After").and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(10).min(MAX_RETRY_WAIT);
                    log::info!("Microsoft Graph limite les requêtes ({code}) : attente de {wait} s");
                    std::thread::sleep(Duration::from_secs(wait));
                    waited += 1;
                }
                Err(ureq::Error::Status(_, resp)) => return Err(Error::Refused(refusal(&resp.into_string().unwrap_or_default()))),
                Err(ureq::Error::Transport(t)) => return Err(Error::Network(t.to_string())),
            }
        }
    }

    fn get_json(&mut self, url: &str) -> Result<String, Error> {
        self.get(url)?.into_string().map_err(|e| Error::Network(e.to_string()))
    }

    /// Adresse du compte connecté.
    pub fn address(&mut self) -> Result<String, Error> {
        let text = self.get_json(&format!("{GRAPH}/me?$select=mail,userPrincipalName"))?;
        parse_me(&text)
    }

    /// Tous les dossiers de messagerie, à toute profondeur. `Folder::raw` porte l'identifiant Graph.
    pub fn folders(&mut self) -> Result<Vec<Folder>, Error> {
        let mut out = vec![];
        let mut stack: Vec<(String, Vec<String>)> = vec![(format!("{GRAPH}/me/mailFolders?$top=100&includeHiddenFolders=false"), vec![])];
        while let Some((url, parent)) = stack.pop() {
            let mut next = Some(url);
            while let Some(u) = next.take() {
                let page = parse_folders(&self.get_json(&u)?)?;
                for f in page.items {
                    let mut path = parent.clone();
                    path.push(f.display_name.clone());
                    if f.child_folder_count > 0 {
                        stack.push((format!("{GRAPH}/me/mailFolders/{}/childFolders?$top=100", f.id), path.clone()));
                    }
                    out.push(Folder { raw: f.id, path, selectable: true });
                }
                next = page.next;
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Messages d'un dossier (identifiants et indicateurs), toutes pages.
    pub fn messages(&mut self, folder_id: &str) -> Result<Vec<(String, MessageMeta)>, Error> {
        let mut out = vec![];
        let mut next = Some(format!("{GRAPH}/me/mailFolders/{folder_id}/messages?$select=id,receivedDateTime,isRead,isDraft,flag&$top={PAGE}"));
        while let Some(u) = next.take() {
            let page = parse_messages(&self.get_json(&u)?)?;
            out.extend(page.items);
            next = page.next;
        }
        Ok(out)
    }

    /// Message complet dans son format d'origine (RFC 5322 / MIME).
    pub fn mime(&mut self, id: &str) -> Result<Vec<u8>, Error> {
        let resp = self.get(&format!("{GRAPH}/me/messages/{id}/$value"))?;
        let mut buf = vec![];
        std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).map_err(|e| Error::Network(e.to_string()))?;
        Ok(buf)
    }
}

// ── Analyse des réponses (pures) ─────────────────────────────────────────────

pub fn parse_me(json: &str) -> Result<String, Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Me {
        mail: Option<String>,
        user_principal_name: Option<String>,
    }
    let me: Me = serde_json::from_str(json).map_err(|e| Error::Protocol(e.to_string()))?;
    me.mail.filter(|m| !m.is_empty()).or(me.user_principal_name).ok_or_else(|| Error::Protocol("adresse absente".into()))
}

pub struct Page<T> {
    pub items: Vec<T>,
    pub next: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphFolder {
    pub id: String,
    pub display_name: String,
    #[serde(default)]
    pub child_folder_count: u32,
}

pub fn parse_folders(json: &str) -> Result<Page<GraphFolder>, Error> {
    #[derive(Deserialize)]
    struct P {
        value: Vec<GraphFolder>,
        #[serde(rename = "@odata.nextLink")]
        next: Option<String>,
    }
    let p: P = serde_json::from_str(json).map_err(|e| Error::Protocol(e.to_string()))?;
    Ok(Page { items: p.value, next: p.next })
}

pub fn parse_messages(json: &str) -> Result<Page<(String, MessageMeta)>, Error> {
    #[derive(Deserialize)]
    struct FlagJson {
        #[serde(rename = "flagStatus")]
        status: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct M {
        id: String,
        received_date_time: Option<String>,
        #[serde(default)]
        is_read: bool,
        #[serde(default)]
        is_draft: bool,
        flag: Option<FlagJson>,
    }
    #[derive(Deserialize)]
    struct P {
        value: Vec<M>,
        #[serde(rename = "@odata.nextLink")]
        next: Option<String>,
    }
    let p: P = serde_json::from_str(json).map_err(|e| Error::Protocol(e.to_string()))?;
    let items = p
        .value
        .into_iter()
        .map(|m| {
            let date = m.received_date_time.as_deref().and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok()).map(|d| d.timestamp());
            let flagged = m.flag.and_then(|f| f.status).map(|s| s == "flagged").unwrap_or(false);
            let meta = MessageMeta { flags: Flags { seen: m.is_read, flagged, draft: m.is_draft, ..Flags::default() }, internal_date: date };
            (m.id, meta)
        })
        .collect();
    Ok(Page { items, next: p.next })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_responses() {
        let (p, t) = parse_token(r#"{"token_type":"Bearer","access_token":"A","refresh_token":"R","expires_in":3600}"#).unwrap();
        assert_eq!(p, Poll::Done);
        let t = t.unwrap();
        assert_eq!((t.access.as_str(), t.refresh.as_str()), ("A", "R"));
        assert_eq!(parse_token(r#"{"error":"authorization_pending","error_description":"x"}"#).unwrap().0, Poll::Pending);
        assert_eq!(parse_token(r#"{"error":"slow_down"}"#).unwrap().0, Poll::SlowDown);
        assert!(matches!(parse_token(r#"{"error":"expired_token"}"#), Err(Error::Expired)));
        assert!(matches!(parse_token(r#"{"error":"authorization_declined"}"#), Err(Error::Declined)));
        assert!(matches!(parse_token(r#"{"error":"invalid_client","error_description":"AADSTS700016: Application not found\r\nTrace"}"#), Err(Error::Refused(m)) if m == "invalid_client : AADSTS700016: Application not found"));
    }

    #[test]
    fn device_code_and_profile() {
        let d: DeviceCode = serde_json::from_str(r#"{"user_code":"ABCD-EFGH","device_code":"xyz","verification_uri":"https://microsoft.com/devicelogin","expires_in":900,"interval":5,"message":"..."}"#).unwrap();
        assert_eq!((d.user_code.as_str(), d.interval, d.expires_in), ("ABCD-EFGH", 5, 900));
        assert_eq!(parse_me(r#"{"mail":null,"userPrincipalName":"marie@outlook.com"}"#).unwrap(), "marie@outlook.com");
        assert_eq!(parse_me(r#"{"mail":"m@example.org","userPrincipalName":"x"}"#).unwrap(), "m@example.org");
    }

    #[test]
    fn folders_and_messages_pages() {
        let f = parse_folders(r#"{"value":[{"id":"AAA","displayName":"Boîte de réception","childFolderCount":2,"totalItemCount":10}],"@odata.nextLink":"https://graph.microsoft.com/v1.0/next"}"#).unwrap();
        assert_eq!(f.items[0].display_name, "Boîte de réception");
        assert_eq!(f.items[0].child_folder_count, 2);
        assert!(f.next.is_some());
        let m = parse_messages(r#"{"value":[{"id":"M1","receivedDateTime":"2024-11-15T09:05:00Z","isRead":true,"isDraft":false,"flag":{"flagStatus":"flagged"}},{"id":"M2"}]}"#).unwrap();
        assert_eq!(m.items.len(), 2);
        assert!(m.items[0].1.flags.seen && m.items[0].1.flags.flagged);
        assert_eq!(m.items[0].1.internal_date, Some(1731661500));
        assert!(!m.items[1].1.flags.seen && m.items[1].1.internal_date.is_none());
        assert!(m.next.is_none());
    }

    /// Réseau réel : `cargo test -- --ignored`. Un identifiant inconnu est refusé par
    /// Microsoft avec une explication lisible (et non une erreur de transport).
    #[test]
    #[ignore]
    fn microsoft_rejects_an_unknown_application() {
        match start_login("00000000-0000-0000-0000-000000000000") {
            Err(Error::Refused(m)) => assert!(m.contains("AADSTS") || m.contains("invalid"), "{m}"),
            other => panic!("réponse inattendue : {other:?}"),
        }
    }

    #[test]
    fn graph_errors_are_explained() {
        assert_eq!(refusal(r#"{"error":{"code":"ErrorAccessDenied","message":"Access is denied."}}"#), "ErrorAccessDenied : Access is denied.");
        assert_eq!(start_login(" "), Err(Error::NoClientId));
    }
}
