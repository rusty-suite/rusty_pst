//! Comptes : ajout (fournisseurs courants pré-remplis), mot de passe de session,
//! connexion et lecture des dossiers.

use super::PRESETS;
use crate::app::{Account, App, SavedAccount};
use crate::imap::Server;
use crate::sources::{self, Kind};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui) {
    ui.label(Text::Caption.rich(app.lang.t("accounts.intro")).color(tk::TEXT_SECONDARY));
    ui_kit::banner(ui, Tone::Info, &app.lang.t("accounts.privacy"), Some(&app.lang.t("accounts.privacy_text")));

    let lang = app.lang.clone();
    detected_sources(app, ui);
    super::microsoft::section(app, ui);
    let mut remove = None;
    for (i, acc) in app.accounts.iter_mut().enumerate() {
        ui_kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(Text::Heading.rich(&acc.saved.label).color(tk::TEXT_PRIMARY));
                    let s = &acc.saved.server;
                    let detail = match &acc.local {
                        Some(l) => l.path.display().to_string(),
                        None => format!("{} · {}:{}", s.user, s.host, s.port),
                    };
                    ui.label(Text::Caption.rich(detail).color(tk::TEXT_SECONDARY));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("accounts.remove")).clicked() {
                        remove = Some(i);
                    }
                });
            });
        });
    }
    if let Some(i) = remove {
        app.accounts.remove(i);
        app.save_settings();
    }

    // ── Ajout d'un compte ───────────────────────────────────────────────────────
    ui.label(Text::Overline.rich(lang.t("accounts.add_title")).color(tk::TEXT_SECONDARY));
    ui_kit::card(ui, |ui| {
        let names: Vec<String> = PRESETS
            .iter()
            .map(|(name, _, _)| if name.is_empty() { lang.t("accounts.preset_other") } else { name.to_string() })
            .collect();
        let before = app.form.preset;
        ui_kit::setting_row(ui, &lang.t("accounts.provider"), Some(&lang.t(PRESETS[app.form.preset].2)), |ui| {
            ui_kit::select(ui, "preset", &mut app.form.preset, &names);
        });
        if app.form.preset != before {
            let (name, host, _) = PRESETS[app.form.preset];
            app.form.host = host.to_string();
            if app.form.label.is_empty() || PRESETS.iter().any(|(n, _, _)| *n == app.form.label) {
                app.form.label = name.to_string();
            }
        }
        // Protocole : IMAP (dossiers) ou POP3 (boîte de réception seule).
        let protocols = [lang.t("accounts.imap"), lang.t("accounts.pop3")];
        let mut proto = app.form.pop3 as usize;
        ui_kit::setting_row(ui, &lang.t("accounts.protocol"), Some(&lang.t(if app.form.pop3 { "accounts.pop3_help" } else { "accounts.imap_help" })), |ui| {
            if ui_kit::select(ui, "protocol", &mut proto, &protocols) {
                app.form.pop3 = proto == 1;
                // Port habituel du protocole, s'il n'a pas été changé à la main.
                if app.form.port == "993" || app.form.port == "995" || app.form.port.is_empty() {
                    app.form.port = if app.form.pop3 { crate::pop3::PORT.to_string() } else { "993".into() };
                }
            }
        });
        TextField { label: Some(&lang.t("accounts.label")), hint: Some(&lang.t("accounts.label_hint")), ..Default::default() }
            .show(ui, &mut app.form.label);
        TextField { label: Some(&lang.t("accounts.user")), hint: Some(&lang.t("accounts.user_hint")), ..Default::default() }
            .show(ui, &mut app.form.user);
        ui.horizontal(|ui| {
            let w = ui.available_width();
            TextField { label: Some(&lang.t("accounts.host")), mono: true, width: Some(w * 0.7), ..Default::default() }
                .show(ui, &mut app.form.host);
            TextField { label: Some(&lang.t("accounts.port")), mono: true, width: Some(w * 0.25), ..Default::default() }
                .show(ui, &mut app.form.port);
        });
        ui.label(Text::Caption.rich(lang.t("accounts.tls_only")).color(tk::TEXT_MUTED));
        let port = app.form.port.trim().parse::<u16>().ok();
        let valid = !app.form.user.trim().is_empty() && !app.form.host.trim().is_empty() && port.is_some();
        if ui_kit::button_enabled(ui, valid, &lang.t("accounts.add"), ButtonKind::Primary).clicked() {
            let label = if app.form.label.trim().is_empty() { app.form.user.trim().to_string() } else { app.form.label.trim().to_string() };
            let saved = SavedAccount {
                label,
                server: Server { host: app.form.host.trim().to_string(), port: port.unwrap_or(993), user: app.form.user.trim().to_string() },
                microsoft: false,
                pop3: app.form.pop3,
            };
            app.accounts.push(Account::new(saved));
            app.form = crate::app::NewAccount::default();
            app.save_settings();
        }
    });
}

