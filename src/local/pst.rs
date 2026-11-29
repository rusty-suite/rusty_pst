//! Lecture d'un fichier PST/OST (propriétés MAPI) avec la crate `outlook-pst-ost`.
//!
//! `outlook-pst-ost` est l'implémentation de Microsoft (`outlook-pst`, spécification
//! MS-PST) avec des correctifs pour de vrais fichiers et pour la disposition d'OST d'Outlook
//! 2013+ (pages de 4 Ko, blocs compressés). Tout est en Rust pur, lecture seule.
//!
//! Le parcours des dossiers (y compris la recherche de la racine d'un OST, qui n'a pas de
//! « IPM subtree » déclaré) suit la méthode de `pst-markdown` (même auteur des correctifs).
//! Ce module ne fait que lire et convertir en `MapiMessage` ; la fabrication du message
//! MIME est dans `mime.rs`.
//!
//! Un `LocalPst` n'est pas `Send` (la crate partage son état par `Rc`) : il doit être
//! ouvert et utilisé dans le même fil.

use super::mime::{self, Address, Attachment as MimeAttachment, MapiMessage};
use crate::export::Flags;
use outlook_pst::ltp::prop_context::PropertyValue;
use outlook_pst::ltp::table_context::TableContext;
use outlook_pst::messaging::attachment::{AnsiAttachment, Attachment, AttachmentData, AttachmentProperties, UnicodeAttachment};
use outlook_pst::messaging::folder::Folder;
use outlook_pst::messaging::message::{AnsiMessage, Message, UnicodeMessage};
use outlook_pst::messaging::store::{AnsiStore, EntryId, Store, UnicodeStore};
use outlook_pst::ndb::node_id::NodeId;
use outlook_pst::{AnsiPstFile, UnicodePstFile};
use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::rc::Rc;

// Identifiants de propriétés MAPI (PidTag...), voir MS-OXPROPS.
const MESSAGE_CLASS: u16 = 0x001A;
const SUBJECT: u16 = 0x0037;
const CLIENT_SUBMIT_TIME: u16 = 0x0039;
const SENT_REPRESENTING_NAME: u16 = 0x0042;
const TRANSPORT_HEADERS: u16 = 0x007D;
const SENT_REPRESENTING_EMAIL: u16 = 0x0065;
const SENDER_NAME: u16 = 0x0C1A;
const SENDER_ADDRTYPE: u16 = 0x0C1E;
const SENDER_EMAIL: u16 = 0x0C1F;
const RECIPIENT_TYPE: u16 = 0x0C15;
const DELIVERY_TIME: u16 = 0x0E06;
const MESSAGE_FLAGS: u16 = 0x0E07;
const BODY: u16 = 0x1000;
const HTML: u16 = 0x1013;
const INTERNET_MESSAGE_ID: u16 = 0x1035;
const IN_REPLY_TO: u16 = 0x1042;
const FLAG_STATUS: u16 = 0x1090;
const LAST_VERB: u16 = 0x1081;
const DISPLAY_NAME: u16 = 0x3001;
const ADDRTYPE: u16 = 0x3002;
const EMAIL_ADDRESS: u16 = 0x3003;
const CREATION_TIME: u16 = 0x3007;
const ATTACH_FILENAME: u16 = 0x3704;
const ATTACH_LONG_FILENAME: u16 = 0x3707;
const ATTACH_MIME_TAG: u16 = 0x370E;
const ATTACH_CONTENT_ID: u16 = 0x3712;
const SMTP_ADDRESS: u16 = 0x39FE;
const INTERNET_CPID: u16 = 0x3FDE;
const MESSAGE_CODEPAGE: u16 = 0x3FFD;
const SENDER_SMTP_ADDRESS: u16 = 0x5D01;
const SENT_REPRESENTING_SMTP_ADDRESS: u16 = 0x5D02;

const MSGFLAG_READ: i64 = 0x1;
const MSGFLAG_UNSENT: i64 = 0x8;
/// PR_FLAG_STATUS : message marqué d'un drapeau.
const FLAG_STATUS_FLAGGED: i64 = 2;
/// PR_LAST_VERB_EXECUTED : réponse (102, 103) ; transfert = 104.
const VERBS_REPLIED: [i64; 2] = [102, 103];

