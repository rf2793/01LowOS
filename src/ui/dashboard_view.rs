use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke};

use crate::tweaks::{Category, TweakStatus};
use crate::ui::theme;
use crate::ui::{AppMsg, LowOsApp, StatusFilter, Tab, ToolsSubTab};

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    app.refresh_tools_diagnostics_if_stale(false);

    let mut applied_count = 0usize;
    let mut partial_count = 0usize;
    let mut not_applicable_count = 0usize;
    let mut backups_count = 0usize;

    for tweak in &app.catalog {
        let meta = tweak.meta();
        if *app.backup_flags.get(meta.id).unwrap_or(&false) {
            backups_count += 1;
        }
        match app.statuses.get(meta.id) {
            Some(TweakStatus::Applied) => applied_count += 1,
            Some(TweakStatus::Partial(_)) => partial_count += 1,
            Some(TweakStatus::NotApplicable(_)) => not_applicable_count += 1,
            _ => {}
        }
    }

    let applicable_total = app.catalog.len().saturating_sub(not_applicable_count);
    let pending_count = applicable_total.saturating_sub(applied_count);
    let progress_fraction = if applicable_total > 0 {
        applied_count as f32 / applicable_total as f32
    } else {
        0.0
    };
    let progress_percent = (progress_fraction * 100.0).round() as usize;

    egui::ScrollArea::vertical()
        .id_salt("dashboard_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Hero status + quick actions
            theme::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Estado Geral da Otimização")
                                .size(17.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{applied_count} de {applicable_total} melhorias aplicáveis ativas ({progress_percent}%) — {backups_count} backup(s) gravado(s)."
                            ))
                            .size(12.5)
                            .color(theme::TEXT_SECONDARY),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !app.checking_all,
                                egui::Button::new(
                                    RichText::new("Preset Jogos Seguro").strong().color(Color32::WHITE),
                                )
                                .fill(theme::SUCCESS_BTN),
                            )
                            .on_hover_text(
                                "Seleciona os ajustes seguros de maior impacto para jogos e abre a aba Otimizações para aplicar.",
                            )
                            .clicked()
                        {
                            app.select_safe_gaming_preset();
                            app.tab = Tab::Tweaks;
                            app.category_filter = None;
                            app.status_filter = StatusFilter::All;
                        }

                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Abrir Otimizações").color(Color32::WHITE),
                                )
                                .fill(theme::ACCENT_CYAN_BTN),
                            )
                            .clicked()
                        {
                            app.tab = Tab::Tweaks;
                        }

                        if ui
                            .add_enabled(
                                app.elevated && !app.tools_busy,
                                egui::Button::new("Limpar Standby RAM"),
                            )
                            .on_hover_text("Libera memória em espera (ISLC nativo em Rust).")
                            .on_disabled_hover_text("Requer execução como Administrador.")
                            .clicked()
                        {
                            app.tools_busy = true;
                            let sender = app.tx.clone();
                            let repaint_ctx = ctx.clone();
                            std::thread::spawn(move || {
                                let (ok, text) = match crate::sys::memory::purge_standby_list() {
                                    Ok(message) => (true, message),
                                    Err(error) => (false, error),
                                };
                                let _ = sender.send(AppMsg::ToolBusyDone {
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

                let bar_color = if applied_count == applicable_total && applicable_total > 0 {
                    theme::SUCCESS_FG
                } else {
                    theme::ACCENT_CYAN_BTN
                };
                ui.add(
                    egui::ProgressBar::new(progress_fraction)
                        .desired_height(10.0)
                        .fill(bar_color)
                        .animate(app.checking_all || !app.busy_tweaks.is_empty()),
                );

                ui.add_space(10.0);

                ui.columns(4, |columns| {
                    render_kpi_tile(
                        &mut columns[0],
                        "Aplicadas",
                        &applied_count.to_string(),
                        theme::SUCCESS_FG,
                        Some((StatusFilter::Applied, app)),
                    );
                    render_kpi_tile(
                        &mut columns[1],
                        "Parciais",
                        &partial_count.to_string(),
                        if partial_count > 0 {
                            theme::WARNING_FG
                        } else {
                            theme::TEXT_MUTED
                        },
                        Some((StatusFilter::Partial, app)),
                    );
                    render_kpi_tile(
                        &mut columns[2],
                        "Pendentes",
                        &pending_count.to_string(),
                        if pending_count > 0 {
                            theme::ACCENT_CYAN
                        } else {
                            theme::TEXT_MUTED
                        },
                        Some((StatusFilter::Pending, app)),
                    );
                    render_kpi_tile(
                        &mut columns[3],
                        "Backups Salvos",
                        &backups_count.to_string(),
                        theme::INFO_FG,
                        Some((StatusFilter::HasBackup, app)),
                    );
                });
            });

            // 2. Runtime alerts (only shown when active)
            if !app.cached_runtime_alerts.is_empty() {
                ui.add_space(10.0);
                let alerts = app.cached_runtime_alerts.clone();
                egui::Frame::NONE
                    .fill(Color32::from_rgb(35, 25, 16))
                    .stroke(Stroke::new(1.0_f32, theme::WARNING_FG.linear_multiply(0.55)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "Alertas de Runtime ({})",
                                    alerts.len()
                                ))
                                .strong()
                                .size(14.0)
                                .color(theme::WARNING_FG),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if !app.cached_runasadmin_entries.is_empty()
                                        && ui
                                            .small_button("Resolver Overlay / UIPI")
                                            .clicked()
                                    {
                                        app.tab = Tab::Tools;
                                        app.tools_sub_tab = ToolsSubTab::GamesCompat;
                                    }
                                },
                            );
                        });
                        ui.add_space(4.0);
                        for alert in &alerts {
                            let (tag_color, body_color) = if alert.severity_warning {
                                (theme::WARNING_FG, Color32::from_rgb(254, 243, 199))
                            } else {
                                (theme::INFO_FG, Color32::from_rgb(224, 242, 254))
                            };
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!("• [{}]", alert.title))
                                        .strong()
                                        .size(12.0)
                                        .color(tag_color),
                                );
                                ui.label(RichText::new(&alert.message).size(12.0).color(body_color));
                            });
                        }
                    });
            }

            ui.add_space(10.0);

            // 3. Live Gaming Health Grid
            theme::card_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("Saúde Gamer ao Vivo")
                                .size(15.0)
                                .strong()
                                .color(theme::TEXT_PRIMARY),
                        );
                        ui.label(
                            RichText::new("Telemetria local em tempo real (atualizada a cada 2s, sem impacto em FPS).")
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Atualizar agora").clicked() {
                            app.refresh_tools_diagnostics_if_stale(true);
                        }
                        if let Some(ram) = &app.cached_ram_info {
                            theme::pill_badge(
                                ui,
                                &format!(
                                    "RAM: {:.1} / {:.1} GB ({}%)",
                                    ram.used_mb as f64 / 1024.0,
                                    ram.total_mb as f64 / 1024.0,
                                    ram.load_pct
                                ),
                                theme::INFO_FG,
                                theme::INFO_BG,
                            );
                        }
                    });
                });

                ui.add_space(10.0);

                let items = app.cached_gaming_health.clone();
                let column_count = if ui.available_width() >= 860.0 { 4 } else { 3 };
                for chunk in items.chunks(column_count) {
                    ui.columns(column_count, |columns| {
                        for (index, item) in chunk.iter().enumerate() {
                            let status_color = if item.ok {
                                theme::SUCCESS_FG
                            } else {
                                theme::WARNING_FG
                            };
                            let tile_response = egui::Frame::NONE
                                .fill(theme::BG_SURFACE_DEEP)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(10, 8))
                                .show(&mut columns[index], |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        theme::paint_status_dot(ui, status_color);
                                        ui.label(
                                            RichText::new(item.label)
                                                .size(11.5)
                                                .color(theme::TEXT_SECONDARY),
                                        );
                                    });
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(&item.detail)
                                            .size(12.5)
                                            .strong()
                                            .color(if item.ok {
                                                theme::TEXT_PRIMARY
                                            } else {
                                                theme::WARNING_FG
                                            }),
                                    );
                                });
                            theme::paint_left_accent_stripe(
                                &columns[index],
                                tile_response.response.rect,
                                status_color,
                            );
                        }
                    });
                    ui.add_space(6.0);
                }
            });

            ui.add_space(10.0);

            // 4. Category Overview Grid (clickable -> jumps straight into filtered Tweaks tab)
            theme::card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new("Categorias de Otimização")
                        .size(15.0)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new("Clique em qualquer categoria para gerenciar seus ajustes diretamente.")
                        .size(11.5)
                        .color(theme::TEXT_SECONDARY),
                );
                ui.add_space(10.0);

                let categories = Category::all();
                let mut selected_category: Option<Category> = None;

                for pair in categories.chunks(2) {
                    ui.columns(2, |columns| {
                        for (col_index, &category) in pair.iter().enumerate() {
                            let mut cat_applied = 0usize;
                            let mut cat_partial = 0usize;
                            let mut cat_applicable = 0usize;
                            for tweak in &app.catalog {
                                let meta = tweak.meta();
                                if meta.category != category {
                                    continue;
                                }
                                match app.statuses.get(meta.id) {
                                    Some(TweakStatus::NotApplicable(_)) => {}
                                    Some(TweakStatus::Applied) => {
                                        cat_applied += 1;
                                        cat_applicable += 1;
                                    }
                                    Some(TweakStatus::Partial(_)) => {
                                        cat_partial += 1;
                                        cat_applicable += 1;
                                    }
                                    _ => {
                                        cat_applicable += 1;
                                    }
                                }
                            }
                            let cat_fraction = if cat_applicable > 0 {
                                cat_applied as f32 / cat_applicable as f32
                            } else {
                                1.0
                            };
                            let accent = if cat_partial > 0 {
                                theme::WARNING_FG
                            } else if cat_applied == cat_applicable && cat_applicable > 0 {
                                theme::SUCCESS_FG
                            } else {
                                theme::ACCENT_CYAN
                            };

                            let frame_out = egui::Frame::NONE
                                .fill(theme::BG_SURFACE_DEEP)
                                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(8))
                                .inner_margin(Margin::symmetric(12, 9))
                                .show(&mut columns[col_index], |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(category.label())
                                                .strong()
                                                .size(13.0)
                                                .color(theme::TEXT_PRIMARY),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "{cat_applied}/{cat_applicable}"
                                                    ))
                                                    .size(12.0)
                                                    .strong()
                                                    .color(accent),
                                                );
                                                if cat_partial > 0 {
                                                    theme::pill_badge(
                                                        ui,
                                                        &format!("{cat_partial} parcial"),
                                                        theme::WARNING_FG,
                                                        theme::WARNING_BG,
                                                    );
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(5.0);
                                    ui.add(
                                        egui::ProgressBar::new(cat_fraction)
                                            .desired_height(5.0)
                                            .fill(accent),
                                    );
                                });
                            let interact = columns[col_index].interact(
                                frame_out.response.rect,
                                columns[col_index].id().with(("cat_card", category.label())),
                                egui::Sense::click(),
                            );
                            if interact.hovered() {
                                columns[col_index].ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                columns[col_index].painter().rect_stroke(
                                    frame_out.response.rect,
                                    CornerRadius::same(8),
                                    Stroke::new(1.0_f32, theme::ACCENT_CYAN.linear_multiply(0.7)),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            if interact.clicked() {
                                selected_category = Some(category);
                            }
                        }
                    });
                    ui.add_space(6.0);
                }

                if let Some(category) = selected_category {
                    app.category_filter = Some(category);
                    app.status_filter = StatusFilter::All;
                    app.tab = Tab::Tweaks;
                }
            });
        });
}

fn render_kpi_tile(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    accent: Color32,
    jump_filter: Option<(StatusFilter, &mut LowOsApp)>,
) {
    let frame_out = egui::Frame::NONE
        .fill(theme::BG_SURFACE_DEEP)
        .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(RichText::new(label).size(11.5).color(theme::TEXT_SECONDARY));
            ui.add_space(2.0);
            ui.label(RichText::new(value).size(20.0).strong().color(accent));
        });

    if let Some((filter, app)) = jump_filter {
        let response = ui.interact(
            frame_out.response.rect,
            ui.id().with(("kpi", label)),
            egui::Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            ui.painter().rect_stroke(
                frame_out.response.rect,
                CornerRadius::same(8),
                Stroke::new(1.0_f32, accent.linear_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }
        if response.clicked() {
            app.category_filter = None;
            app.status_filter = filter;
            app.tab = Tab::Tweaks;
        }
    }
}
