use eframe::egui::{self, Color32, RichText};

use crate::ui::theme;
use crate::ui::{AppMsg, LowOsApp, ToolsSubTab};

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    if !app.tools_cfg_loaded_once {
        app.tools_cfg_loaded_once = true;
        app.trigger_refresh_cfg(ctx);
    }
    app.refresh_tools_diagnostics_if_stale(false);

    // Top sub-tab bar
    ui.horizontal(|ui| {
        let games_label = if app.cached_runasadmin_entries.is_empty() {
            "Jogos & Compatibilidade".to_string()
        } else {
            format!(
                "Jogos & Compatibilidade ({} alerta)",
                app.cached_runasadmin_entries.len()
            )
        };
        if theme::segmented_tab(
            ui,
            app.tools_sub_tab == ToolsSubTab::GamesCompat,
            &games_label,
        )
        .clicked()
        {
            app.tools_sub_tab = ToolsSubTab::GamesCompat;
        }
        if theme::segmented_tab(
            ui,
            app.tools_sub_tab == ToolsSubTab::MemoryStorage,
            "Memória & Armazenamento",
        )
        .clicked()
        {
            app.tools_sub_tab = ToolsSubTab::MemoryStorage;
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Atualizar diagnósticos").clicked() {
                app.refresh_tools_diagnostics_if_stale(true);
                app.fso_disabled_list = crate::tools::list_fso_disabled_exes();
            }
        });
    });
    ui.add_space(10.0);

    egui::ScrollArea::vertical()
        .id_salt("tools_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match app.tools_sub_tab {
            ToolsSubTab::GamesCompat => render_games_compat_tab(app, ui, ctx),
            ToolsSubTab::MemoryStorage => render_memory_storage_tab(app, ui, ctx),
        });
}