const RECIPIENT_TO: i64 = 1;
const RECIPIENT_CC: i64 = 2;
const RECIPIENT_BCC: i64 = 3;
/// Page de code supposée pour les chaînes 8 bits sans page déclarée.
const DEFAULT_CODE_PAGE: u32 = 1252;
/// Profondeur maximale de messages joints dans des messages joints (garde-fou).
const MAX_EMBEDDED_DEPTH: u8 = 4;

/// Disposition du fichier trouvée à l'ouverture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Outlook 97-2002.
    Ansi,
    /// Outlook 2003 et suivants (PST, et OST de même disposition).
    Unicode,
    /// OST d'Outlook 2013+ (pages de 4 Ko, blocs compressés).
    Unicode4k,
}

#[derive(Debug)]
pub enum ReadError {
    /// Pas un fichier PST/OST.
    NotPst,
    /// Version de fichier non gérée (le détail dit laquelle).
    Unsupported(String),
    /// Fichier ou élément illisible, endommagé ou chiffré.
    Io(String),
}

impl ReadError {
    /// Clé de langue et détail, comme les autres erreurs de l'application.
    pub fn key(&self) -> (&'static str, String) {
        match self {
            ReadError::NotPst => ("error.not_pst", String::new()),
            ReadError::Unsupported(v) => ("error.pst_unsupported", v.clone()),
            ReadError::Io(e) => ("error.pst_read", e.clone()),
        }
    }
}

impl From<std::io::Error> for ReadError {
    fn from(e: std::io::Error) -> Self {
        ReadError::Io(e.to_string())
    }
}

/// Un dossier du fichier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalFolder {
    /// Identifiant de nœud (stable dans le fichier).
    pub id: u32,
    /// Hiérarchie depuis la racine de la boîte (ex. `["Boîte de réception", "Projets"]`).
    pub path: Vec<String>,
    /// Nombre d'éléments listés par le dossier (courrier ou non).
    pub items: u32,
}

/// Un élément listé par un dossier, avant lecture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRef {
    pub id: u32,
    pub class: Option<String>,
}

enum Concrete {
    Unicode(Rc<UnicodeStore>),
    Ansi(Rc<AnsiStore>),
}

/// Fichier PST/OST ouvert.
pub struct LocalPst {
    store: Rc<dyn Store>,
    concrete: Concrete,
    pub layout: Layout,
}

impl LocalPst {
    pub fn open(path: &Path) -> Result<Self, ReadError> {
        let mut header = [0u8; 12];
        let mut f = std::fs::File::open(path)?;
        if f.read_exact(&mut header).is_err() || &header[..4] != b"!BDN" {
            return Err(ReadError::NotPst);
        }
        drop(f);
        let version = u16::from_le_bytes([header[10], header[11]]);
        match version {
            14 | 15 => {
                let s = AnsiStore::read(Rc::new(AnsiPstFile::open(path)?))?;
                Ok(Self { store: s.clone(), concrete: Concrete::Ansi(s), layout: Layout::Ansi })
            }
            23 | 36 => {
                let s = UnicodeStore::read(Rc::new(UnicodePstFile::open(path)?))?;
                let layout = if version == 36 { Layout::Unicode4k } else { Layout::Unicode };
                Ok(Self { store: s.clone(), concrete: Concrete::Unicode(s), layout })
            }
            other => Err(ReadError::Unsupported(format!("version {other}"))),
        }
    }

    fn entry_id(&self, node: u32) -> Result<EntryId, ReadError> {
        Ok(self.store.properties().make_entry_id(NodeId::from(node))?)
    }

    fn open_folder(&self, node: u32) -> Result<Rc<dyn Folder>, ReadError> {
        Ok(self.store.open_folder(&self.entry_id(node)?)?)
    }

    fn top_folder(&self) -> Result<Rc<dyn Folder>, ReadError> {
        match self.store.properties().ipm_sub_tree_entry_id() {
            Ok(entry_id) => Ok(self.store.open_folder(&entry_id)?),
            Err(_) => self.ost_top_folder(),
        }
    }

