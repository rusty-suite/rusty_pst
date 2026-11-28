//! Export : choix des comptes et des dossiers (arborescence complète), du format et de
//! la destination, puis avancement.

use crate::app::App;
use crate::export::Format;
use rusty_ui::{self as ui_kit, tokens as tk, ButtonKind, Text, Tone};

pub fn show(app: &mut App, ui: &mut egui::Ui, now: f64) {
    let lang = app.lang.clone();
    ui.label(Text::Caption.rich(lang.t("export.intro")).color(tk::TEXT_SECONDARY));

    if app.exporting() {
        let p = &app.progress;
        let fraction = if p.folders_total == 0 { 0.0 } else { p.folders_done as f32 / p.folders_total as f32 };
        let label = lang.tf("export.folder_progress", &[("done", &p.done.to_string()), ("total", &p.total.to_string())]);
        let right = lang.tf("export.folders_count", &[("done", &p.folders_done.to_string()), ("total", &p.folders_total.to_string())]);
        ui.label(Text::BodyStrong.rich(&p.folder).color(tk::TEXT_PRIMARY));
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
        ui_kit::banner(ui, tone, &title, Some(&text));
        errors_list(app, ui);
    }

    let ready: Vec<usize> = app.accounts.iter().enumerate().filter(|(_, a)| a.folders.is_some()).map(|(i, _)| i).collect();
    if ready.is_empty() {
        ui_kit::banner(ui, Tone::Info, &lang.t("export.connect_first"), Some(&lang.t("export.connect_first_text")));
        return;
    }

    // ── Comptes et dossiers ─────────────────────────────────────────────────────
    ui.label(Text::Overline.rich(lang.t("export.folders")).color(tk::TEXT_SECONDARY));
    for i in ready {
        let acc = &mut app.accounts[i];
        ui_kit::card(ui, |ui| {
            let value = if acc.include { lang.t("export.included") } else { lang.t("export.excluded") };
            ui_kit::setting_row(ui, &acc.saved.label, Some(&acc.saved.server.user), |ui| {
                ui_kit::slider2(ui, &mut acc.include, &value);
            });
            if !acc.include {
                return;
            }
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
                        // Retrait par niveau : la hiérarchie se lit d'un coup d'œil.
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

    // ── Format et destination ───────────────────────────────────────────────────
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

    let selected: usize = app.accounts.iter().filter(|a| a.include).map(|a| a.selected_folders().len()).sum();
    let can_start = selected > 0 && !app.settings.destination.trim().is_empty();
    let label = lang.tf("export.start", &[("count", &selected.to_string())]);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if ui_kit::button_enabled(ui, can_start, &label, ButtonKind::Primary).clicked() {
            app.start_export(now);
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
