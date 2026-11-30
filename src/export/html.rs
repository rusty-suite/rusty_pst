//! Archive HTML : la boîte se consulte dans n'importe quel navigateur, sans programme de
//! messagerie. `index.html` liste les dossiers ; chaque dossier a sa liste de messages ;
//! chaque message a sa page (en-têtes, corps, pièces jointes) et son `.eml` d'origine.
//!
//! Sécurité : le corps HTML d'un message est affiché dans un cadre isolé (`sandbox`, sans
//! scripts) avec une politique de contenu qui interdit tout chargement extérieur. Aucun
//! script ne s'exécute, aucune image distante (pixel de suivi) n'est chargée.

use super::summary::summarize;
use super::{folder_dir, safe_name, MessageMeta, Writer};
use std::path::{Path, PathBuf};

const STYLE: &str = "body{font-family:system-ui,Segoe UI,sans-serif;margin:24px;color:#111827;background:#f9fafb}a{color:#2563eb}table{border-collapse:collapse;width:100%;background:#fff}th,td{text-align:left;padding:6px 10px;border-bottom:1px solid #e5e7eb;vertical-align:top}th{background:#f3f4f6}.meta td:first-child{color:#6b7280;width:110px}iframe{width:100%;height:70vh;border:1px solid #e5e7eb;background:#fff}pre{white-space:pre-wrap;background:#fff;padding:12px;border:1px solid #e5e7eb}";

/// Échappement HTML (texte et attributs).
pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Segment d'URL relative (espaces, accents… encodés).
fn url(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn page(title: &str, body: &str) -> String {
    format!("<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>{STYLE}</style></head><body>{body}</body></html>", esc(title))
}

/// Une ligne de la liste d'un dossier.
struct Entry {
    file: String,
    date: String,
    from: String,
    subject: String,
    attachments: usize,
}

pub struct HtmlWriter {
    root: PathBuf,
    dir: PathBuf,
    path: Vec<String>,
    entries: Vec<Entry>,
    /// Dossiers terminés : (hiérarchie, nombre de messages).
    folders: Vec<(Vec<String>, usize)>,
}

impl HtmlWriter {
    pub fn new(root: &Path) -> Self {
        HtmlWriter { root: root.to_path_buf(), dir: root.to_path_buf(), path: vec![], entries: vec![], folders: vec![] }
    }

    /// Lien relatif d'un dossier depuis la racine.
    fn folder_link(path: &[String]) -> String {
        path.iter().map(|p| url(&safe_name(p, 120))).collect::<Vec<_>>().join("/")
    }

    fn close_folder(&mut self) -> std::io::Result<()> {
        if self.path.is_empty() {
            return Ok(());
        }
        let up = "../".repeat(self.path.len());
        let mut rows = String::new();
        for e in &self.entries {
            let clip = if e.attachments > 0 { format!(" 📎 {}", e.attachments) } else { String::new() };
            rows.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td><a href=\"{}\">{}</a>{clip}</td></tr>",
                esc(&e.date.replace('T', " ").chars().take(16).collect::<String>()),
                esc(&e.from),
                url(&e.file),
                esc(if e.subject.is_empty() { "(sans objet)" } else { &e.subject })
            ));
        }
        let title = self.path.join(" / ");
        let body = format!("<p><a href=\"{up}index.html\">⬑ Index</a></p><h1>{}</h1><table><tr><th>Date</th><th>De</th><th>Sujet</th></tr>{rows}</table>", esc(&title));
        std::fs::write(self.dir.join("index.html"), page(&title, &body))?;
        self.folders.push((self.path.clone(), self.entries.len()));
        self.entries.clear();
        Ok(())
    }
}

impl Writer for HtmlWriter {
    fn begin_folder(&mut self, path: &[String]) -> std::io::Result<()> {
        self.close_folder()?;
        self.path = path.to_vec();
        self.dir = folder_dir(&self.root, path);
        std::fs::create_dir_all(&self.dir)
    }

