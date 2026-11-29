//! Reconstruction d'un message RFC 5322 à partir de propriétés MAPI déjà décodées.
//!
//! Un PST/OST ne contient pas les messages tels que le serveur les a livrés mais des
//! propriétés MAPI (sujet, destinataires, corps, pièces jointes...). Ce module, sans accès
//! au fichier, en refait un message MIME :
//! - les en-têtes de transport d'origine (PR_TRANSPORT_MESSAGE_HEADERS : Received,
//!   DKIM, References...) sont conservés tels quels quand ils existent, car ils sont plus
//!   fidèles que ce qu'on reconstruit ;
//! - la structure MIME (texte, HTML, pièces jointes) est toujours refaite par
//!   `mail-builder` : les en-têtes `Content-*` d'origine décrivent le message tel que
//!   Outlook l'a reçu, pas le corps que l'on réécrit, et seraient donc faux.
//!
//! Fonctions pures : testables sans fichier Outlook.

use crate::export::Flags;
use mail_builder::headers::address::Address as BuilderAddress;
use mail_builder::headers::content_type::ContentType;
use mail_builder::MessageBuilder;

/// En-têtes qui décrivent le corps et doivent donc venir de la reconstruction.
const BODY_HEADERS: [&str; 6] = [
    "mime-version",
    "content-type",
    "content-transfer-encoding",
    "content-disposition",
    "content-length",
    "content-id",
];
/// En-têtes de la reconstruction qui remplacent ceux d'origine (structure MIME).
const REBUILT_BODY_HEADERS: [&str; 3] = ["mime-version", "content-type", "content-transfer-encoding"];
/// En-têtes repris de la reconstruction quand les en-têtes de transport en manquent.
const FILL_HEADERS: [&str; 5] = ["date", "message-id", "from", "to", "subject"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attachment {
    pub filename: String,
    pub content_type: String,
    /// Identifiant de contenu : la pièce est alors affichée dans le corps HTML.
    pub cid: Option<String>,
    pub data: Vec<u8>,
}

/// Un message tel que le lisent les propriétés MAPI.
#[derive(Clone, Debug, Default)]
pub struct MapiMessage {
    pub subject: Option<String>,
    pub transport_headers: Option<String>,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    /// Date d'envoi (secondes Unix).
    pub sent: Option<i64>,
    /// Date de réception (secondes Unix).
    pub received: Option<i64>,
    pub message_id: Option<String>,
    pub in_reply_to: Option<String>,
    pub text: Option<String>,
    pub html: Option<String>,
    pub attachments: Vec<Attachment>,
    pub flags: Flags,
}

/// Type MIME d'après l'extension, pour les pièces jointes sans type enregistré.
pub fn guess_mime(filename: &str) -> &'static str {
    let ext = filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "pdf" => "application/pdf",
        "txt" | "log" => "text/plain",
        "htm" | "html" => "text/html",
        "csv" => "text/csv",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "ics" => "text/calendar",
        "eml" => "message/rfc822",
        _ => "application/octet-stream",
    }
}

/// Identifiant de message sans chevrons (le constructeur les ajoute).
fn bare_id(id: &str) -> &str {
    id.trim().trim_start_matches('<').trim_end_matches('>')
}

fn builder_address(a: &Address) -> BuilderAddress<'_> {
    BuilderAddress::new_address(a.name.as_deref().filter(|n| !n.is_empty()), a.email.as_str())
}

fn address_list(list: &[Address]) -> BuilderAddress<'_> {
    BuilderAddress::new_list(list.iter().map(builder_address).collect())
}

/// Construit le message complet (CRLF, 7 bits ou base64 selon le contenu).
pub fn build(msg: &MapiMessage) -> std::io::Result<Vec<u8>> {
    let mut b = MessageBuilder::new();
    if let Some(from) = &msg.from {
        b = b.from(builder_address(from));
    }
    if !msg.to.is_empty() {
        b = b.to(address_list(&msg.to));
    }
    if !msg.cc.is_empty() {
        b = b.cc(address_list(&msg.cc));
    }
    if !msg.bcc.is_empty() {
        b = b.bcc(address_list(&msg.bcc));
    }
    if let Some(s) = msg.subject.as_deref() {
        b = b.subject(s);
    }
    if let Some(t) = msg.sent {
        b = b.date(t);
    }
    if let Some(id) = msg.message_id.as_deref().map(bare_id).filter(|s| !s.is_empty()) {
        b = b.message_id(id);
    }
    if let Some(id) = msg.in_reply_to.as_deref().map(bare_id).filter(|s| !s.is_empty()) {
        b = b.in_reply_to(id);
    }
    // Texte seul, HTML seul ou les deux (multipart/alternative géré par le constructeur).
    // Un message sans corps garde un corps texte vide : le format reste valide.
    let text = msg.text.as_deref().filter(|t| !t.is_empty());
    let html = msg.html.as_deref().filter(|h| !h.is_empty());
    b = match (text, html) {
        (Some(t), Some(h)) => b.text_body(t).html_body(h),
        (Some(t), None) => b.text_body(t),
        (None, Some(h)) => b.html_body(h),
        (None, None) => b.text_body(""),
    };
    for a in &msg.attachments {
        let ct = ContentType::new(a.content_type.clone());
        match a.cid.as_deref().filter(|c| html.is_some() && !c.is_empty()) {
            Some(cid) => b = b.inline(ct, cid.trim_matches(['<', '>']).to_string(), a.data.as_slice()),
            None => {
                let name = if a.filename.is_empty() { "attachment" } else { a.filename.as_str() };
                b = b.attachment(ct, name.to_string(), a.data.as_slice())
            }
        }
    }
    let built = b.write_to_vec()?;
    let (generated, body) = split_headers(&built);
    Ok(match msg.transport_headers.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        Some(original) => merge_with_transport(original, &generated, body, msg),
        None => {
            let mut out = Vec::with_capacity(built.len());
            for (name, raw) in &generated {
                // Le constructeur invente une date « maintenant » : mieux vaut aucune date qu'une fausse.
                if name == "date" && msg.sent.is_none() {
                    continue;
                }
                out.extend_from_slice(raw);
            }
            out.extend_from_slice(b"\r\n");
            out.extend_from_slice(body);
            out
        }
    })
}

