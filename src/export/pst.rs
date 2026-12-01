//! PST (Outlook) : un fichier `.pst` Unicode par boîte, dossiers et sous-dossiers reproduits.
//!
//! L'écriture du format (spécification MS-PST) est faite par la crate `outlook-pst-rw`
//! (licence MIT, Rust pur) ; ce module ne fait que convertir chaque message brut
//! (RFC 5322) en message MAPI : sujet, expéditeur, destinataires À / Cc / Cci, texte et
//! HTML, pièces jointes (images intégrées `cid:` comprises), identifiant et date.
//!
//! Les messages sont mis en tampon et écrits par lots : la crate reconstruit ses index
//! une fois par lot, ce qui est bien plus rapide qu'un message à la fois.
//!
//! Limites de la crate, indiquées dans l'aide du format :
//! - les messages sont marqués « lus » (l'état lu / non lu n'est pas encore enregistrable) ;
//! - un dossier vide n'est pas créé (un dossier naît avec son premier message).

use super::{MessageMeta, Writer};
use mailparse::{MailAddr, MailHeaderMap, ParsedMail};
use pst_writer::{UnicodePstAttachment, UnicodePstBatchMessage, UnicodePstFile, UnicodePstMessage, UnicodePstRecipient, UnicodePstRecipientType};
use std::path::{Path, PathBuf};

/// Messages par lot (compromis entre la mémoire utilisée et le nombre de reconstructions d'index).
const BATCH_MESSAGES: usize = 500;
/// Taille maximale d'un lot (pièces jointes comprises).
const BATCH_BYTES: usize = 64 * 1024 * 1024;
/// Écart entre l'époque FILETIME (1601-01-01) et l'époque Unix, en secondes.
const FILETIME_UNIX_OFFSET: i64 = 11_644_473_600;

pub struct PstWriter {
    file: PathBuf,
    /// Nom affiché par Outlook à la racine du fichier (nom de la boîte).
    store_name: String,
    folder: Vec<String>,
    pending: Vec<PstMessage>,
    pending_bytes: usize,
    created: bool,
}

/// Message converti, propriétaire de ses données en attendant l'écriture du lot.
#[derive(Debug, Default)]
pub struct PstMessage {
    pub subject: String,
    pub sender_name: String,
    pub sender_email: String,
    pub recipients: Vec<(String, String, UnicodePstRecipientType)>,
    pub body: String,
    pub html: Option<String>,
    pub message_id: String,
    /// FILETIME (intervalles de 100 ns depuis 1601).
    pub delivery_time: i64,
    pub attachments: Vec<PstAttachment>,
}

#[derive(Debug, Default)]
pub struct PstAttachment {
    pub filename: String,
    pub mime_type: String,
    pub content_id: Option<String>,
    pub data: Vec<u8>,
}

impl PstMessage {
    fn size(&self) -> usize {
        self.body.len() + self.html.as_ref().map_or(0, String::len) + self.attachments.iter().map(|a| a.data.len()).sum::<usize>()
    }
}

impl PstWriter {
    /// `root` est le dossier de la boîte : le fichier est `root/<nom de la boîte>.pst`.
    pub fn new(root: &Path) -> Self {
        let store_name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "rusty_pst".into());
        Self {
            file: root.join(format!("{}.pst", super::safe_name(&store_name, 120))),
            store_name,
            folder: Vec::new(),
            pending: Vec::new(),
            pending_bytes: 0,
            created: false,
        }
    }

    /// Écrit le lot en attente dans le dossier courant.
    fn flush(&mut self) -> std::io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let messages = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        let folder: Vec<&str> = self.folder.iter().map(String::as_str).collect();

        // Vues empruntées attendues par la crate (destinataires et pièces jointes d'abord,
        // pour qu'ils vivent aussi longtemps que le lot).
        let recipients: Vec<Vec<UnicodePstRecipient>> = messages
            .iter()
            .map(|m| m.recipients.iter().map(|(name, email, kind)| UnicodePstRecipient { name, email, recipient_type: *kind }).collect())
            .collect();
        let attachments: Vec<Vec<UnicodePstAttachment>> = messages
            .iter()
            .map(|m| {
                m.attachments
                    .iter()
                    .map(|a| UnicodePstAttachment { filename: &a.filename, mime_type: &a.mime_type, content_id: a.content_id.as_deref(), data: &a.data })
                    .collect()
            })
            .collect();
        let batch: Vec<UnicodePstBatchMessage> = messages
            .iter()
            .zip(&recipients)
            .zip(&attachments)
            .map(|((m, r), a)| UnicodePstBatchMessage {
                message: UnicodePstMessage {
                    subject: &m.subject,
                    sender_name: &m.sender_name,
                    sender_email: &m.sender_email,
                    recipients: r,
                    body: &m.body,
                    html_body: m.html.as_deref(),
                    message_id: &m.message_id,
                    delivery_time: m.delivery_time,
                },
                attachments: a,
            })
            .collect();

        let mut rest = batch.as_slice();
        if !self.created {
            // La crate crée le fichier avec un premier message : le reste suit par lot.
            if let Some(parent) = self.file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let first = &rest[0];
            drop(UnicodePstFile::create_in_folder_with_attachments(&self.file, &folder, &first.message, first.attachments)?);
            drop(UnicodePstFile::set_store_display_name(&self.file, &self.store_name)?);
            self.created = true;
            rest = &rest[1..];
        }
        if !rest.is_empty() {
            drop(UnicodePstFile::append_many_in_folder_with_attachments(&self.file, &folder, rest)?);
        }
        Ok(())
    }
}

