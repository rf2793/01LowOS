use chrono::Local;
use eframe::egui::{self, Color32, RichText};

use crate::tweaks::TweakStatus;
use crate::ui::theme;
use crate::ui::{BackupsSubTab, LowOsApp};

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    // Segmented sub-tabs + global actions
    ui.horizontal_wrapped(|ui| {
        if theme::segmented_tab(
            ui,
            app.backups_sub_tab == BackupsSubTab::SavedBackups,
            &format!("Backups Salvos ({})", app.backup_records.len()),
        )
        .clicked()
        {
            app.backups_sub_tab = BackupsSubTab::SavedBackups;
        }
        if theme::segmented_tab(
            ui,
            app.backups_sub_tab == BackupsSubTab::SessionLogs,
            &format!("Logs & Auto-Teste ({})", app.session_logs.len()),
        )
        .clicked()
        {
            app.backups_sub_tab = BackupsSubTab::SessionLogs;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Recarregar").clicked() {
                app.trigger_refresh_backups(ctx);
            }
            if ui
                .button("Abrir .log")
                .on_hover_text("Abre o log persistente do 01LowOS no Bloco de Notas")
                .clicked()
            {
                match crate::sys::logger::open_log_file() {
                    Ok(msg) => app.banner = Some((true, msg)),
                    Err(err) => app.banner = Some((false, err)),
                }
            }
            if ui
                .button("Exportar Relatório (.txt)")
                .on_hover_text(format!(
                    "Salva um relatório completo em texto com hardware e estado das {} otimizações",
                    app.catalog.len()
                ))
                .clicked()
            {
                export_system_report(app);
            }
        });
    });

    ui.add_space(6.0);
    ui.label(
        RichText::new(format!(
            "Backups: {}  •  Log: {}",
            app.backups.dir().display(),
            crate::sys::logger::log_file_path().display()
        ))
        .monospace()
        .size(11.0)
        .color(theme::TEXT_MUTED),
    );
    ui.add_space(8.0);

    match app.backups_sub_tab {
        BackupsSubTab::SavedBackups => render_backups_tab(app, ui, ctx),
        BackupsSubTab::SessionLogs => render_logs_tab(app, ui, ctx),
    }
}