/// En-têtes d'origine (sans ceux du corps) + en-têtes MIME reconstruits + corps reconstruit.
fn merge_with_transport(original: &str, generated: &[(String, Vec<u8>)], body: &[u8], msg: &MapiMessage) -> Vec<u8> {
    let normalized = original.replace("\r\n", "\n").replace('\n', "\r\n");
    let block = format!("{normalized}\r\n\r\n");
    let (kept, _) = split_headers(block.as_bytes());
    let mut out = Vec::new();
    for (name, raw) in &kept {
        if !BODY_HEADERS.contains(&name.as_str()) {
            out.extend_from_slice(raw);
        }
    }
    for (name, raw) in generated {
        let rebuilt = REBUILT_BODY_HEADERS.contains(&name.as_str());
        let missing = FILL_HEADERS.contains(&name.as_str())
            && !kept.iter().any(|(k, _)| k == name)
            && !(name == "date" && msg.sent.is_none());
        if rebuilt || missing {
            out.extend_from_slice(raw);
        }
    }
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(body);
    out
}

/// Sépare un message en blocs d'en-tête (nom en minuscules, texte brut avec ses lignes de
/// continuation et son CRLF final) et corps.
pub fn split_headers(raw: &[u8]) -> (Vec<(String, Vec<u8>)>, &[u8]) {
    let mut headers: Vec<(String, Vec<u8>)> = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let end = raw[pos..].windows(2).position(|w| w == b"\r\n").map_or(raw.len(), |i| pos + i + 2);
        let line = &raw[pos..end];
        pos = end;
        if line == b"\r\n" {
            break;
        }
        if line.first().is_some_and(|c| *c == b' ' || *c == b'\t') {
            if let Some((_, last)) = headers.last_mut() {
                last.extend_from_slice(line);
            }
            continue;
        }
        let name = line.iter().position(|c| *c == b':').map(|i| String::from_utf8_lossy(&line[..i]).trim().to_ascii_lowercase());
        // Une ligne sans « : » n'est pas un en-tête : on l'écarte plutôt que de casser le message.
        if let Some(name) = name {
            let mut owned = line.to_vec();
            if !owned.ends_with(b"\r\n") {
                owned.extend_from_slice(b"\r\n");
            }
            headers.push((name, owned));
        }
    }
    (headers, &raw[pos.min(raw.len())..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailparse::MailHeaderMap;

    fn addr(name: &str, email: &str) -> Address {
        Address { name: (!name.is_empty()).then(|| name.to_string()), email: email.into() }
    }

    fn base() -> MapiMessage {
        MapiMessage {
            subject: Some("Réunion à 14 h — été".into()),
            from: Some(addr("Marie Dupont", "marie@example.org")),
            to: vec![addr("", "paul@example.org"), addr("Zoé", "zoe@example.org")],
            cc: vec![addr("Chef", "chef@example.org")],
            sent: Some(1_700_000_000),
            message_id: Some("<abc123@example.org>".into()),
            text: Some("Bonjour,\nÀ tout à l'heure".into()),
            ..Default::default()
        }
    }

    #[test]
    fn headers_and_encoded_subject() {
        let raw = build(&base()).unwrap();
        let mail = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(mail.headers.get_first_value("Subject").unwrap(), "Réunion à 14 h — été");
        assert!(mail.headers.get_first_value("From").unwrap().contains("marie@example.org"));
        assert!(mail.headers.get_first_value("To").unwrap().contains("zoe@example.org"));
        assert!(mail.headers.get_first_value("Cc").unwrap().contains("chef@example.org"));
        assert_eq!(mail.headers.get_first_value("Message-ID").unwrap(), "<abc123@example.org>");
        assert!(mail.headers.get_first_value("Date").unwrap().contains("14 Nov 2023"));
        // L'en-tête brut reste en ASCII : le sujet est encodé en mots MIME.
        let (headers, _) = split_headers(&raw);
        assert!(headers.iter().all(|(_, h)| h.is_ascii()));
        assert!(mail.get_body().unwrap().contains("À tout à l'heure"));
    }

    #[test]
    fn no_invented_date() {
        let raw = build(&MapiMessage { sent: None, ..base() }).unwrap();
        let mail = mailparse::parse_mail(&raw).unwrap();
        assert!(mail.headers.get_first_value("Date").is_none());
    }

    #[test]
    fn text_and_html_alternative() {
        let msg = MapiMessage { html: Some("<p>Bonjour <b>é</b></p>".into()), ..base() };
        let raw = build(&msg).unwrap();
        let mail = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(mail.ctype.mimetype, "multipart/alternative");
        let types: Vec<&str> = mail.subparts.iter().map(|p| p.ctype.mimetype.as_str()).collect();
        assert_eq!(types, ["text/plain", "text/html"]);
        assert!(mail.subparts[1].get_body().unwrap().contains("<b>é</b>"));
    }

    fn leaves(p: &mailparse::ParsedMail, out: &mut Vec<(String, Vec<u8>, Option<String>)>) {
        if p.subparts.is_empty() {
            out.push((p.ctype.mimetype.clone(), p.get_body_raw().unwrap(), p.headers.get_first_value("Content-ID")));
        }
        p.subparts.iter().for_each(|s| leaves(s, out));
    }

    #[test]
    fn attachments_are_base64_and_inline_images_get_a_cid() {
        let msg = MapiMessage {
            html: Some("<img src=\"cid:logo@x\">".into()),
            attachments: vec![
                Attachment { filename: "reçu été.pdf".into(), content_type: "application/pdf".into(), cid: None, data: vec![0, 1, 2, 255, 254] },
                Attachment { filename: "logo.png".into(), content_type: "image/png".into(), cid: Some("<logo@x>".into()), data: vec![9; 10] },
            ],
            ..base()
        };
        let raw = build(&msg).unwrap();
        let mail = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(mail.ctype.mimetype, "multipart/mixed");
        let mut found = Vec::new();
        leaves(&mail, &mut found);
        assert!(found.iter().any(|(t, d, _)| t == "application/pdf" && d == &[0, 1, 2, 255, 254]));
        assert!(found.iter().any(|(t, d, cid)| t == "image/png" && d.len() == 10 && cid.as_deref() == Some("<logo@x>")));
    }

    #[test]
    fn transport_headers_are_kept_and_body_headers_replaced() {
        let msg = MapiMessage {
            transport_headers: Some(
                "Received: from mx.example.org by mail.example.org\r\n\twith ESMTP\r\nFrom: Marie <marie@example.org>\r\nSubject: Original\r\nDate: Tue, 14 Nov 2023 22:13:20 +0000\r\nMessage-ID: <orig@example.org>\r\nContent-Type: text/html; charset=\"windows-1252\"\r\nContent-Transfer-Encoding: quoted-printable\r\nMIME-Version: 1.0\r\nX-Custom: oui".into(),
            ),
            ..base()
        };
        let raw = build(&msg).unwrap();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.starts_with("Received: from mx.example.org by mail.example.org\r\n\twith ESMTP\r\n"));
        let mail = mailparse::parse_mail(&raw).unwrap();
        assert_eq!(mail.headers.get_first_value("X-Custom").unwrap(), "oui");
        assert_eq!(mail.headers.get_first_value("Subject").unwrap(), "Original");
        assert_eq!(mail.headers.get_first_value("Message-ID").unwrap(), "<orig@example.org>");
        // Un seul Content-Type, celui du corps reconstruit (pas le windows-1252 d'origine).
        assert_eq!(mail.headers.get_all_values("Content-Type").len(), 1);
        assert!(!text.contains("windows-1252"));
        assert_eq!(mail.headers.get_all_values("MIME-Version").len(), 1);
        // Les en-têtes absents des en-têtes de transport sont complétés.
        assert!(mail.headers.get_first_value("To").is_some());
        assert!(mail.get_body().unwrap().contains("tout à l'heure"));
    }

    #[test]
    fn split_headers_handles_folding_and_garbage() {
        let (h, body) = split_headers(b"A: 1\r\n 2\r\nnot a header\r\nB: x\r\n\r\ncorps");
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].1, b"A: 1\r\n 2\r\n");
        assert_eq!(body, b"corps");
    }

    #[test]
    fn mime_is_guessed_from_extension() {
        assert_eq!(guess_mime("Facture.PDF"), "application/pdf");
        assert_eq!(guess_mime("x.inconnu"), "application/octet-stream");
    }
}