impl Writer for PstWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.flush()?;
        self.folder = path.to_vec();
        Ok(())
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        let message = convert(raw, meta);
        self.pending_bytes += message.size();
        self.pending.push(message);
        if self.pending.len() >= BATCH_MESSAGES || self.pending_bytes >= BATCH_BYTES {
            self.flush()?;
        }
        Ok(())
    }

    fn finish(&mut self) -> std::io::Result<()> {
        self.flush()
    }
}

/// Convertit un message brut en message PST. Un message illisible reste exporté : ses
/// octets d'origine sont joints en `.eml` pour ne rien perdre.
pub fn convert(raw: &[u8], meta: &MessageMeta) -> PstMessage {
    let unix_time = |secs: i64| (secs + FILETIME_UNIX_OFFSET) * 10_000_000;
    let fallback_time = unix_time(meta.internal_date.unwrap_or(0));
    let Ok(mail) = mailparse::parse_mail(raw) else {
        return PstMessage {
            subject: super::subject_of(raw),
            delivery_time: fallback_time,
            attachments: vec![PstAttachment { filename: "message.eml".into(), mime_type: "message/rfc822".into(), content_id: None, data: raw.to_vec() }],
            ..PstMessage::default()
        };
    };
    let headers = &mail.headers;
    let mut out = PstMessage {
        subject: headers.get_first_value("Subject").unwrap_or_default(),
        message_id: headers.get_first_value("Message-ID").unwrap_or_default().trim().to_string(),
        // Date de réception du serveur d'abord (celle qu'Outlook trie), sinon l'en-tête Date.
        delivery_time: meta
            .internal_date
            .or_else(|| headers.get_first_value("Date").and_then(|d| mailparse::dateparse(&d).ok()))
            .map(unix_time)
            .unwrap_or(fallback_time),
        ..PstMessage::default()
    };
    if let Some((name, email)) = addresses(headers, "From").into_iter().next() {
        out.sender_name = if name.is_empty() { email.clone() } else { name };
        out.sender_email = email;
    }
    for (header, kind) in [("To", UnicodePstRecipientType::To), ("Cc", UnicodePstRecipientType::Cc), ("Bcc", UnicodePstRecipientType::Bcc)] {
        out.recipients.extend(addresses(headers, header).into_iter().map(|(n, e)| (if n.is_empty() { e.clone() } else { n }, e, kind)));
    }
    collect_parts(&mail, &mut out);
    if out.body.is_empty() {
        if let Some(html) = &out.html {
            out.body = html_to_text(html);
        }
    }
    out
}

/// Adresses d'un en-tête (groupes dépliés), en (nom, adresse).
fn addresses(headers: &[mailparse::MailHeader], name: &str) -> Vec<(String, String)> {
    let Some(header) = headers.get_first_header(name) else { return Vec::new() };
    let Ok(list) = mailparse::addrparse_header(header) else { return Vec::new() };
    let mut out = Vec::new();
    for addr in list.iter() {
        match addr {
            MailAddr::Single(s) => out.push((s.display_name.clone().unwrap_or_default(), s.addr.clone())),
            MailAddr::Group(g) => out.extend(g.addrs.iter().map(|s| (s.display_name.clone().unwrap_or_default(), s.addr.clone()))),
        }
    }
    out
}

/// Parcourt l'arbre MIME : premier texte et premier HTML comme corps, le reste en pièces jointes.
fn collect_parts(part: &ParsedMail, out: &mut PstMessage) {
    let mime = part.ctype.mimetype.to_ascii_lowercase();
    // Un message joint (transféré) reste un fichier .eml : on ne l'ouvre pas.
    if !part.subparts.is_empty() && mime != "message/rfc822" {
        for sub in &part.subparts {
            collect_parts(sub, out);
        }
        return;
    }
    let disposition = part.get_content_disposition();
    let filename = disposition.params.get("filename").or_else(|| part.ctype.params.get("name")).cloned();
    let is_attachment = disposition.disposition == mailparse::DispositionType::Attachment || filename.is_some();
    if !is_attachment {
        if mime == "text/plain" && out.body.is_empty() {
            out.body = part.get_body().unwrap_or_default();
            return;
        }
        if mime == "text/html" && out.html.is_none() {
            out.html = part.get_body().ok();
            return;
        }
    }
    let content_id = part
        .headers
        .get_first_value("Content-ID")
        .map(|c| c.trim().trim_start_matches('<').trim_end_matches('>').to_string())
        .filter(|c| !c.is_empty());
    let data = part.get_body_raw().unwrap_or_default();
    let filename = filename.unwrap_or_else(|| {
        let ext = match mime.as_str() {
            "message/rfc822" => "eml",
            "text/plain" => "txt",
            "text/html" => "html",
            m => m.rsplit('/').next().unwrap_or("bin"),
        };
        format!("piece-{}.{ext}", out.attachments.len() + 1)
    });
    out.attachments.push(PstAttachment { filename, mime_type: mime, content_id, data });
}