fn render_games_compat_tab(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    // A. Steam Overlay / UIPI RUNASADMIN guard
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Overlay Steam / Proteção UIPI (RUNASADMIN)")
                        .size(14.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Detecta executáveis de jogos/launchers marcados como RUNASADMIN em HKCU, HKLM e HKLM\\WOW6432Node (bloqueia GameOverlayRenderer64.dll via UIPI).",
                    )
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if app.cached_runasadmin_entries.is_empty() {
                    theme::pill_badge(ui, "Sem conflitos", theme::SUCCESS_FG, theme::SUCCESS_BG);
                } else {
                    theme::pill_badge(
                        ui,
                        &format!("{} conflito(s)", app.cached_runasadmin_entries.len()),
                        theme::WARNING_FG,
                        theme::WARNING_BG,
                    );
                }
            });
        });

        let runasadmin_list = app.cached_runasadmin_entries.clone();
        if !runasadmin_list.is_empty() {
            ui.add_space(8.0);
            theme::inset_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            "Executáveis com RUNASADMIN impedem a Steam sem Admin de injetar o overlay:",
                        )
                        .size(12.0)
                        .color(theme::WARNING_FG),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Remover de todos").color(Color32::WHITE),
                                )
                                .fill(theme::ACCENT_CYAN_BTN),
                            )
                            .clicked()
                        {
                            let mut removed_count = 0usize;
                            let mut first_error: Option<String> = None;
                            for entry in &runasadmin_list {
                                match crate::tools::remove_runasadmin_for_entry(entry) {
                                    Ok(msg) => {
                                        removed_count += 1;
                                        app.push_session_log(msg);
                                    }
                                    Err(err) => {
                                        if first_error.is_none() {
                                            first_error = Some(err);
                                        }
                                    }
                                }
                            }
                            app.refresh_tools_diagnostics_if_stale(true);
                            if let Some(err) = first_error {
                                app.banner = Some((
                                    false,
                                    format!("Removido de {removed_count} item(ns), com erro: {err}"),
                                ));
                            } else {
                                app.banner = Some((
                                    true,
                                    format!(
                                        "RUNASADMIN removido de {removed_count} jogo(s)/launcher(s)."
                                    ),
                                ));
                            }
                        }
                    });
                });
                ui.add_space(6.0);
                for entry in &runasadmin_list {
                    ui.horizontal(|ui| {
                        theme::pill_badge(
                            ui,
                            entry.location_label,
                            theme::WARNING_FG,
                            theme::WARNING_BG,
                        );
                        ui.label(
                            RichText::new(&entry.executable_path)
                                .monospace()
                                .size(12.0)
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Remover").clicked() {
                                match crate::tools::remove_runasadmin_for_entry(entry) {
                                    Ok(msg) => {
                                        app.refresh_tools_diagnostics_if_stale(true);
                                        app.banner = Some((true, msg.clone()));
                                        app.push_session_log(msg);
                                    }
                                    Err(err) => {
                                        app.banner = Some((false, err));
                                    }
                                }
                            }
                        });
                    });
                }
            });
        }
    });

    ui.add_space(10.0);

    // B. Per-game Fullscreen Optimizations (FSO)
    theme::card_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Fullscreen Optimizations (FSO) por Jogo")
                .size(14.5)
                .strong()
                .color(theme::TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(
                "Aplica DISABLEDXMAXIMIZEDWINDOWEDMODE via HKCU\\AppCompatFlags\\Layers sem alterar arquivos do jogo (100% seguro com anti-cheats).",
            )
            .size(12.0)
            .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.fso_exe_input)
                    .desired_width(420.0)
                    .hint_text(r"Ex.: C:\Program Files (x86)\Steam\steamapps\common\...\cs2.exe"),
            );
            if ui
                .add(
                    egui::Button::new(RichText::new("Desativar FSO").color(Color32::WHITE))
                        .fill(theme::ACCENT_CYAN_BTN),
                )
                .clicked()
            {
                match crate::tools::disable_fso_for_exe(&app.fso_exe_input) {
                    Ok(msg) => {
                        app.fso_exe_input.clear();
                        app.fso_disabled_list = crate::tools::list_fso_disabled_exes();
                        app.banner = Some((true, msg.clone()));
                        app.push_session_log(msg);
                    }
                    Err(err) => {
                        app.banner = Some((false, err));
                    }
                }
            }
            if ui.button("Atualizar").clicked() {
                app.fso_disabled_list = crate::tools::list_fso_disabled_exes();
            }
        });

        ui.add_space(8.0);
        if app.fso_disabled_list.is_empty() {
            ui.label(
                RichText::new("Nenhum jogo com FSO desativado manualmente.")
                    .size(12.0)
                    .color(theme::TEXT_MUTED),
            );
        } else {
            theme::inset_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let list = app.fso_disabled_list.clone();
                for exe in &list {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(exe).monospace().size(12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Restaurar").clicked() {
                                match crate::tools::restore_fso_for_exe(exe) {
                                    Ok(msg) => {
                                        app.fso_disabled_list =
                                            crate::tools::list_fso_disabled_exes();
                                        app.banner = Some((true, msg.clone()));
                                        app.push_session_log(msg);
                                    }
                                    Err(err) => {
                                        app.banner = Some((false, err));
                                    }
                                }
                            }
                        });
                    });
                }
            });
        }
    });

    ui.add_space(10.0);

    // C. Per-game DX12 Control Flow Guard (CFG)
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Control Flow Guard (CFG) por Jogo DX12")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            theme::pill_badge(
                ui,
                "Proteção Anti-Vanguard (VAN9002)",
                theme::WARNING_FG,
                theme::WARNING_BG,
            );
        });
        ui.label(
            RichText::new(
                "Desativa CFG apenas no .exe específico de um jogo DX12 para reduzir micro-stutters. Executáveis da Riot/Vanguard são bloqueados automaticamente.",
            )
            .size(12.0)
            .color(theme::TEXT_SECONDARY),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.cfg_exe_input)
                    .desired_width(300.0)
                    .hint_text("Ex.: Cyberpunk2077.exe ou bf1.exe"),
            );
            if ui
                .add_enabled(
                    app.elevated && !app.tools_busy,
                    egui::Button::new(RichText::new("Desativar CFG").color(Color32::WHITE))
                        .fill(theme::ACCENT_CYAN_BTN),
                )
                .on_disabled_hover_text("Requer execução como Administrador.")
                .clicked()
            {
                let target = app.cfg_exe_input.clone();
                app.tools_busy = true;
                let tx = app.tx.clone();
                let repaint_ctx = ctx.clone();
                std::thread::spawn(move || {
                    let (ok, text) = match crate::tools::disable_cfg_for_exe(&target) {
                        Ok(msg) => (true, msg),
                        Err(err) => (false, err),
                    };
                    let _ = tx.send(AppMsg::ToolBusyDone {
                        ok,
                        text,
                        refresh_cfg: ok,
                        refresh_shaders: false,
                        refresh_temp: false,
                    });
                    repaint_ctx.request_repaint();
                });
            }
            if ui
                .add_enabled(!app.tools_busy, egui::Button::new("Atualizar"))
                .clicked()
            {
                app.trigger_refresh_cfg(ctx);
            }
        });

        ui.add_space(8.0);
        if app.cfg_disabled_list.is_empty() {
            ui.label(
                RichText::new("Nenhum executável com CFG desativado por política individual.")
                    .size(12.0)
                    .color(theme::TEXT_MUTED),
            );
        } else {
            theme::inset_frame().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let list = app.cfg_disabled_list.clone();
                for exe in &list {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(exe).monospace().size(12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    app.elevated && !app.tools_busy,
                                    egui::Button::new("Restaurar CFG"),
                                )
                                .clicked()
                            {
                                let target = exe.clone();
                                app.tools_busy = true;
                                let tx = app.tx.clone();
                                let repaint_ctx = ctx.clone();
                                std::thread::spawn(move || {
                                    let (ok, text) =
                                        match crate::tools::restore_cfg_for_exe(&target) {
                                            Ok(msg) => (true, msg),
                                            Err(err) => (false, err),
                                        };
                                    let _ = tx.send(AppMsg::ToolBusyDone {
                                        ok,
                                        text,
                                        refresh_cfg: ok,
                                        refresh_shaders: false,
                                        refresh_temp: false,
                                    });
                                    repaint_ctx.request_repaint();
                                });
                            }
                        });
                    });
                }
            });
        }
    });
}

