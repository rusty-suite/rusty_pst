//! Nouvel Outlook (Outlook.com, Microsoft 365) : guide sans connexion (fichier PST exporté
//! par Microsoft, ou Outlook classique), et en option avancée la connexion Microsoft
//! (identifiant d'application, fenêtre du code à saisir).

use crate::app::{App, REPOSITORY};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField, Tone};

/// Page d'export de la boîte d'Outlook.com (Paramètres > Général > Confidentialité et données).
const OUTLOOK_EXPORT_PAGE: &str = "https://outlook.live.com/mail/0/options/general/privacy";

/// Nouvel Outlook : guide sans connexion (fichier PST fourni par Microsoft, ou Outlook
/// classique), puis connexion Microsoft en option avancée.
pub fn section(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.label(Text::Overline.rich(lang.t("ms.title")).color(tk::TEXT_SECONDARY));
    ui_kit::card(ui, |ui| {
        ui.label(Text::BodyStrong.rich(lang.t("newol.title")).color(tk::TEXT_PRIMARY));
        ui.label(Text::Body.rich(lang.t("newol.intro")).color(tk::TEXT_SECONDARY));
        ui.add_space(tk::SPACE_2);
        // Voie 1 : export de la boîte par Outlook.com (fichier PST).
        ui.label(Text::Label.rich(lang.t("newol.way1")).color(tk::TEXT_PRIMARY));
        for k in ["newol.way1_1", "newol.way1_2", "newol.way1_3"] {
            ui.label(Text::Caption.rich(lang.t(k)).color(tk::TEXT_SECONDARY));
        }
        ui.horizontal_wrapped(|ui| {
            if ui_kit::button_icon(ui, ui_kit::icons::GLOBE, &lang.t("newol.open_export"), ButtonKind::Secondary).clicked() {
                ui_kit::open_path(OUTLOOK_EXPORT_PAGE);
            }
            if ui_kit::button_icon(ui, ui_kit::icons::FILE, &lang.t("newol.open_pst"), ButtonKind::Primary).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Outlook", &["pst", "ost"]).pick_file() {
                    app.add_local_file(path);
                    app.section = crate::app::Section::Export;
                }
            }
        });
        ui_kit::row_separator(ui);
        // Voie 2 : Outlook classique (fichier OST lu directement).
        ui.label(Text::Label.rich(lang.t("newol.way2")).color(tk::TEXT_PRIMARY));
        ui.label(Text::Caption.rich(lang.t("newol.way2_text")).color(tk::TEXT_SECONDARY));
    });
    // Option avancée : connexion Microsoft (enregistrement d'application nécessaire).
    egui::CollapsingHeader::new(Text::Label.rich(lang.t("ms.advanced"))).id_salt("ms_advanced").show(ui, |ui| advanced(app, ui));
}

fn advanced(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui_kit::card(ui, |ui| {
        ui.label(Text::Body.rich(lang.t("ms.intro")).color(tk::TEXT_SECONDARY));
        let configured = !app.settings.ms_client_id.trim().is_empty();
        if !configured {
            ui_kit::banner(ui, Tone::Info, &lang.t("ms.setup_title"), Some(&lang.t("ms.setup_text")));
        }
        let before = app.settings.ms_client_id.clone();
        TextField { label: Some(&lang.t("ms.client_id")), hint: Some(&lang.t("ms.client_id_hint")), mono: true, ..Default::default() }.show(ui, &mut app.settings.ms_client_id);
        if app.settings.ms_client_id != before {
            app.save_settings();
        }
        ui.horizontal(|ui| {
            let busy = app.ms_login.is_some();
            if ui_kit::button_enabled(ui, configured && !busy, &lang.t("ms.connect"), ButtonKind::Primary).clicked() {
                app.start_ms_login();
            }
            if ui_kit::button(ui, &lang.t("ms.instructions"), ButtonKind::Link).clicked() {
                ui_kit::open_path(&format!("{REPOSITORY}#compte-microsoft-nouvel-outlook"));
            }
        });
    });
}

/// Fenêtre de connexion : code à saisir sur la page de Microsoft, attente de l'approbation.
pub fn login_window(app: &mut App, ctx: &egui::Context) {
    let Some(login) = app.ms_login.as_ref() else { return };
    let lang = app.lang.clone();
    let code = login.code.clone();
    let mut open = true;
    let mut cancel = false;
    ui_kit::dialog(
        ctx,
        "ms_login",
        ui_kit::icons::phosphor::MICROSOFT_OUTLOOK_LOGO,
        &lang.t("ms.login_title"),
        &mut open,
        |ui| match &code {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(Text::Body.rich(lang.t("ms.preparing")).color(tk::TEXT_SECONDARY));
                });
            }
            Some(c) => {
                ui.label(Text::Body.rich(lang.t("ms.login_text")).color(tk::TEXT_SECONDARY));
                ui.add_space(tk::SPACE_2);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&c.user_code).monospace().size(28.0).strong().color(tk::TEXT_PRIMARY));
                    if ui_kit::icon_button(ui, ui_kit::icons::COPY, &lang.t("ms.copy")).clicked() {
                        ui.ctx().copy_text(c.user_code.clone());
                    }
                });
                if ui_kit::button_icon(ui, ui_kit::icons::GLOBE, &lang.t("ms.open_page"), ButtonKind::Primary).clicked() {
                    ui_kit::open_path(&c.verification_uri);
                }
                ui.label(Text::Caption.rich(&c.verification_uri).color(tk::TEXT_MUTED));
                ui.add_space(tk::SPACE_2);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(Text::Caption.rich(lang.t("ms.waiting")).color(tk::TEXT_SECONDARY));
                });
                ui.label(Text::Caption.rich(lang.t("ms.read_only")).color(tk::TEXT_MUTED));
            }
        },
        |ui| {
            if ui_kit::button(ui, &lang.t("ms.cancel"), ButtonKind::Secondary).clicked() {
                cancel = true;
            }
        },
    );
    ctx.request_repaint_after(std::time::Duration::from_millis(200));
    if cancel || !open {
        app.cancel_ms_login();
    }
}
