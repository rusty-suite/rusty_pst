//! Résumé d'un message pour les formats « lisibles » (CSV, JSON, archive HTML) : en-têtes
//! décodés, date, taille, pièces jointes, corps texte et HTML.
//!
//! Le message brut n'est jamais modifié ; ce module ne fait que le lire (mailparse).

use mailparse::{DispositionType, MailHeaderMap, ParsedMail};

/// Pièce jointe : nom et contenu décodé.
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
}

/// Ce que l'on montre d'un message.
#[derive(Default)]
pub struct Summary {
    pub subject: String,
    pub from: String,
    pub to: String,
    pub cc: String,
    /// Date au format ISO 8601 (« 2024-11-15T09:05:00+01:00 »), vide si inconnue.
    pub date: String,
    pub size: usize,
    pub attachments: Vec<Attachment>,
    pub text: Option<String>,
    pub html: Option<String>,
}

impl Summary {
    pub fn attachment_names(&self) -> Vec<String> {
        self.attachments.iter().map(|a| a.name.clone()).collect()
    }
}

/// Lit un message. Un message mal formé donne un résumé partiel, jamais une erreur :
/// l'export continue.
pub fn summarize(raw: &[u8], internal_date: Option<i64>) -> Summary {
    let mut s = Summary { size: raw.len(), ..Summary::default() };
    let Ok(mail) = mailparse::parse_mail(raw) else {
        s.subject = super::subject_of(raw);
        return s;
    };
    let h = &mail.headers;
    s.subject = h.get_first_value("Subject").unwrap_or_default();
    s.from = h.get_first_value("From").unwrap_or_default();
    s.to = h.get_all_values("To").join(", ");
    s.cc = h.get_all_values("Cc").join(", ");
    // Date de l'en-tête, sinon date de réception du serveur.
    let header_date = h.get_first_value("Date").and_then(|d| mailparse::dateparse(&d).ok());
    s.date = header_date.or(internal_date).and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.to_rfc3339()).unwrap_or_default();
    walk(&mail, &mut s);
    s
}

/// Parcourt les parties : premier corps texte, premier corps HTML, pièces jointes.
fn walk(part: &ParsedMail, s: &mut Summary) {
    if !part.subparts.is_empty() {
        for p in &part.subparts {
            walk(p, s);
        }
        return;
    }
    let disp = part.get_content_disposition();
    let mime = part.ctype.mimetype.to_ascii_lowercase();
    let name = disp.params.get("filename").cloned().or_else(|| part.ctype.params.get("name").cloned());
    let is_attachment = disp.disposition == DispositionType::Attachment || (name.is_some() && !mime.starts_with("text/"));
    if is_attachment {
        if let Ok(data) = part.get_body_raw() {
            let name = name.unwrap_or_else(|| format!("piece-jointe-{}", s.attachments.len() + 1));
            s.attachments.push(Attachment { name, data });
        }
    } else if mime == "text/html" && s.html.is_none() {
        s.html = part.get_body().ok();
    } else if mime == "text/plain" && s.text.is_none() {
        s.text = part.get_body().ok();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MULTI: &[u8] = b"From: Marie <marie@example.org>\r\nTo: paul@example.org, luc@example.org\r\nCc: ana@example.org\r\nSubject: =?UTF-8?Q?R=C3=A9union?=\r\nDate: Fri, 15 Nov 2024 09:05:00 +0100\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: multipart/alternative; boundary=\"a\"\r\n\r\n--a\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nBonjour\r\n--a\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Bonjour</p>\r\n--a--\r\n--b\r\nContent-Type: application/pdf; name=\"ordre du jour.pdf\"\r\nContent-Disposition: attachment; filename=\"ordre du jour.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERg==\r\n--b--\r\n";

    #[test]
    fn reads_headers_bodies_and_attachments() {
        let s = summarize(MULTI, None);
        assert_eq!(s.subject, "Réunion");
        assert_eq!(s.from, "Marie <marie@example.org>");
        assert_eq!(s.to, "paul@example.org, luc@example.org");
        assert_eq!(s.cc, "ana@example.org");
        assert_eq!(s.date, "2024-11-15T08:05:00+00:00");
        assert_eq!(s.text.as_deref().map(str::trim), Some("Bonjour"));
        assert!(s.html.as_deref().unwrap().contains("<p>Bonjour</p>"));
        assert_eq!(s.attachment_names(), vec!["ordre du jour.pdf".to_string()]);
        assert_eq!(s.attachments[0].data, b"%PDF");
    }

    #[test]
    fn broken_message_still_gives_a_summary() {
        let s = summarize(b"Subject: x\r\n\r\nno mime", Some(0));
        assert_eq!(s.subject, "x");
        assert_eq!(s.date, "1970-01-01T00:00:00+00:00");
    }
}