fn render_memory_storage_tab(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    // A. Standby List Cleaner + ReTrim NVMe side by side
    ui.columns(2, |columns| {
        // Left: RAM & Standby List Cleaner
        theme::card_frame().show(&mut columns[0], |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Limpador de Standby List (ISLC Nativo)")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new("Libera páginas em espera na RAM sem encerrar aplicativos.")
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(8.0);
            if let Some(ram) = &app.cached_ram_info {
                let ram_fraction = (ram.load_pct as f32 / 100.0).clamp(0.0, 1.0);
                ui.add(
                    egui::ProgressBar::new(ram_fraction)
                        .desired_height(8.0)
                        .fill(if ram.load_pct >= 80 {
                            theme::WARNING_FG
                        } else {
                            theme::ACCENT_CYAN_BTN
                        }),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!(
                        "Em uso: {:.1} GB ({}%)  •  Livre: {:.1} GB  •  Total: {:.1} GB",
                        ram.used_mb as f64 / 1024.0,
                        ram.load_pct,
                        ram.avail_mb as f64 / 1024.0,
                        ram.total_mb as f64 / 1024.0
                    ))
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            } else {
                ui.label(
                    RichText::new("Não foi possível ler o uso de memória RAM.")
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
            }
            ui.add_space(10.0);
            if ui
                .add_enabled(
                    app.elevated && !app.tools_busy,
                    egui::Button::new(
                        RichText::new("Limpar Standby List Agora").color(Color32::WHITE),
                    )
                    .fill(theme::ACCENT_CYAN_BTN),
                )
                .on_disabled_hover_text("Execute como Administrador para limpar a Standby List.")
                .clicked()
            {
                app.tools_busy = true;
                let tx = app.tx.clone();
                let repaint_ctx = ctx.clone();
                std::thread::spawn(move || {
                    let (ok, text) = match crate::sys::memory::purge_standby_list() {
                        Ok(msg) => (true, msg),
                        Err(err) => (false, err),
                    };
                    let _ = tx.send(AppMsg::ToolBusyDone {
                        ok,
                        text,
                        refresh_cfg: false,
                        refresh_shaders: false,
                        refresh_temp: false,
                    });
                    repaint_ctx.request_repaint();
                });
            }
        });

        // Right: On-Demand NVMe ReTrim
        theme::card_frame().show(&mut columns[1], |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Otimizar / ReTrim SSDs NVMe")
                    .size(14.5)
                    .strong()
                    .color(theme::TEXT_PRIMARY),
            );
            ui.label(
                RichText::new(
                    "Executa Optimize-Volume -ReTrim em todos os volumes NTFS/ReFS fixos. Recomendado periodicamente quando a manutenção ociosa está desativada.",
                )
                .size(12.0)
                .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(18.0);
            if ui
                .add_enabled(
                    app.elevated && !app.tools_busy,
                    egui::Button::new(
                        RichText::new("Executar ReTrim Agora").color(Color32::WHITE),
                    )
                    .fill(theme::SUCCESS_BTN),
                )
                .on_disabled_hover_text("Execute como Administrador para rodar ReTrim nos SSDs.")
                .clicked()
            {
                app.tools_busy = true;
                let tx = app.tx.clone();
                let repaint_ctx = ctx.clone();
                std::thread::spawn(move || {
                    let (ok, text) = match crate::tools::run_ssd_retrim_now() {
                        Ok(msg) => (true, msg),
                        Err(err) => (false, err),
                    };
                    let _ = tx.send(AppMsg::ToolBusyDone {
                        ok,
                        text,
                        refresh_cfg: false,
                        refresh_shaders: false,
                        refresh_temp: false,
                    });
                    repaint_ctx.request_repaint();
                });
            }
        });
    });

    ui.add_space(10.0);

    // B. Shader Cache Cleaner
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Limpador de Cache de Shaders (Sob Demanda)")
                        .size(14.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Use apenas ao trocar de driver de GPU ou se suspeitar de cache corrompido (os jogos recompilam shaders na primeira partida).",
                    )
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !app.confirm_clean_shaders {
                    if ui
                        .add_enabled(
                            !app.tools_busy,
                            egui::Button::new(
                                RichText::new("Limpar Shaders").color(Color32::WHITE),
                            )
                            .fill(theme::DANGER_BTN),
                        )
                        .clicked()
                    {
                        app.confirm_clean_shaders = true;
                    }
                } else {
                    if ui.button("Cancelar").clicked() {
                        app.confirm_clean_shaders = false;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirmar limpeza").strong().color(Color32::WHITE),
                            )
                            .fill(theme::DANGER_BTN),
                        )
                        .clicked()
                    {
                        app.confirm_clean_shaders = false;
                        app.tools_busy = true;
                        let tx = app.tx.clone();
                        let repaint_ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let (deleted, freed, skipped) = crate::tools::clean_shader_caches();
                            let mb = freed as f64 / (1024.0 * 1024.0);
                            let text = format!(
                                "Cache de shaders limpo: {deleted} arquivo(s) removido(s) ({mb:.1} MB liberados, {skipped} em uso ignorado(s))."
                            );
                            let _ = tx.send(AppMsg::ToolBusyDone {
                                ok: true,
                                text,
                                refresh_cfg: false,
                                refresh_shaders: true,
                                refresh_temp: false,
                            });
                            repaint_ctx.request_repaint();
                        });
                    }
                }
                if ui
                    .add_enabled(!app.tools_busy, egui::Button::new("Escanear"))
                    .clicked()
                {
                    app.trigger_scan_shaders(ctx);
                }
            });
        });

        ui.add_space(8.0);
        render_cache_table(ui, "shader_cache_grid", &app.shader_dirs);
    });

    ui.add_space(10.0);

    // C. Temp & Windows Update Cache Cleaner
    theme::card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new("Limpador de Temporários & Cache Windows Update")
                        .size(14.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(
                        "Remove arquivos em %TEMP%, Windows\\Temp e SoftwareDistribution\\Download, ignorando arquivos em uso.",
                    )
                    .size(12.0)
                    .color(theme::TEXT_SECONDARY),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !app.confirm_clean_temp {
                    if ui
                        .add_enabled(
                            !app.tools_busy,
                            egui::Button::new(
                                RichText::new("Limpar Temporários").color(Color32::WHITE),
                            )
                            .fill(theme::DANGER_BTN),
                        )
                        .clicked()
                    {
                        app.confirm_clean_temp = true;
                    }
                } else {
                    if ui.button("Cancelar").clicked() {
                        app.confirm_clean_temp = false;
                    }
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Confirmar limpeza").strong().color(Color32::WHITE),
                            )
                            .fill(theme::DANGER_BTN),
                        )
                        .clicked()
                    {
                        app.confirm_clean_temp = false;
                        app.tools_busy = true;
                        let tx = app.tx.clone();
                        let repaint_ctx = ctx.clone();
                        std::thread::spawn(move || {
                            let (deleted, freed, skipped) = crate::tools::clean_temp_caches();
                            let mb = freed as f64 / (1024.0 * 1024.0);
                            let text = format!(
                                "Temporários limpos: {deleted} arquivo(s) removido(s) ({mb:.1} MB liberados, {skipped} em uso ignorado(s))."
                            );
                            let _ = tx.send(AppMsg::ToolBusyDone {
                                ok: true,
                                text,
                                refresh_cfg: false,
                                refresh_shaders: false,
                                refresh_temp: true,
                            });
                            repaint_ctx.request_repaint();
                        });
                    }
                }
                if ui
                    .add_enabled(!app.tools_busy, egui::Button::new("Escanear"))
                    .clicked()
                {
                    app.trigger_scan_temp(ctx);
                }
            });
        });

        ui.add_space(8.0);
        render_cache_table(ui, "temp_cache_grid", &app.temp_dirs);
    });
}