/// Programmes de messagerie de cet ordinateur (Outlook classique, nouvel Outlook,
/// Thunderbird) : une carte par programme (symbole, nom, nombre de profils) ; un clic
/// l'ouvre et montre les adresses à récupérer, chacune ajoutable comme compte IMAP.
fn detected_sources(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.horizontal(|ui| {
        ui.label(Text::Overline.rich(lang.t("sources.title")).color(tk::TEXT_SECONDARY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui_kit::button_enabled(ui, app.detection.is_some(), &lang.t("sources.rescan"), ButtonKind::Quiet).clicked() {
                app.rescan_sources();
            }
        });
    });
    // Recherche en cours : animation bien visible (le registre et les dossiers peuvent
    // prendre quelques secondes), puis statut final gardé un instant (charte, animations).
    let now = ui.input(|i| i.time);
    let Some(det) = app.detection.clone() else {
        ui_kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                rusty_ui::rusty_logo::ui::logo(ui, &mut app.scan_logo, 40.0);
                ui.vertical(|ui| {
                    ui.label(Text::BodyStrong.rich(lang.t("sources.scanning")).color(tk::TEXT_PRIMARY));
                    ui.label(Text::Caption.rich(lang.t("sources.scanning_text")).color(tk::TEXT_SECONDARY));
                });
            });
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        return;
    };
    if app.scan_logo.showing(now) {
        ui.horizontal(|ui| {
            rusty_ui::rusty_logo::ui::logo(ui, &mut app.scan_logo, 20.0);
            ui.label(Text::Caption.rich(lang.t("sources.scan_done")).color(tk::TEXT_SECONDARY));
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
    }
    if det.apps.is_empty() {
        ui_kit::banner(ui, Tone::Info, &lang.t("sources.none"), Some(&lang.t("sources.none_text")));
        return;
    }
    let mut add: Option<String> = None;
    for acc in &det.apps {
        let id = ui.make_persistent_id(("mail_app", acc.app.key()));
        ui_kit::card(ui, |ui| {
            let ctx = ui.ctx().clone();
            let state = egui::collapsing_header::CollapsingState::load_with_default_open(&ctx, id, false);
            let mut clicked = false;
            let header = state.show_header(ui, |ui| {
                ui.label(ui_kit::icons::rich(app_icon(acc.app), 22.0).color(tk::TEXT_PRIMARY));
                ui.vertical(|ui| {
                    ui.label(Text::BodyStrong.rich(lang.t(acc.app.key())).color(tk::TEXT_PRIMARY));
                    let counts = format!(
                        "{} · {}",
                        lang.tf("sources.app_profiles", &[("count", &acc.profiles.len().to_string())]),
                        lang.tf("sources.app_addresses", &[("count", &acc.address_count().to_string())])
                    );
                    ui.label(Text::Caption.rich(counts).color(tk::TEXT_SECONDARY));
                });
                // Toute la ligne d'en-tête (symbole, nom, nombres) ouvre / ferme la carte.
                let r = ui.interact(ui.min_rect(), id.with("toggle"), egui::Sense::click());
                clicked = r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
            });
            header.body(|ui| {
                if acc.address_count() == 0 {
                    ui.label(Text::Caption.rich(lang.t("sources.no_readable")).color(tk::TEXT_MUTED));
                }
                for prof in &acc.profiles {
                    if !prof.name.is_empty() {
                        ui.label(Text::Label.rich(lang.tf("sources.profile", &[("name", &prof.name)])).color(tk::TEXT_SECONDARY));
                    }
                    for addr in &prof.addresses {
                        let known = app.accounts.iter().any(|a| a.saved.server.user.eq_ignore_ascii_case(addr));
                        ui.horizontal(|ui| {
                            ui.label(Text::Body.rich(addr).color(tk::TEXT_PRIMARY));
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if known {
                                    ui.label(Text::Caption.rich(lang.t("sources.already")).color(tk::SUCCESS));
                                } else if ui_kit::button(ui, &lang.t("sources.add"), ButtonKind::Secondary).clicked() {
                                    add = Some(addr.clone());
                                }
                            });
                        });
                    }
                }
                // Outlook classique : ses fichiers de données locaux.
                if acc.app == crate::mail_apps::MailApp::OutlookClassic && !det.files.is_empty() {
                    ui_kit::row_separator(ui);
                    local_files(ui, &lang, &det);
                }
            });
            // Bascule appliquée après le dessin (prise en compte à l'image suivante).
            if clicked {
                let mut st = egui::collapsing_header::CollapsingState::load_with_default_open(&ctx, id, false);
                st.set_open(!st.is_open());
                st.store(&ctx);
            }
        });
    }
    if let Some(addr) = add {
        // Pré-remplit le formulaire d'ajout (fournisseur deviné d'après le domaine).
        let preset = super::preset_for_address(&addr);
        app.form.preset = preset;
        app.form.host = PRESETS[preset].1.to_string();
        app.form.label = addr.clone();
        app.form.user = addr;
    }
}

