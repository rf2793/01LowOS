use eframe::egui::{self, Color32, RichText};

use crate::iso::{inspect_iso_state, run_full_build, run_phases, run_verify};
use crate::ui::theme;
use crate::ui::{AppMsg, LowOsApp};

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let state = app.iso_state.clone();

    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Checklist do Ambiente de Build (Projeto_ISO_Definitiva)")
                        .size(14.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Executa o pipeline oficial (fases 01-08 via Rodar_Como_SYSTEM.ps1 / rebuild_iso_master.ps1) apenas sob ação explícita.",
                    )
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reverificar ambiente").clicked() {
                    app.iso_state = inspect_iso_state();
                }
            });
        });

        ui.add_space(10.0);
        theme::inset_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            egui::Grid::new("iso_env_grid")
                .num_columns(2)
                .spacing([18.0, 6.0])
                .show(ui, |ui| {
                    ui.label(RichText::new("Projeto encontrado").size(12.0).color(theme::TEXT_MUTED));
                    ui.label(
                        RichText::new(
                            state
                                .project_dir
                                .as_ref()
                                .map(|path| path.display().to_string())
                                .unwrap_or_else(|| "Não encontrado".into()),
                        )
                        .monospace()
                        .size(12.0),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Cópia local NTFS")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(if state.local_build_dir_exists {
                            "Disponível (C:\\01LowOS\\Projeto_ISO_Definitiva)"
                        } else {
                            "Ausente (SYSTEM não enxerga nuvem)"
                        })
                        .size(12.0)
                        .color(if state.local_build_dir_exists {
                            theme::SUCCESS_FG
                        } else {
                            theme::WARNING_FG
                        }),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Mídia original LTSC 2024")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} ({})",
                            if state.original_iso_exists {
                                "OK"
                            } else {
                                "Ausente"
                            },
                            state.original_iso_path.display()
                        ))
                        .monospace()
                        .size(12.0),
                    );
                    ui.end_row();

                    ui.label(
                        RichText::new("Atualizações .msu")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(if state.msu_files.is_empty() {
                            "Nenhum .msu em C:\\ISO_Updates".into()
                        } else {
                            state.msu_files.join(", ")
                        })
                        .monospace()
                        .size(12.0),
                    );
                    ui.end_row();
                });
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            status_chip(ui, "C:\\ISO extraído", state.iso_root_extracted);
            status_chip(ui, "C:\\ISO_Mount montado", state.mount_dir_active);
            status_chip(ui, "C:\\ISO.processado", state.processed_marker);
            status_chip(ui, "Saída nova.iso", state.output_iso_exists);
            for (phase, ok) in &state.phase_ok {
                status_chip(ui, &format!("Fase {phase}"), *ok);
            }
        });

        if state.commit_pending_marker {
            ui.add_space(6.0);
            theme::pill_badge(
                ui,
                "ALERTA: C:\\ISO.commit_pendente presente (commit interrompido)",
                theme::DANGER_FG,
                theme::DANGER_BG,
            );
        }
    });

    ui.add_space(10.0);

    if let Some(project_dir) = state.project_dir.clone() {
        theme::compact_card_frame().show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Fases (ex.: 05,06):").size(12.5));
                ui.add(
                    egui::TextEdit::singleline(&mut app.iso_phases_input).desired_width(110.0),
                );
                let can_run = !app.iso_busy && app.elevated;

                if ui
                    .add_enabled(
                        can_run,
                        egui::Button::new(
                            RichText::new("Executar Fases como SYSTEM").color(Color32::WHITE),
                        )
                        .fill(theme::ACCENT_CYAN_BTN),
                    )
                    .clicked()
                {
                    app.iso_busy = true;
                    app.iso_logs.clear();
                    let phases = app.iso_phases_input.trim().to_string();
                    let dir = project_dir.clone();
                    let tx = app.tx.clone();
                    let repaint_ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let (log_tx, log_rx) = std::sync::mpsc::channel();
                        let tx_fwd = tx.clone();
                        let ctx_fwd = repaint_ctx.clone();
                        let fwd = std::thread::spawn(move || {
                            while let Ok(line) = log_rx.recv() {
                                let _ = tx_fwd.send(AppMsg::IsoLog(line));
                                ctx_fwd.request_repaint();
                            }
                        });
                        let result = run_phases(&dir, &phases, &log_tx);
                        drop(log_tx);
                        let _ = fwd.join();
                        let _ = tx.send(AppMsg::IsoDone(result));
                        repaint_ctx.request_repaint();
                    });
                }

                if ui
                    .add_enabled(can_run, egui::Button::new("Verificar Imagem"))
                    .clicked()
                {
                    app.iso_busy = true;
                    app.iso_logs.clear();
                    let dir = project_dir.clone();
                    let tx = app.tx.clone();
                    let repaint_ctx = ctx.clone();
                    std::thread::spawn(move || {
                        let (log_tx, log_rx) = std::sync::mpsc::channel();
                        let tx_fwd = tx.clone();
                        let ctx_fwd = repaint_ctx.clone();
                        let fwd = std::thread::spawn(move || {
                            while let Ok(line) = log_rx.recv() {
                                let _ = tx_fwd.send(AppMsg::IsoLog(line));
                                ctx_fwd.request_repaint();
                            }
                        });
                        let result = run_verify(&dir, &log_tx);
                        drop(log_tx);
                        let _ = fwd.join();
                        let _ = tx.send(AppMsg::IsoDone(result));
                        repaint_ctx.request_repaint();
                    });
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !app.iso_confirm_full {
                        if ui
                            .add_enabled(
                                can_run,
                                egui::Button::new(
                                    RichText::new("Gerar ISO Completa").color(Color32::WHITE),
                                )
                                .fill(theme::WARNING_BTN),
                            )
                            .clicked()
                        {
                            app.iso_confirm_full = true;
                        }
                    } else {
                        if ui.button("Cancelar").clicked() {
                            app.iso_confirm_full = false;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Confirmar Build Completo")
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(theme::DANGER_BTN),
                            )
                            .clicked()
                        {
                            app.iso_confirm_full = false;
                            app.iso_busy = true;
                            app.iso_logs.clear();
                            let dir = project_dir.clone();
                            let tx = app.tx.clone();
                            let repaint_ctx = ctx.clone();
                            std::thread::spawn(move || {
                                let (log_tx, log_rx) = std::sync::mpsc::channel();
                                let tx_fwd = tx.clone();
                                let ctx_fwd = repaint_ctx.clone();
                                let fwd = std::thread::spawn(move || {
                                    while let Ok(line) = log_rx.recv() {
                                        let _ = tx_fwd.send(AppMsg::IsoLog(line));
                                        ctx_fwd.request_repaint();
                                    }
                                });
                                let result = run_full_build(&dir, &log_tx);
                                drop(log_tx);
                                let _ = fwd.join();
                                let _ = tx.send(AppMsg::IsoDone(result));
                                repaint_ctx.request_repaint();
                            });
                        }
                    }
                });
            });
        });
        ui.add_space(10.0);
    }

    theme::inset_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.label(
            RichText::new("Saída do Pipeline ISO")
                .strong()
                .size(12.5)
                .color(theme::TEXT_PRIMARY),
        );
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .id_salt("iso_logs")
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if app.iso_logs.is_empty() {
                    ui.label(
                        RichText::new("Nenhuma operação de ISO iniciada nesta sessão.")
                            .size(12.0)
                            .color(theme::TEXT_MUTED),
                    );
                } else {
                    for line in &app.iso_logs {
                        ui.label(
                            RichText::new(line)
                                .monospace()
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                    }
                }
            });
    });
}

fn status_chip(ui: &mut egui::Ui, label: &str, ok: bool) {
    if ok {
        theme::pill_badge(
            ui,
            &format!("{label}: SIM"),
            theme::SUCCESS_FG,
            theme::SUCCESS_BG,
        );
    } else {
        theme::pill_badge(
            ui,
            &format!("{label}: NÃO"),
            theme::NEUTRAL_FG,
            theme::NEUTRAL_BG,
        );
    }
}
