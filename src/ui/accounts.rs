//! Comptes : ajout (fournisseurs courants pré-remplis), mot de passe de session,
//! connexion et lecture des dossiers.

use super::PRESETS;
use crate::app::{Account, App, SavedAccount};
use crate::imap::Server;
use crate::sources::{self, Kind};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui, now: f64) {
    ui.label(Text::Caption.rich(app.lang.t("accounts.intro")).color(tk::TEXT_SECONDARY));
    ui_kit::banner(ui, Tone::Info, &app.lang.t("accounts.privacy"), Some(&app.lang.t("accounts.privacy_text")));

    let lang = app.lang.clone();
    detected_sources(app, ui);
    let mut remove = None;
    let mut load = None;
    for (i, acc) in app.accounts.iter_mut().enumerate() {
        ui_kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(Text::Heading.rich(&acc.saved.label).color(tk::TEXT_PRIMARY));
                    let s = &acc.saved.server;
                    ui.label(Text::Caption.rich(format!("{} · {}:{}", s.user, s.host, s.port)).color(tk::TEXT_SECONDARY));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui_kit::icon_button(ui, ui_kit::icons::TRASH, &lang.t("accounts.remove")).clicked() {
                        remove = Some(i);
                    }
                });
            });
            ui_kit::password_field(ui, &mut acc.password, Some(&lang.t("accounts.password")), Some(&lang.t("accounts.password_hint")));
            ui.horizontal(|ui| {
                let busy = acc.loading.is_some();
                let label = if busy { lang.t("accounts.connecting") } else { lang.t("accounts.connect") };
                if ui_kit::button_enabled(ui, !busy && !acc.password.is_empty(), &label, ButtonKind::Secondary).clicked() {
                    load = Some(i);
                }
                if let Some(folders) = &acc.folders {
                    let n = folders.iter().filter(|f| f.selectable).count();
                    ui.label(ui_kit::icons::rich(ui_kit::icons::CHECK, 14.0).color(tk::SUCCESS));
                    ui.label(Text::Caption.rich(lang.tf("accounts.folders_found", &[("count", &n.to_string())])).color(tk::TEXT_SECONDARY));
                }
            });
            if let Some(e) = &acc.error {
                ui.label(Text::Caption.rich(e).color(tk::DANGER_TEXT));
            }
        });
    }
    if let Some(i) = remove {
        app.accounts.remove(i);
        app.save_settings();
    }
    if let Some(i) = load {
        app.load_folders(i, now);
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
            };
            app.accounts.push(Account::new(saved));
            app.form = crate::app::NewAccount::default();
            app.save_settings();
        }
    });
}

/// Outlook classique sur cet ordinateur : fichiers OST/PST et adresses des profils,
/// avec un bouton pour ajouter une adresse comme compte IMAP.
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
    let Some(det) = app.detection.clone() else {
        ui.label(Text::Caption.rich(lang.t("sources.scanning")).color(tk::TEXT_MUTED));
        return;
    };
    if det.files.is_empty() && det.profiles.is_empty() {
        ui_kit::banner(ui, Tone::Info, &lang.t("sources.none"), Some(&lang.t("sources.none_text")));
        return;
    }
    let mut add: Option<String> = None;
    ui_kit::card(ui, |ui| {
        if !det.files.is_empty() {
            ui.label(Text::Caption.rich(lang.t("sources.files_text")).color(tk::TEXT_SECONDARY));
            for f in &det.files {
                let name = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let kind = match f.kind {
                    Kind::Ost => lang.t("sources.kind_ost"),
                    Kind::Pst => lang.t("sources.kind_pst"),
                };
                let date = f
                    .modified
                    .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                    .map(|d| d.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "?".into());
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
        let addresses = det.addresses();
        if !addresses.is_empty() {
            ui_kit::row_separator(ui);
            ui.label(Text::Label.rich(lang.t("sources.profiles")).color(tk::TEXT_SECONDARY));
            for addr in addresses {
                let known = app.accounts.iter().any(|a| a.saved.server.user.eq_ignore_ascii_case(&addr));
                ui.horizontal(|ui| {
                    ui.label(Text::Body.rich(&addr).color(tk::TEXT_PRIMARY));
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
    });
    if let Some(addr) = add {
        // Pré-remplit le formulaire d'ajout (fournisseur deviné d'après le domaine).
        let preset = super::preset_for_address(&addr);
        app.form.preset = preset;
        app.form.host = PRESETS[preset].1.to_string();
        app.form.label = addr.clone();
        app.form.user = addr;
    }
}