    fn write_message(&mut self, raw: &[u8], meta: &MessageMeta) -> std::io::Result<()> {
        let n = self.entries.len() + 1;
        let stem = format!("{n:05}");
        let s = summarize(raw, meta.internal_date);
        // Original intact, à côté de la page.
        std::fs::write(self.dir.join(format!("{stem}.eml")), raw)?;
        let mut attach = String::new();
        if !s.attachments.is_empty() {
            let files = self.dir.join(format!("{stem}_files"));
            std::fs::create_dir_all(&files)?;
            attach.push_str("<h3>Pièces jointes</h3><ul>");
            for (i, a) in s.attachments.iter().enumerate() {
                // Préfixe numéroté : deux pièces jointes de même nom restent distinctes.
                let name = format!("{:02} {}", i + 1, safe_name(&a.name, 100));
                std::fs::write(files.join(&name), &a.data)?;
                attach.push_str(&format!("<li><a href=\"{}/{}\">{}</a> ({} o)</li>", url(&format!("{stem}_files")), url(&name), esc(&a.name), a.data.len()));
            }
            attach.push_str("</ul>");
        }
        let content = match (&s.html, &s.text) {
            (Some(h), _) => {
                // Cadre isolé : pas de scripts, aucun chargement extérieur (images cid/data seules).
                let doc = format!("<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src data: cid:; style-src 'unsafe-inline'\">{h}");
                format!("<iframe sandbox srcdoc=\"{}\"></iframe>", esc(&doc))
            }
            (None, Some(t)) => format!("<pre>{}</pre>", esc(t)),
            (None, None) => String::new(),
        };
        let meta_rows: String = [("De", &s.from), ("À", &s.to), ("Copie", &s.cc), ("Date", &s.date)]
            .iter()
            .filter(|(_, v)| !v.is_empty())
            .map(|(k, v)| format!("<tr><td>{k}</td><td>{}</td></tr>", esc(v)))
            .collect();
        let body = format!(
            "<p><a href=\"index.html\">⬑ {}</a> · <a href=\"{stem}.eml\">message d'origine (.eml)</a></p><h1>{}</h1><table class=\"meta\">{meta_rows}</table>{attach}<h3>Message</h3>{content}",
            esc(&self.path.join(" / ")),
            esc(&s.subject)
        );
        std::fs::write(self.dir.join(format!("{stem}.html")), page(&s.subject, &body))?;
        self.entries.push(Entry { file: format!("{stem}.html"), date: s.date, from: s.from, subject: s.subject, attachments: s.attachments.len() });
        Ok(())
    }

    fn finish(&mut self) -> std::io::Result<()> {
        self.close_folder()?;
        let mut rows = String::new();
        for (path, n) in &self.folders {
            let indent = "&nbsp;".repeat(4 * path.len().saturating_sub(1));
            rows.push_str(&format!("<tr><td>{indent}<a href=\"{}/index.html\">{}</a></td><td>{n}</td></tr>", Self::folder_link(path), esc(path.last().map(String::as_str).unwrap_or(""))));
        }
        let body = format!("<h1>Archive de messagerie</h1><table><tr><th>Dossier</th><th>Messages</th></tr>{rows}</table>");
        std::fs::create_dir_all(&self.root)?;
        std::fs::write(self.root.join("index.html"), page("Archive", &body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::tests::{temp, MSG};

    #[test]
    fn builds_a_browsable_archive() {
        let root = temp("html");
        let mut w = HtmlWriter::new(&root);
        w.begin_folder(&["INBOX".into()]).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.begin_folder(&["INBOX".into(), "Projets 2024".into()]).unwrap();
        w.write_message(MSG, &MessageMeta::default()).unwrap();
        w.finish().unwrap();
        let index = std::fs::read_to_string(root.join("index.html")).unwrap();
        assert!(index.contains("INBOX/Projets%202024/index.html"));
        let msg = std::fs::read_to_string(root.join("INBOX").join("00001.html")).unwrap();
        assert!(msg.contains("00001.eml"));
        assert_eq!(std::fs::read(root.join("INBOX").join("00001.eml")).unwrap(), MSG);
        assert!(root.join("INBOX").join("Projets 2024").join("index.html").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn html_bodies_are_isolated() {
        let raw = b"Subject: s\r\nContent-Type: text/html\r\n\r\n<script>alert(1)</script><img src=\"https://suivi.example/p.gif\">";
        let root = temp("html_iso");
        let mut w = HtmlWriter::new(&root);
        w.begin_folder(&["INBOX".into()]).unwrap();
        w.write_message(raw, &MessageMeta::default()).unwrap();
        let page = std::fs::read_to_string(root.join("INBOX").join("00001.html")).unwrap();
        assert!(page.contains("<iframe sandbox srcdoc="));
        assert!(page.contains("default-src &#39;none&#39;"));
        // Le script n'apparaît qu'échappé, jamais comme balise active de la page.
        assert!(!page.contains("<script>"));
        let _ = std::fs::remove_dir_all(root);
    }
}
