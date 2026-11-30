//! Assistant de sauvegarde : rappel de synchronisation d'Outlook, choix des boîtes (mot de
//! passe demandé seulement pour celles qui servent), des dossiers, du format, de la
//! destination et du nom de chaque boîte, puis avancement. Les règles de passage d'une
//! étape à l'autre sont dans `wizard.rs` ; ici on ne fait qu'afficher.

use crate::app::{Account, App, Section};
use crate::export::Format;
use crate::wizard::{self, Facts, Step};
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, TextField, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui, now: f64) {
    let lang = app.lang.clone();
    ui.label(Text::Caption.rich(lang.t("export.intro")).color(tk::TEXT_SECONDARY));

    if app.exporting() {
        let p = &app.progress;
        let fraction = if p.folders_total == 0 { 0.0 } else { p.folders_done as f32 / p.folders_total as f32 };
        let label = lang.tf("export.folder_progress", &[("done", &p.done.to_string()), ("total", &p.total.to_string())]);
        let right = lang.tf("export.folders_count", &[("done", &p.folders_done.to_string()), ("total", &p.folders_total.to_string())]);
        let mailbox = lang.tf("export.mailbox_progress", &[("n", &(app.summaries.len() + 1).min(p.mailboxes_total).to_string()), ("total", &p.mailboxes_total.to_string())]);
        ui.horizontal(|ui| {
            super::op_indicator(ui, &mut app.export_logo);
            ui.label(Text::BodyStrong.rich(mailbox).color(tk::TEXT_PRIMARY));
        });
        ui.label(Text::Body.rich(&app.progress.folder).color(tk::TEXT_PRIMARY));
        summaries_list(app, ui);
        notes_list(app, ui);
        ui_kit::progress_bar(ui, "export_progress", fraction, &label, &right, &[]);
        if ui_kit::button(ui, &lang.t("export.cancel"), ButtonKind::Destructive).clicked() {
            app.cancel_export();
        }
        errors_list(app, ui);
        return;
    }

    if let Some((messages, errors, cancelled, dest)) = app.last_result.clone() {
        let (tone, title) = match (cancelled, errors) {
            (true, _) => (Tone::Warning, lang.t("export.cancelled")),
            (false, 0) => (Tone::Success, lang.t("export.done")),
            (false, _) => (Tone::Error, lang.t("export.done_with_errors")),
        };
        let text = lang.tf("export.summary", &[("messages", &messages.to_string()), ("errors", &errors.to_string()), ("path", &dest.display().to_string())]);
        ui.horizontal(|ui| {
            super::op_indicator(ui, &mut app.export_logo);
        });
        ui_kit::banner(ui, tone, &title, Some(&text));
        summaries_list(app, ui);
        notes_list(app, ui);
        errors_list(app, ui);
    }

    if app.accounts.is_empty() {
        ui_kit::banner(ui, Tone::Info, &lang.t("wizard.no_accounts"), Some(&lang.t("wizard.no_accounts_text")));
        if ui_kit::button(ui, &lang.t("wizard.go_accounts"), ButtonKind::Primary).clicked() {
            app.section = Section::Accounts;
        }
        return;
    }

    let steps = app.wizard_steps();
    app.step = wizard::clamp(&steps, app.step);
    let step = app.step;
    let pos = steps.iter().position(|s| *s == step).unwrap_or(0);
    let header = lang.tf("wizard.step_of", &[("n", &(pos + 1).to_string()), ("total", &steps.len().to_string()), ("title", &lang.t(step.key()))]);
    ui.label(Text::Overline.rich(header).color(tk::TEXT_SECONDARY));

    match step {
        Step::Prepare => prepare_step(app, ui, &steps),
        Step::Mailboxes => mailboxes_step(app, ui, now),
        Step::Folders => folders_step(app, ui),
        Step::Destination => destination_step(app, ui),
    }

    // ── Navigation ──────────────────────────────────────────────────────────────
    let facts = Facts::from_accounts(&app.accounts, app.sync_confirmed);
    ui.add_space(tk::SPACE_2);
    ui.horizontal(|ui| {
        if step != steps[0] && ui_kit::button(ui, &lang.t("wizard.back"), ButtonKind::Quiet).clicked() {
            app.step = wizard::previous(&steps, step);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match step {
            Step::Prepare => {} // « C'est fait » / « Passer » sont dans l'étape
            Step::Destination => {
                let ready = facts.included > 0 && facts.included_ready == facts.included && facts.folders_selected > 0;
                let can_start = ready && !app.settings.destination.trim().is_empty();
                let label = lang.tf("export.start", &[("count", &facts.folders_selected.to_string())]);
                if ui_kit::button_enabled(ui, can_start, &label, ButtonKind::Primary).clicked() {
                    app.start_export(now);
                }
            }
            _ => {
                if ui_kit::button_enabled(ui, wizard::can_advance(step, &facts), &lang.t("wizard.next"), ButtonKind::Primary).clicked() {
                    app.step = wizard::next(&steps, step);
                    if app.step == Step::Destination {
                        app.ensure_out_names();
                    }
                }
            }
        });
    });
}