    /// Un OST ne nomme pas son « IPM subtree » : sa racine contient « Root - Public » et
    /// « Root - Mailbox », chacun avec un `IPM_SUBTREE` ; on prend le premier qui a des
    /// dossiers (celui de la boîte), sinon la racine elle-même.
    fn ost_top_folder(&self) -> Result<Rc<dyn Folder>, ReadError> {
        const NID_ROOT_FOLDER: u32 = 0x122;
        let root = self.open_folder(NID_ROOT_FOLDER)?;
        for top in self.subfolders(root.as_ref()) {
            for folder in self.subfolders(top.as_ref()) {
                let name = folder.properties().display_name().unwrap_or_default();
                let has_folders = folder.hierarchy_table().is_some_and(|t| t.rows_matrix().next().is_some());
                if name.trim_end_matches('\0') == "IPM_SUBTREE" && has_folders {
                    return Ok(folder);
                }
            }
        }
        Ok(root)
    }

    fn subfolders(&self, folder: &dyn Folder) -> Vec<Rc<dyn Folder>> {
        let Some(table) = folder.hierarchy_table() else { return Vec::new() };
        table.rows_matrix().filter_map(|row| self.open_folder(u32::from(row.id())).ok()).collect()
    }

    /// Tous les dossiers sous la racine de la boîte, en profondeur d'abord (ordre de la
    /// table). Un dossier illisible est ignoré et compté dans le second résultat.
    pub fn folders(&self) -> Result<(Vec<LocalFolder>, usize), ReadError> {
        let top = self.top_folder()?;
        let mut out = Vec::new();
        let mut unreadable = 0;
        // Pile : le dernier sous-dossier empilé en premier pour garder l'ordre de la table.
        let mut stack: Vec<(Rc<dyn Folder>, Vec<String>)> = vec![(top, Vec::new())];
        while let Some((folder, path)) = stack.pop() {
            if !path.is_empty() {
                let items = folder.contents_table().map_or(0, |t| t.rows_matrix().count() as u32);
                out.push(LocalFolder { id: u32::from(folder.properties().node_id()), path: path.clone(), items });
            }
            let Some(table) = folder.hierarchy_table() else { continue };
            let mut children = Vec::new();
            for row in table.rows_matrix() {
                match self.open_folder(u32::from(row.id())) {
                    Ok(sub) => {
                        let name = sub.properties().display_name().unwrap_or_default();
                        let mut p = path.clone();
                        p.push(name.trim_end_matches('\0').to_string());
                        children.push((sub, p));
                    }
                    Err(_) => unreadable += 1,
                }
            }
            stack.extend(children.into_iter().rev());
        }
        Ok((out, unreadable))
    }

    /// Éléments d'un dossier (identifiant et classe de message).
    pub fn items(&self, folder: u32) -> Result<Vec<ItemRef>, ReadError> {
        let folder = self.open_folder(folder)?;
        let Some(table) = folder.contents_table() else { return Ok(Vec::new()) };
        let mut errors = Vec::new();
        let rows = table_rows(table.as_ref(), &[MESSAGE_CLASS, MESSAGE_CODEPAGE], &mut errors);
        Ok(rows
            .into_iter()
            .map(|(id, values)| {
                let cp = code_page(values.get(&MESSAGE_CODEPAGE), None);
                ItemRef { id, class: string(values.get(&MESSAGE_CLASS), cp).filter(|c| !c.is_empty()) }
            })
            .collect())
    }

    /// Lit un message et ses pièces jointes.
    pub fn read(&self, id: u32) -> Result<MapiMessage, ReadError> {
        let entry = self.entry_id(id)?;
        // Les pièces jointes se lisent avec les types concrets de la crate (Unicode ou ANSI),
        // d'où cette macro plutôt qu'une fonction générique.
        macro_rules! read_with {
            ($store:expr, $msg:ident, $att:ident) => {{
                let message = $msg::read($store.clone(), &entry, None)?;
                let mut attachments = Vec::new();
                if let Some(table) = message.attachment_table() {
                    let mut errors = Vec::new();
                    for (node, _) in table_rows(table.as_ref(), &[], &mut errors) {
                        // Une pièce illisible ne doit pas faire perdre le message entier.
                        if let Ok(a) = $att::read(message.clone(), NodeId::from(node), None) {
                            if let Some(att) = attachment_of(a.properties(), a.data(), 0) {
                                attachments.push(att);
                            }
                        }
                    }
                }
                Ok(to_mapi(message.as_ref(), attachments))
            }};
        }
        match &self.concrete {
            Concrete::Unicode(s) => read_with!(s, UnicodeMessage, UnicodeAttachment),
            Concrete::Ansi(s) => read_with!(s, AnsiMessage, AnsiAttachment),
        }
    }
}