/// Texte brut de secours tiré du HTML (Outlook affiche le HTML ; ce texte sert à la
/// recherche et aux lecteurs qui n'ont pas le HTML).
fn html_to_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len() / 2);
    let mut in_tag = false;
    let mut tag = String::new();
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                tag.clear();
            }
            '>' if in_tag => {
                in_tag = false;
                let t = tag.trim_start_matches('/').split([' ', '/']).next().unwrap_or("").to_ascii_lowercase();
                if matches!(t.as_str(), "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4") {
                    out.push('\n');
                }
            }
            _ if in_tag => tag.push(c),
            _ => out.push(c),
        }
    }
    out.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::temp;

    const MULTIPART: &[u8] = b"From: \"Marie Dupont\" <marie@example.org>\r\nTo: Zoe <zoe@example.org>, b@example.org\r\nCc: chef@example.org\r\nSubject: =?UTF-8?Q?R=C3=A9union?=\r\nMessage-ID: <m1@example.org>\r\nDate: Tue, 14 Nov 2023 22:13:20 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n--b1\r\nContent-Type: multipart/alternative; boundary=\"b2\"\r\n\r\n--b2\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBonjour \xc3\xa0 tous\r\n--b2\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Bonjour <b>\xc3\xa0 tous</b><img src=\"cid:logo1\"></p>\r\n--b2--\r\n--b1\r\nContent-Type: image/png\r\nContent-ID: <logo1>\r\nContent-Transfer-Encoding: base64\r\n\r\niVBORw0K\r\n--b1\r\nContent-Type: application/pdf; name=\"re\xc3\xa7u.pdf\"\r\nContent-Disposition: attachment; filename=\"recu.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQ=\r\n--b1--\r\n";

    #[test]
    fn mime_message_is_converted() {
        let m = convert(MULTIPART, &MessageMeta::default());
        assert_eq!(m.subject, "Réunion");
        assert_eq!((m.sender_name.as_str(), m.sender_email.as_str()), ("Marie Dupont", "marie@example.org"));
        assert_eq!(m.recipients.len(), 3);
        assert_eq!(m.recipients[1].0, "b@example.org");
        assert_eq!(m.recipients[2].2, UnicodePstRecipientType::Cc);
        assert_eq!(m.body.trim(), "Bonjour à tous");
        assert!(m.html.as_deref().unwrap().contains("<b>"));
        assert_eq!(m.message_id, "<m1@example.org>");
        assert_eq!(m.delivery_time, (1_700_000_000 + FILETIME_UNIX_OFFSET) * 10_000_000);
        assert_eq!(m.attachments.len(), 2);
        assert_eq!(m.attachments[0].content_id.as_deref(), Some("logo1"));
        assert_eq!(m.attachments[1].filename, "recu.pdf");
        assert_eq!(m.attachments[1].data, b"%PDF-1.4");
    }

    #[test]
    fn html_only_gets_a_text_body() {
        assert_eq!(html_to_text("<p>a&amp;b</p><br/>c"), "a&b\n\nc");
    }

    /// Export complet puis relecture par le lecteur PST du programme.
    #[test]
    fn pst_file_is_written_and_read_back() {
        let root = temp("pst_writer").join("Boite test");
        let mut w = PstWriter::new(&root);
        let meta = MessageMeta { internal_date: Some(1_700_000_000), ..MessageMeta::default() };
        w.begin_folder(&["INBOX".into()]).unwrap();
        w.write_message(MULTIPART, &meta).unwrap();
        w.write_message(crate::export::tests::MSG, &meta).unwrap();
        w.begin_folder(&["Archives".into(), "2024".into()]).unwrap();
        w.write_message(MULTIPART, &meta).unwrap();
        w.finish().unwrap();

        let file = root.join("Boite test.pst");
        let pst = crate::local::pst::LocalPst::open(&file).unwrap();
        let (folders, unreadable) = pst.folders().unwrap();
        assert_eq!(unreadable, 0);
        let inbox = folders.iter().find(|f| f.path.last().is_some_and(|p| p.eq_ignore_ascii_case("inbox"))).unwrap();
        assert_eq!(pst.items(inbox.id).unwrap().len(), 2);
        let archive = folders.iter().find(|f| f.path.ends_with(&["Archives".to_string(), "2024".to_string()])).unwrap();
        let items = pst.items(archive.id).unwrap();
        assert_eq!(items.len(), 1);
        let msg = pst.read(items[0].id).unwrap();
        assert_eq!(msg.subject.as_deref(), Some("Réunion"));
        assert_eq!(msg.attachments.len(), 2);
        let _ = std::fs::remove_dir_all(root.parent().unwrap());
    }
}