/// Fichiers OST / PST d'Outlook classique trouvés sur le disque.
fn local_files(ui: &mut egui::Ui, lang: &crate::lang::Lang, det: &sources::Detection) {
    ui.label(Text::Caption.rich(lang.t("sources.files_text")).color(tk::TEXT_SECONDARY));
    for f in &det.files {
        let name = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let kind = match f.kind {
            Kind::Ost => lang.t("sources.kind_ost"),
            Kind::Pst => lang.t("sources.kind_pst"),
        };
        let date = f.modified.and_then(|t| chrono::DateTime::from_timestamp(t, 0)).map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| "?".into());
        let who = f.address.clone().unwrap_or_else(|| lang.t("sources.no_address"));
        ui.vertical(|ui| {
            ui.label(Text::BodyStrong.rich(&who).color(tk::TEXT_PRIMARY));
            ui.label(Text::Caption.rich(format!("{name} · {kind}")).color(tk::TEXT_SECONDARY));
            let detail = lang.tf("sources.size_date", &[("size", &sources::human_size(f.size)), ("date", &date)]);
            ui.label(Text::Caption.rich(detail).color(tk::TEXT_MUTED));
        });
    }
    if det.files.iter().any(|f| f.kind == Kind::Pst) {
        ui.label(Text::Caption.rich(lang.t("sources.pst_help")).color(tk::TEXT_MUTED));
    }
}

/// Symbole d'un programme de messagerie (jeu Phosphor de la charte).
fn app_icon(app: crate::mail_apps::MailApp) -> &'static str {
    use crate::mail_apps::MailApp;
    use ui_kit::icons::phosphor as ph;
    match app {
        MailApp::OutlookClassic | MailApp::NewOutlook => ph::MICROSOFT_OUTLOOK_LOGO,
        MailApp::Thunderbird => ph::BIRD,
    }
}