type Row = (u32, HashMap<u16, PropertyValue>);

/// Lignes d'une table : identifiant et colonnes demandées (toutes si `wanted` est vide).
/// Une ligne illisible est écartée et son erreur ajoutée à `errors`.
fn table_rows(table: &dyn TableContext, wanted: &[u16], errors: &mut Vec<String>) -> Vec<Row> {
    let context = table.context();
    let columns: Vec<_> =
        context.columns().iter().enumerate().filter(|(_, c)| wanted.is_empty() || wanted.contains(&c.prop_id())).collect();
    let mut out = Vec::new();
    for row in table.rows_matrix() {
        let id = u32::from(row.id());
        let values = match row.columns(context) {
            Ok(v) => v,
            Err(e) => {
                errors.push(e.to_string());
                continue;
            }
        };
        let mut found = HashMap::new();
        for (index, column) in &columns {
            if let Some(Some(value)) = values.get(*index) {
                if let Ok(value) = table.read_column(value, column.prop_type()) {
                    found.insert(column.prop_id(), value);
                }
            }
        }
        out.push((id, found));
    }
    out
}

// ── Conversion des valeurs MAPI ────────────────────────────────────────────────

/// Étiquette WHATWG d'une page de code Windows (`None` : inconnue, on lira du 1252).
pub fn codepage_label(cp: u32) -> Option<String> {
    Some(match cp {
        65001 | 20127 => "utf-8".into(),
        874 => "windows-874".into(),
        932 => "shift_jis".into(),
        936 => "gbk".into(),
        949 => "euc-kr".into(),
        950 => "big5".into(),
        1250..=1258 => format!("windows-{cp}"),
        10000 => "macintosh".into(),
        20866 => "koi8-r".into(),
        21866 => "koi8-u".into(),
        28591..=28599 => format!("iso-8859-{}", cp - 28590),
        28603 => "iso-8859-13".into(),
        28605 => "iso-8859-15".into(),
        50220..=50222 => "iso-2022-jp".into(),
        51932 => "euc-jp".into(),
        51949 => "euc-kr".into(),
        54936 => "gb18030".into(),
        _ => return None,
    })
}

/// Octets d'une page de code Windows en texte (1252 pour une page inconnue).
pub fn decode(bytes: &[u8], cp: u32) -> String {
    let enc = codepage_label(cp)
        .and_then(|l| encoding_rs::Encoding::for_label(l.as_bytes()))
        .unwrap_or(encoding_rs::WINDOWS_1252);
    enc.decode(bytes).0.into_owned()
}

fn string(value: Option<&PropertyValue>, cp: u32) -> Option<String> {
    let text = match value? {
        PropertyValue::Unicode(v) => String::from_utf16_lossy(v.buffer()),
        PropertyValue::String8(v) => decode(v.buffer(), cp),
        _ => return None,
    };
    Some(text.trim_end_matches('\0').to_string())
}