/// Rappel : Outlook classique ne garde en local que ce qu'il a téléchargé.
fn prepare_step(app: &mut App, ui: &mut egui::Ui, steps: &[Step]) {
    let lang = app.lang.clone();
    ui_kit::banner(ui, Tone::Info, &lang.t("wizard.prepare_title"), Some(&lang.t("wizard.prepare_text")));
    ui_kit::card(ui, |ui| {
        for key in ["wizard.prepare_1", "wizard.prepare_2", "wizard.prepare_3", "wizard.prepare_4"] {
            ui.label(Text::Body.rich(lang.t(key)).color(tk::TEXT_PRIMARY));
        }
        ui.label(Text::Caption.rich(lang.t("wizard.prepare_note")).color(tk::TEXT_MUTED));
    });
    ui.horizontal(|ui| {
        let confirm = ui_kit::button(ui, &lang.t("wizard.done_button"), ButtonKind::Primary).clicked();
        let skip = ui_kit::button(ui, &lang.t("wizard.skip"), ButtonKind::Quiet).clicked();
        if confirm || skip {
            app.sync_confirmed = true;
            app.step = wizard::next(steps, Step::Prepare);
        }
    });
}

/// Liste de contrôle des boîtes ; le mot de passe n'est demandé que pour les boîtes cochées.
fn mailboxes_step(app: &mut App, ui: &mut egui::Ui, now: f64) {
    let lang = app.lang.clone();
    ui.label(Text::Caption.rich(lang.t("wizard.mailboxes_intro")).color(tk::TEXT_SECONDARY));

    // Adresses vues dans Outlook mais pas encore ajoutées : on le signale.
    let missing = app.detection.as_ref().map_or(0, |d| {
        d.addresses().iter().filter(|a| !app.accounts.iter().any(|acc| acc.saved.server.user.eq_ignore_ascii_case(a))).count()
    });
    if missing > 0 {
        ui_kit::banner(ui, Tone::Warning, &lang.tf("wizard.missing", &[("count", &missing.to_string())]), Some(&lang.t("wizard.missing_text")));
        if ui_kit::button(ui, &lang.t("wizard.go_accounts"), ButtonKind::Secondary).clicked() {
            app.section = Section::Accounts;
        }
    }

    let mut load = None;
    let mut relogin = false;
    let mut local_actions: Vec<LocalAction> = Vec::new();
    let outlook = app.outlook_running;
    for (i, acc) in app.accounts.iter_mut().enumerate() {
        if acc.local.is_some() {
            local_card(ui, &lang, acc, i, outlook, &mut local_actions);
            continue;
        }
        ui_kit::card(ui, |ui| {
            let value = if acc.include { lang.t("export.included") } else { lang.t("export.excluded") };
            let s = &acc.saved.server;
            ui_kit::setting_row(ui, &acc.saved.label, Some(&format!("{} \u{b7} {}", s.user, s.host)), |ui| {
                ui_kit::slider2(ui, &mut acc.include, &value);
            });
            if !acc.include {
                return;
            }
            if acc.saved.microsoft && acc.ms_token.is_none() {
                ui.label(Text::Caption.rich(lang.t("ms.reconnect_text")).color(tk::TEXT_SECONDARY));
                if ui_kit::button(ui, &lang.t("ms.connect"), ButtonKind::Secondary).clicked() {
                    relogin = true;
                }
            } else if !acc.saved.microsoft && (acc.password.is_empty() || acc.folders.is_none()) {
                let hint = if acc.folders.is_some() { lang.t("wizard.password_again") } else { lang.t("accounts.password_hint") };
                ui_kit::password_field(ui, &mut acc.password, Some(&lang.t("accounts.password")), Some(&hint));
            }
            ui.horizontal(|ui| {
                super::op_indicator(ui, &mut acc.logo);
                if acc.folders.is_none() {
                    let busy = acc.loading.is_some();
                    let label = if busy { lang.t("accounts.connecting") } else { lang.t("accounts.connect") };
                    let credentials = !acc.password.is_empty() || acc.ms_token.is_some();
                    if ui_kit::button_enabled(ui, !busy && credentials, &label, ButtonKind::Secondary).clicked() {
                        load = Some(i);
                    }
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
    if let Some(i) = load {
        app.load_folders(i, now);
    }
    if relogin && app.ms_login.is_none() {
        app.start_ms_login();
    }
    for action in local_actions {
        match action {
            LocalAction::Load(i) => app.load_local(i, now),
            LocalAction::CloseOutlook => app.close_outlook(),
            LocalAction::CheckOutlook => app.check_outlook(),
        }
    }
    local_files_section(app, ui);
}

/// Action demandée par une carte de fichier local (exécutée après le dessin : `app` est
/// emprunté pendant la boucle).
enum LocalAction {
    Load(usize),
    CloseOutlook,
    CheckOutlook,
}

/// Carte d'un fichier Outlook local : pas de mot de passe, mais Outlook ouvert (verrou),
/// copie temporaire et lecture des dossiers.
fn local_card(ui: &mut egui::Ui, lang: &crate::lang::Lang, acc: &mut Account, idx: usize, outlook: Option<bool>, actions: &mut Vec<LocalAction>) {
    let Some(local) = acc.local.as_mut() else { return };
    let loading = acc.local_loading.is_some();
    let is_ost = local.path.extension().is_some_and(|e| e.eq_ignore_ascii_case("ost"));
    ui_kit::card(ui, |ui| {
        let value = if acc.include { lang.t("export.included") } else { lang.t("export.excluded") };
        let kind = if is_ost { lang.t("sources.kind_ost") } else { lang.t("sources.kind_pst") };
        let subtitle = format!("{} \u{b7} {kind}", local.path.display());
        ui_kit::setting_row(ui, &acc.saved.label, Some(&subtitle), |ui| {
            ui_kit::slider2(ui, &mut acc.include, &value);
        });
        if !acc.include {
            return;
        }
        if outlook == Some(true) {
            ui_kit::banner(ui, Tone::Warning, &lang.t("local.outlook_open"), Some(&lang.t("local.outlook_open_text")));
            ui.horizontal(|ui| {
                if ui_kit::button(ui, &lang.t("local.close_outlook"), ButtonKind::Secondary).clicked() {
                    actions.push(LocalAction::CloseOutlook);
                }
                if ui_kit::button(ui, &lang.t("local.recheck"), ButtonKind::Quiet).clicked() {
                    actions.push(LocalAction::CheckOutlook);
                }
            });
        }
        if acc.folders.is_none() {
            ui.checkbox(&mut local.use_copy, lang.t("local.use_copy"));
            ui.label(Text::Caption.rich(lang.t("local.use_copy_help")).color(tk::TEXT_MUTED));
        }
        if is_ost {
            ui.label(Text::Caption.rich(lang.t("local.ost_note")).color(tk::TEXT_MUTED));
        }
        ui.horizontal(|ui| {
            super::op_indicator(ui, &mut acc.logo);
            if loading {
                ui.label(Text::Caption.rich(lang.t("local.reading")).color(tk::TEXT_SECONDARY));
                if ui_kit::button(ui, &lang.t("export.cancel"), ButtonKind::Destructive).clicked() {
                    local.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
            } else if acc.folders.is_none() && ui_kit::button(ui, &lang.t("local.read"), ButtonKind::Secondary).clicked() {
                actions.push(LocalAction::Load(idx));
            }
            if let Some(folders) = &acc.folders {
                ui.label(ui_kit::icons::rich(ui_kit::icons::CHECK, 14.0).color(tk::SUCCESS));
                ui.label(Text::Caption.rich(lang.tf("accounts.folders_found", &[("count", &folders.len().to_string())])).color(tk::TEXT_SECONDARY));
            }
        });
        if local.unreadable > 0 {
            let text = lang.tf("local.unreadable_folders", &[("count", &local.unreadable.to_string())]);
            ui.label(Text::Caption.rich(text).color(tk::WARNING));
        }
        if let Some(e) = &acc.error {
            ui.label(Text::Caption.rich(e).color(tk::DANGER_TEXT));
        }
    });
}

/// Ajout d'un fichier Outlook local : ceux que la détection a trouvés, ou un fichier choisi.
fn local_files_section(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.label(Text::Overline.rich(lang.t("local.title")).color(tk::TEXT_SECONDARY));
    let mut add: Option<std::path::PathBuf> = None;
    ui_kit::card(ui, |ui| {
        ui.label(Text::Caption.rich(lang.t("local.intro")).color(tk::TEXT_SECONDARY));
        let detected: Vec<_> = app.detection.iter().flat_map(|d| d.files.iter()).collect();
        for f in detected {
            let already = app.accounts.iter().any(|a| a.local.as_ref().is_some_and(|l| l.path == f.path));
            if already {
                continue;
            }
            let name = f.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(Text::Body.rich(format!("{name} \u{b7} {}", crate::sources::human_size(f.size))).color(tk::TEXT_PRIMARY));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui_kit::button(ui, &lang.t("local.add"), ButtonKind::Secondary).clicked() {
                        add = Some(f.path.clone());
                    }
                });
            });
        }
        if ui_kit::button(ui, &lang.t("local.browse"), ButtonKind::Quiet).clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("Outlook", &["pst", "ost"]).pick_file() {
                add = Some(path);
            }
        }
    });
    if let Some(path) = add {
        app.add_local_file(path);
    }
}

/// Dossiers de chaque boîte cochée (arborescence complète).
fn folders_step(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    for (i, acc) in app.accounts.iter_mut().enumerate().filter(|(_, a)| a.include && a.folders.is_some()) {
        ui_kit::card(ui, |ui| {
            ui.label(Text::BodyStrong.rich(&acc.saved.label).color(tk::TEXT_PRIMARY));
            ui.horizontal(|ui| {
                if ui_kit::button(ui, &lang.t("export.all"), ButtonKind::Quiet).clicked() {
                    acc.checked.iter_mut().for_each(|c| *c = true);
                }
                if ui_kit::button(ui, &lang.t("export.none"), ButtonKind::Quiet).clicked() {
                    acc.checked.iter_mut().for_each(|c| *c = false);
                }
            });
            let folders = acc.folders.clone().unwrap_or_default();
            egui::ScrollArea::vertical().id_salt(("folders", i)).max_height(220.0).show(ui, |ui| {
                for (f, checked) in folders.iter().zip(acc.checked.iter_mut()) {
                    ui.horizontal(|ui| {
                        // Retrait par niveau : la hiérarchie se lit d'un coup d'oeil.
                        ui.add_space(tk::SPACE_4 * f.path.len().saturating_sub(1) as f32);
                        let name = f.path.last().cloned().unwrap_or_else(|| f.raw.clone());
                        if f.selectable {
                            ui.checkbox(checked, name);
                        } else {
                            ui.label(ui_kit::icons::rich(ui_kit::icons::FOLDER, 14.0).color(tk::TEXT_MUTED));
                            ui.label(Text::Body.rich(name).color(tk::TEXT_MUTED));
                        }
                    });
                }
            });
        });
    }
}

/// Format, dossier de destination et nom du dossier de chaque boîte.
fn destination_step(app: &mut App, ui: &mut egui::Ui) {
    let lang = app.lang.clone();
    ui.label(Text::Overline.rich(lang.t("export.output")).color(tk::TEXT_SECONDARY));
    ui_kit::card(ui, |ui| {
        let names: Vec<String> = Format::ALL.iter().map(|f| lang.t(f.key())).collect();
        let mut idx = Format::ALL.iter().position(|f| *f == app.settings.format).unwrap_or(0);
        let help_key = format!("{}_help", app.settings.format.key());
        ui_kit::setting_row(ui, &lang.t("export.format"), Some(&lang.t(&help_key)), |ui| {
            ui_kit::select(ui, "format", &mut idx, &names);
        });
        app.settings.format = Format::ALL[idx];
        ui_kit::row_separator(ui);
        ui.label(Text::Label.rich(lang.t("export.destination")).color(tk::TEXT_SECONDARY));
        if ui_kit::path_field(ui, "destination", &mut app.settings.destination, true) == ui_kit::PathAction::Browse {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                app.settings.destination = dir.display().to_string();
            }
        }
        ui.label(Text::Caption.rich(lang.t("export.destination_help")).color(tk::TEXT_MUTED));
    });

    ui.label(Text::Overline.rich(lang.t("wizard.names")).color(tk::TEXT_SECONDARY));
    ui_kit::card(ui, |ui| {
        ui.label(Text::Caption.rich(lang.t("wizard.names_help")).color(tk::TEXT_MUTED));
        for acc in app.accounts.iter_mut().filter(|a| a.include) {
            let label = if acc.saved.server.user.is_empty() {
                acc.saved.label.clone()
            } else {
                format!("{} \u{b7} {}", acc.saved.label, acc.saved.server.user)
            };
            TextField { label: Some(&label), mono: true, ..Default::default() }.show(ui, &mut acc.out_name);
        }
    });
    if app.accounts.iter().any(|a| a.include && a.local.is_none() && !a.saved.microsoft && a.password.is_empty()) {
        ui_kit::banner(ui, Tone::Warning, &lang.t("wizard.password_again"), Some(&lang.t("wizard.password_again_text")));
    }
}

/// Bilan par boîte (messages sauvegardés, erreurs) : reste affiché après la fin de l'export.
fn summaries_list(app: &App, ui: &mut egui::Ui) {
    if app.summaries.is_empty() {
        return;
    }
    ui_kit::card(ui, |ui| {
        for s in &app.summaries {
            let line = app.lang.tf("export.mailbox_summary", &[("name", &s.label), ("messages", &s.messages.to_string()), ("errors", &s.errors.to_string())]);
            let (icon, color) = if s.errors == 0 { (ui_kit::icons::CHECK, tk::SUCCESS) } else { (ui_kit::icons::ERROR, tk::DANGER) };
            ui.horizontal(|ui| {
                ui.label(ui_kit::icons::rich(icon, 14.0).color(color));
                ui.label(Text::Body.rich(line).color(tk::TEXT_PRIMARY));
            });
        }
    });
}

/// Éléments non exportés (rendez-vous, contacts, messages illisibles...) avec la raison.
fn notes_list(app: &App, ui: &mut egui::Ui) {
    if app.progress.notes.is_empty() {
        return;
    }
    ui_kit::card(ui, |ui| {
        let title = app.lang.tf("export.skipped_title", &[("count", &app.progress.skipped.to_string())]);
        ui.label(Text::BodyStrong.rich(title).color(tk::TEXT_PRIMARY));
        for n in &app.progress.notes {
            ui.label(Text::Caption.rich(n).color(tk::TEXT_SECONDARY));
        }
    });
}

fn errors_list(app: &App, ui: &mut egui::Ui) {
    if app.progress.errors.is_empty() {
        return;
    }
    ui_kit::card(ui, |ui| {
        for e in &app.progress.errors {
            ui.horizontal(|ui| {
                ui.label(ui_kit::icons::rich(ui_kit::icons::ERROR, 12.0).color(tk::DANGER));
                ui.label(Text::Caption.rich(e).color(tk::TEXT_PRIMARY));
            });
        }
    });
}