fn render_backups_tab(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    theme::compact_card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.backups_search_query)
                    .desired_width(260.0)
                    .hint_text("Filtrar backup por nome ou ID..."),
            );
            if !app.backups_search_query.is_empty() && ui.small_button("×").clicked() {
                app.backups_search_query.clear();
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !app.backup_records.is_empty() {
                    let revertible_count = app
                        .backup_records
                        .iter()
                        .filter(|record| {
                            app.catalog
                                .iter()
                                .find(|tweak| tweak.meta().id == record.tweak_id)
                                .is_some_and(|tweak| !tweak.meta().requires_admin || app.elevated)
                        })
                        .count();

                    if !app.confirm_revert_all {
                        if ui
                            .add_enabled(
                                revertible_count > 0,
                                egui::Button::new(
                                    RichText::new("Reverter TODOS os backups")
                                        .color(Color32::WHITE),
                                )
                                .fill(theme::DANGER_BTN),
                            )
                            .on_disabled_hover_text(
                                "Os backups salvos exigem execução como Administrador para reverter.",
                            )
                            .clicked()
                        {
                            app.confirm_revert_all = true;
                        }
                    } else {
                        if ui.button("Cancelar").clicked() {
                            app.confirm_revert_all = false;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Confirmar Reversão Total")
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(theme::DANGER_BTN),
                            )
                            .clicked()
                        {
                            app.confirm_revert_all = false;
                            let ids: Vec<String> = app
                                .backup_records
                                .iter()
                                .map(|record| record.tweak_id.clone())
                                .collect();
                            let catalog = app.catalog.clone();
                            let batch: Vec<_> = ids
                                .into_iter()
                                .filter_map(|id| {
                                    catalog
                                        .iter()
                                        .find(|tweak| {
                                            tweak.meta().id == id
                                                && (!tweak.meta().requires_admin || app.elevated)
                                        })
                                        .cloned()
                                })
                                .collect();
                            app.trigger_batch_tweaks(batch, false, ctx);
                        }
                    }
                }
            });
        });
    });

    ui.add_space(8.0);

    let records = app.backup_records.clone();
    let catalog = app.catalog.clone();
    let search_lower = app.backups_search_query.trim().to_ascii_lowercase();

    egui::ScrollArea::vertical()
        .id_salt("bk_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if records.is_empty() {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("Nenhum backup gravado no momento.")
                        .size(13.0)
                        .color(theme::TEXT_MUTED),
                );
                return;
            }

            let mut shown = 0usize;
            for record in &records {
                let tweak_match = catalog
                    .iter()
                    .find(|tweak| tweak.meta().id == record.tweak_id);
                let friendly_name = tweak_match
                    .map(|tweak| tweak.meta().name)
                    .unwrap_or(record.tweak_id.as_str());

                if !search_lower.is_empty()
                    && !record.tweak_id.to_ascii_lowercase().contains(&search_lower)
                    && !friendly_name.to_ascii_lowercase().contains(&search_lower)
                {
                    continue;
                }
                shown += 1;

                let formatted_date = chrono::DateTime::parse_from_rfc3339(&record.created_at)
                    .map(|dt| dt.format("%d/%m/%Y %H:%M").to_string())
                    .unwrap_or_else(|_| record.created_at.clone());

                let card_out = theme::compact_card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new(friendly_name)
                                    .strong()
                                    .size(13.0)
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&record.tweak_id)
                                        .monospace()
                                        .size(11.5)
                                        .color(theme::ACCENT_CYAN),
                                );
                                ui.label(
                                    RichText::new(format!("• Criado em {formatted_date}"))
                                        .size(11.5)
                                        .color(theme::TEXT_MUTED),
                                );
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if let Some(tweak) = tweak_match {
                                let busy = app.busy_tweaks.contains(&record.tweak_id);
                                let can_revert =
                                    !busy && (!tweak.meta().requires_admin || app.elevated);
                                if ui
                                    .add_enabled(
                                        can_revert,
                                        egui::Button::new("Reverter").fill(theme::DANGER_BG),
                                    )
                                    .clicked()
                                {
                                    app.trigger_revert_tweak(tweak.clone(), ctx);
                                }
                            }
                        });
                    });
                });
                theme::paint_left_accent_stripe(ui, card_out.response.rect, theme::INFO_FG);
                ui.add_space(5.0);
            }

            if shown == 0 {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("Nenhum backup corresponde à busca.")
                        .color(theme::TEXT_MUTED),
                );
            }
        });
}

fn render_logs_tab(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    theme::compact_card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut app.logs_only_errors, "Mostrar apenas erros/falhas");

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !app.self_test_busy,
                        egui::Button::new(
                            RichText::new(if app.self_test_busy {
                                "Executando Auto-Teste..."
                            } else {
                                "Executar Auto-Teste (Aplicar + Reverter)"
                            })
                            .color(Color32::WHITE),
                        )
                        .fill(theme::ACCENT_CYAN_BTN),
                    )
                    .clicked()
                {
                    app.self_test_busy = true;
                    let catalog = app.catalog.clone();
                    let backups = app.backups.clone();
                    let tx = app.tx.clone();
                    let repaint_ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let summary =
                            crate::tweaks::run_self_test(&catalog, &backups, false, |line| {
                                let _ = tx.send(crate::ui::AppMsg::SelfTestLog(line.to_string()));
                                repaint_ctx.request_repaint();
                            });
                        let _ = tx.send(crate::ui::AppMsg::SelfTestDone {
                            passed: summary.passed,
                            failed: summary.failed,
                            skipped: summary.skipped,
                            report: summary.report_path.display().to_string(),
                        });
                        repaint_ctx.request_repaint();
                    });
                }
            });
        });
    });

    ui.add_space(8.0);

    theme::inset_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::ScrollArea::vertical()
            .id_salt("session_logs")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut count = 0usize;
                for line in &app.session_logs {
                    let is_error = line.contains("ERRO") || line.contains("FALHA");
                    if app.logs_only_errors && !is_error {
                        continue;
                    }
                    count += 1;
                    let color = if is_error {
                        theme::DANGER_FG
                    } else if line.contains("OK") || line.contains("PASS") {
                        theme::SUCCESS_FG
                    } else {
                        theme::TEXT_SECONDARY
                    };
                    ui.label(RichText::new(line).monospace().size(11.5).color(color));
                }
                if count == 0 {
                    ui.label(
                        RichText::new("Nenhum registro correspondente nesta sessão.")
                            .color(theme::TEXT_MUTED),
                    );
                }
            });
    });
}