fn render_cache_table(
    ui: &mut egui::Ui,
    grid_id: &str,
    directories: &[crate::tools::ShaderCacheDir],
) {
    if directories.is_empty() {
        ui.label(
            RichText::new("Nenhuma pasta encontrada.")
                .size(12.0)
                .color(theme::TEXT_MUTED),
        );
        return;
    }
    theme::inset_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        egui::Grid::new(grid_id)
            .num_columns(4)
            .spacing([16.0, 5.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(RichText::new("Origem").strong().size(11.5).color(theme::TEXT_MUTED));
                ui.label(RichText::new("Arquivos").strong().size(11.5).color(theme::TEXT_MUTED));
                ui.label(RichText::new("Tamanho").strong().size(11.5).color(theme::TEXT_MUTED));
                ui.label(RichText::new("Caminho").strong().size(11.5).color(theme::TEXT_MUTED));
                ui.end_row();

                for dir in directories {
                    let megabytes = dir.bytes as f64 / (1024.0 * 1024.0);
                    ui.label(RichText::new(&dir.label).size(12.0).color(theme::TEXT_PRIMARY));
                    ui.label(
                        RichText::new(dir.files.to_string())
                            .monospace()
                            .size(12.0)
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.label(
                        RichText::new(format!("{megabytes:.1} MB"))
                            .monospace()
                            .size(12.0)
                            .color(if megabytes >= 200.0 {
                                theme::WARNING_FG
                            } else {
                                theme::INFO_FG
                            }),
                    );
                    ui.label(
                        RichText::new(dir.path.display().to_string())
                            .monospace()
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    ui.end_row();
                }
            });
    });
}