/// Texte non vide et sans espaces de bord.
fn text(value: Option<&PropertyValue>, cp: u32) -> Option<String> {
    string(value, cp).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Sujet : Outlook peut préfixer « \u{1} + longueur du préfixe » (marqueur de normalisation).
fn subject(value: Option<&PropertyValue>, cp: u32) -> Option<String> {
    let s = string(value, cp)?;
    let mut chars = s.chars();
    let s = if chars.next() == Some('\u{1}') {
        chars.next();
        chars.as_str().to_string()
    } else {
        s
    };
    let s = s.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn integer(value: Option<&PropertyValue>) -> Option<i64> {
    match value? {
        PropertyValue::Integer16(v) => Some(i64::from(*v)),
        PropertyValue::Integer32(v) => Some(i64::from(*v)),
        PropertyValue::Integer64(v) => Some(*v),
        _ => None,
    }
}

fn binary(value: Option<&PropertyValue>) -> Option<&[u8]> {
    match value? {
        PropertyValue::Binary(v) => Some(v.buffer()),
        _ => None,
    }
}

/// FILETIME (100 ns depuis 1601) en secondes Unix.
pub fn filetime_to_unix(filetime: i64) -> i64 {
    const UNIX_EPOCH_FILETIME_SECONDS: i64 = 11_644_473_600;
    filetime.div_euclid(10_000_000) - UNIX_EPOCH_FILETIME_SECONDS
}

fn time(value: Option<&PropertyValue>) -> Option<i64> {
    match value? {
        PropertyValue::Time(ft) if *ft > 0 => Some(filetime_to_unix(*ft)),
        _ => None,
    }
}

fn code_page(primary: Option<&PropertyValue>, secondary: Option<&PropertyValue>) -> u32 {
    integer(primary).or_else(|| integer(secondary)).filter(|c| *c > 0).map_or(DEFAULT_CODE_PAGE, |c| c as u32)
}

/// Adresse SMTP seulement si le type d'adresse l'est (sinon c'est un DN Exchange).
fn smtp(kind: Option<String>, address: Option<String>) -> Option<String> {
    kind.filter(|k| k.eq_ignore_ascii_case("SMTP")).and(address)
}

/// Adresse choisie parmi des candidats : la première avec « @ », sinon la première
/// (un DN Exchange n'est gardé que faute de mieux).
fn pick_address(name: Option<String>, candidates: Vec<Option<String>>) -> Option<Address> {
    let candidates: Vec<String> = candidates.into_iter().flatten().collect();
    let email = candidates.iter().find(|a| a.contains('@')).or(candidates.first()).cloned();
    let name = name.map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "));
    match (name, email) {
        (name, Some(email)) => Some(Address { name: name.filter(|n| *n != email), email }),
        (Some(name), None) => Some(Address { name: None, email: name }),
        (None, None) => None,
    }
}

/// Convertit un message MAPI (et ses pièces jointes déjà lues) en `MapiMessage`.
fn to_mapi(message: &dyn Message, attachments: Vec<MimeAttachment>) -> MapiMessage {
    let props = message.properties();
    let get = |id: u16| props.get(id);
    let cp = code_page(get(MESSAGE_CODEPAGE), get(INTERNET_CPID));
    let t = |id: u16| text(get(id), cp);

    let from = pick_address(
        t(SENDER_NAME).or_else(|| t(SENT_REPRESENTING_NAME)),
        vec![
            t(SENDER_SMTP_ADDRESS),
            t(SENT_REPRESENTING_SMTP_ADDRESS),
            smtp(t(SENDER_ADDRTYPE), t(SENDER_EMAIL)),
            t(SENT_REPRESENTING_EMAIL),
            t(SENDER_EMAIL),
        ],
    );
    let (mut to, mut cc, mut bcc) = (Vec::new(), Vec::new(), Vec::new());
    if let Some(table) = message.recipient_table() {
        let wanted = [RECIPIENT_TYPE, DISPLAY_NAME, ADDRTYPE, EMAIL_ADDRESS, SMTP_ADDRESS];
        for (_, v) in table_rows(table.as_ref(), &wanted, &mut Vec::new()) {
            let rt = |id: u16| text(v.get(&id), cp);
            let Some(addr) = pick_address(
                rt(DISPLAY_NAME),
                vec![rt(SMTP_ADDRESS), smtp(rt(ADDRTYPE), rt(EMAIL_ADDRESS)), rt(EMAIL_ADDRESS)],
            ) else {
                continue;
            };
            match integer(v.get(&RECIPIENT_TYPE)).map(|x| x & 0xF) {
                Some(RECIPIENT_TO) => to.push(addr),
                Some(RECIPIENT_CC) => cc.push(addr),
                Some(RECIPIENT_BCC) => bcc.push(addr),
                _ => {}
            }
        }
    }

    // PR_BODY est lu tel quel ; PR_HTML est de l'octet dans la page de code du message.
    let body = string(get(BODY), cp).filter(|b| !b.trim().is_empty());
    let html = match binary(get(HTML)) {
        Some(bytes) => Some(decode(bytes, cp)),
        None => string(get(HTML), cp),
    }
    .filter(|h| !h.trim().is_empty());

    let flags_value = integer(get(MESSAGE_FLAGS)).unwrap_or(0);
    let flags = Flags {
        seen: flags_value & MSGFLAG_READ != 0,
        draft: flags_value & MSGFLAG_UNSENT != 0,
        flagged: integer(get(FLAG_STATUS)) == Some(FLAG_STATUS_FLAGGED),
        answered: integer(get(LAST_VERB)).is_some_and(|v| VERBS_REPLIED.contains(&v)),
        deleted: false,
    };
    let sent = time(get(CLIENT_SUBMIT_TIME));
    let received = time(get(DELIVERY_TIME)).or(sent).or_else(|| time(get(CREATION_TIME)));
    MapiMessage {
        subject: subject(get(SUBJECT), cp),
        transport_headers: string(get(TRANSPORT_HEADERS), cp).filter(|h| !h.trim().is_empty()),
        from,
        to,
        cc,
        bcc,
        sent: sent.or(received),
        received,
        message_id: t(INTERNET_MESSAGE_ID),
        in_reply_to: t(IN_REPLY_TO),
        text: body,
        html,
        attachments,
        flags,
    }
}

/// Convertit une pièce jointe ; `None` si elle n'a pas de contenu lisible (pièce par
/// référence, objet OLE...). Un message joint devient un `.eml` (`message/rfc822`).
fn attachment_of(props: &AttachmentProperties, data: Option<&AttachmentData>, depth: u8) -> Option<MimeAttachment> {
    let cp = DEFAULT_CODE_PAGE;
    let name = text(props.get(ATTACH_LONG_FILENAME), cp).or_else(|| text(props.get(ATTACH_FILENAME), cp)).or_else(|| text(props.get(DISPLAY_NAME), cp));
    let cid = text(props.get(ATTACH_CONTENT_ID), cp);
    match data? {
        AttachmentData::Binary(b) => {
            let filename = name.unwrap_or_else(|| "attachment".into());
            let content_type = text(props.get(ATTACH_MIME_TAG), cp).unwrap_or_else(|| mime::guess_mime(&filename).into());
            Some(MimeAttachment { filename, content_type, cid, data: b.buffer().to_vec() })
        }
        AttachmentData::Message(embedded) if depth < MAX_EMBEDDED_DEPTH => {
            // Les pièces du message joint ne sont pas relues (leurs types concrets ne sont
            // pas accessibles ici) : le message joint garde ses en-têtes et son corps.
            let inner = to_mapi(embedded.as_ref(), Vec::new());
            let data = mime::build(&inner).ok()?;
            let base = name.or(inner.subject).unwrap_or_else(|| "message".into());
            Some(MimeAttachment { filename: format!("{base}.eml"), content_type: "message/rfc822".into(), cid: None, data })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_pages_are_decoded() {
        assert_eq!(decode(b"Caf\xe9", 1252), "Café");
        assert_eq!(decode(b"Caf\xc3\xa9", 65001), "Café");
        assert_eq!(decode(b"\xcf\xf0\xe8", 1251), "При");
        assert_eq!(decode(b"Caf\xe9", 0), "Café", "page inconnue : 1252");
        assert_eq!(decode(b"Caf\xe9", 28591), "Café");
    }

    #[test]
    fn filetime_is_converted_to_unix_seconds() {
        assert_eq!(filetime_to_unix(116_444_736_000_000_000), 0);
        // 2001-10-24T17:07:37Z
        assert_eq!(filetime_to_unix(126_484_168_570_000_000), 1_003_943_257);
    }

    #[test]
    fn address_choice_prefers_smtp_over_exchange_dn() {
        let a = pick_address(Some("Marie  Dupont".into()), vec![None, Some("/O=ORG/CN=MARIE".into()), Some("marie@example.org".into())]).unwrap();
        assert_eq!(a, Address { name: Some("Marie Dupont".into()), email: "marie@example.org".into() });
        // Sans adresse « @ », le DN est gardé faute de mieux ; sans rien, le nom sert d'adresse.
        let dn = pick_address(None, vec![Some("/O=ORG/CN=X".into())]).unwrap();
        assert_eq!(dn.email, "/O=ORG/CN=X");
        assert_eq!(pick_address(Some("Liste".into()), vec![None]).unwrap().email, "Liste");
        assert!(pick_address(None, vec![None]).is_none());
        assert_eq!(smtp(Some("EX".into()), Some("/o=x".into())), None);
        assert_eq!(smtp(Some("smtp".into()), Some("a@b.c".into())), Some("a@b.c".into()));
    }

    #[test]
    fn non_pst_files_are_rejected() {
        let path = std::env::temp_dir().join(format!("rusty_pst_notpst_{}.pst", std::process::id()));
        std::fs::write(&path, b"ceci n'est pas un PST du tout").unwrap();
        assert!(matches!(LocalPst::open(&path), Err(ReadError::NotPst)));
        let _ = std::fs::remove_file(path);
    }

    /// Fichier PST réel (créé par une crate d'écriture indépendante) lu de bout en bout :
    /// dossiers, destinataires, texte + HTML, pièce jointe, puis export MBOX.
    #[test]
    fn real_pst_is_read_end_to_end() {
        use pst_writer::{UnicodePstAttachment, UnicodePstFile, UnicodePstMessage, UnicodePstRecipient, UnicodePstRecipientType};
        let dir = crate::export::tests::temp("local_real_pst");
        let path = dir.join("test.pst");
        let recipients = [
            UnicodePstRecipient { name: "Zoé Martin", email: "zoe@example.org", recipient_type: UnicodePstRecipientType::To },
            UnicodePstRecipient { name: "Chef", email: "chef@example.org", recipient_type: UnicodePstRecipientType::Cc },
        ];
        let message = UnicodePstMessage {
            subject: "Réunion été",
            sender_name: "Marie Dupont",
            sender_email: "marie@example.org",
            recipients: &recipients,
            body: "Bonjour à tous",
            html_body: Some("<p>Bonjour <b>à tous</b></p>"),
            message_id: "<fixture-1@example.org>",
            delivery_time: 133_750_080_000_000_000,
        };
        let attachment = UnicodePstAttachment { filename: "reçu.pdf", mime_type: "application/pdf", content_id: None, data: b"%PDF-1.4 test" };
        drop(UnicodePstFile::create_with_attachments(&path, &message, &[attachment]).unwrap());
        drop(UnicodePstFile::append_in_folder(&path, &["Imported", "2026"], &UnicodePstMessage { subject: "Dans un sous-dossier", message_id: "<fixture-2@example.org>", ..message }).unwrap());

        let pst = LocalPst::open(&path).unwrap();
        assert_eq!(pst.layout, Layout::Unicode);
        let (folders, unreadable) = pst.folders().unwrap();
        assert_eq!(unreadable, 0);
        let paths: Vec<Vec<String>> = folders.iter().map(|f| f.path.clone()).collect();
        assert!(paths.iter().any(|p| p.last().map(String::as_str) == Some("Inbox")), "{paths:?}");
        assert!(paths.iter().any(|p| p.iter().map(String::as_str).collect::<Vec<_>>() == ["Imported", "2026"]), "{paths:?}");

        let inbox = folders.iter().find(|f| f.path.last().map(String::as_str) == Some("Inbox")).unwrap();
        let items = pst.items(inbox.id).unwrap();
        assert_eq!(items.len(), 1);
        let msg = pst.read(items[0].id).unwrap();
        assert_eq!(msg.subject.as_deref(), Some("Réunion été"));
        assert_eq!(msg.from.as_ref().map(|a| a.email.as_str()), Some("marie@example.org"));
        assert_eq!(msg.to.len(), 1);
        assert_eq!(msg.cc.len(), 1);
        assert!(msg.html.as_deref().unwrap().contains("<b>"));
        assert_eq!(msg.attachments.len(), 1);
        assert_eq!(msg.attachments[0].data, b"%PDF-1.4 test");

        // Même chemin que l'export réel : reconstruction MIME, puis relecture par un parseur indépendant.
        let raw = mime::build(&msg).unwrap();
        let parsed = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(parsed.ctype.mimetype, "multipart/mixed");
        use mailparse::MailHeaderMap;
        assert_eq!(parsed.headers.get_first_value("Subject").unwrap(), "Réunion été");

        let out = dir.join("out");
        let mut writer = crate::export::MboxWriter::new(&out);
        let selected = crate::local::to_folders(&folders);
        let (n, cancelled) = crate::local::export(&pst, &selected, &mut writer, &std::sync::atomic::AtomicBool::new(false), &mut |_| {});
        assert_eq!((n, cancelled), (2, false));
        let _ = std::fs::remove_dir_all(dir);
    }
}