fn export_system_report(app: &mut LowOsApp) {
    let base = if app.elevated {
        std::env::var_os("ProgramData")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(r"C:\ProgramData"))
    } else {
        std::env::var_os("LOCALAPPDATA")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
    };
    let report_path = base.join("01LowOS").join("relatorio_sistema.txt");
    if let Some(parent) = report_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let topo = crate::sys::cpu::detect_cpu_topology();
    let mut applied = 0usize;
    let mut partial = 0usize;
    let mut pending = 0usize;
    let mut not_applicable = 0usize;
    let mut backups_count = 0usize;
    let mut rows = Vec::new();
    for tweak in &app.catalog {
        let meta = tweak.meta();
        let status = app
            .statuses
            .get(meta.id)
            .cloned()
            .unwrap_or(TweakStatus::NotApplied);
        let has_backup = *app.backup_flags.get(meta.id).unwrap_or(&false);
        if has_backup {
            backups_count += 1;
        }
        match &status {
            TweakStatus::Applied => applied += 1,
            TweakStatus::Partial(_) => partial += 1,
            TweakStatus::NotApplicable(_) => not_applicable += 1,
            _ => pending += 1,
        }
        rows.push(format!(
            "{:<40} | {:<28} | {:<6} | {:<20} | {}",
            meta.id,
            status.label(),
            if has_backup { "SIM" } else { "-" },
            meta.category.label(),
            meta.name
        ));
    }

    let mut out = Vec::new();
    out.push("=========================================================================".to_string());
    out.push(format!(
        "01LowOS — Relatório do Sistema ({})",
        Local::now().format("%d/%m/%Y %H:%M:%S")
    ));
    out.push(format!(
        "Admin: {} | Threads: {} | Núcleos Físicos: {} | SMT: {}",
        if app.elevated { "SIM" } else { "NÃO" },
        topo.logical_count,
        topo.physical_cores,
        if topo.smt_enabled { "ON" } else { "OFF" }
    ));
    out.push(format!(
        "Resumo ({} otimizações): Aplicadas={applied} | Parciais={partial} | Pendentes={pending} | N/A={not_applicable} | Backups={backups_count}",
        app.catalog.len()
    ));
    out.push("=========================================================================".to_string());
    out.push(format!(
        "{:<40} | {:<28} | {:<6} | {:<20} | {}",
        "ID", "Status", "Backup", "Categoria", "Nome"
    ));
    out.push("-".repeat(130));
    out.extend(rows);

    match std::fs::write(&report_path, out.join("\r\n")) {
        Ok(()) => {
            let msg = format!("Relatório exportado em {}", report_path.display());
            app.banner = Some((true, msg.clone()));
            app.push_session_log(msg);
        }
        Err(err) => {
            let msg = format!("Falha ao exportar relatório: {err}");
            app.banner = Some((false, msg.clone()));
            app.push_session_log(msg);
        }
    }
}
