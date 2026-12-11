use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

use crate::tweaks::{Category, RiskLevel, TweakStatus};
use crate::ui::theme;
use crate::ui::{LowOsApp, StatusFilter};

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let catalog = app.catalog.clone();
    let query_lower = app.search_query.trim().to_ascii_lowercase();

    let visible_items: Vec<(String, RiskLevel, bool)> = catalog
        .iter()
        .filter_map(|tweak| {
            let meta = tweak.meta();
            if let Some(category) = app.category_filter {
                if meta.category != category {
                    return None;
                }
            }
            let status = app
                .statuses
                .get(meta.id)
                .cloned()
                .unwrap_or(TweakStatus::NotApplied);
            let has_backup = *app.backup_flags.get(meta.id).unwrap_or(&false);
            if !matches_status_filter(app.status_filter, &status, has_backup) {
                return None;
            }
            if !query_lower.is_empty() && !matches_query(meta, &query_lower) {
                return None;
            }
            Some((
                meta.id.to_string(),
                meta.risk,
                matches!(status, TweakStatus::NotApplicable(_)),
            ))
        })
        .collect();

    // 1. Secondary left rail: Categories + Presets
    egui::SidePanel::left("tweaks_category_rail")
        .resizable(false)
        .exact_width(218.0)
        .frame(
            egui::Frame::NONE
                .fill(theme::BG_SIDEBAR)
                .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(10)),
        )
        .show_inside(ui, |ui| {
            theme::sidebar_group_label(ui, "CATEGORIAS");
            ui.add_space(6.0);

            egui::ScrollArea::vertical()
                .id_salt("category_rail_scroll")
                .max_height((ui.available_height() - 142.0).max(160.0))
                .show(ui, |ui| {
                    let (all_applied, all_partial, all_applicable) = count_for_category(app, None);
                    if render_category_row(
                        ui,
                        "Todas",
                        all_applied,
                        all_partial,
                        all_applicable,
                        app.category_filter.is_none(),
                    )
                    .clicked()
                    {
                        app.category_filter = None;
                    }
                    ui.add_space(2.0);

                    for &category in Category::all() {
                        let (cat_applied, cat_partial, cat_applicable) =
                            count_for_category(app, Some(category));
                        if render_category_row(
                            ui,
                            category.label(),
                            cat_applied,
                            cat_partial,
                            cat_applicable,
                            app.category_filter == Some(category),
                        )
                        .clicked()
                        {
                            app.category_filter = Some(category);
                        }
                        ui.add_space(2.0);
                    }
                });

            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let half_width = (ui.available_width() - 6.0) * 0.5;
                    if ui
                        .add_enabled(
                            !app.selected_tweaks.is_empty(),
                            egui::Button::new("Salvar")
                                .min_size(Vec2::new(half_width, 28.0)),
                        )
                        .on_hover_text(format!("Salvar seleção em {}", app.preset_path))
                        .clicked()
                    {
                        save_user_preset(app);
                    }
                    if ui
                        .add(
                            egui::Button::new("Carregar")
                                .min_size(Vec2::new(half_width, 28.0)),
                        )
                        .on_hover_text(format!("Carregar seleção de {}", app.preset_path))
                        .clicked()
                    {
                        load_user_preset(app);
                    }
                });
                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        !app.checking_all,
                        egui::Button::new(
                            RichText::new("Preset Jogos Seguro")
                                .strong()
                                .color(Color32::WHITE),
                        )
                        .fill(theme::SUCCESS_BTN)
                        .min_size(Vec2::new(ui.available_width(), 32.0)),
                    )
                    .on_hover_text(
                        "Seleciona os ajustes de maior impacto real para jogos sem desligar Wi-Fi, impressora, SMB, UAC ou SmartScreen.",
                    )
                    .on_disabled_hover_text("Aguarde a verificação inicial terminar...")
                    .clicked()
                {
                    app.select_safe_gaming_preset();
                }
                ui.add_space(4.0);
                theme::sidebar_group_label(ui, "PRESETS");
                ui.add_space(4.0);
                ui.separator();
            });
        });

    // 2. Contextual bottom batch action bar (only shown when items are selected)
    let selected_count = app.selected_tweaks.len();
    if selected_count > 0 {
        let selected_with_backup = app
            .selected_tweaks
            .iter()
            .filter(|id| *app.backup_flags.get(*id).unwrap_or(&false))
            .count();

        egui::TopBottomPanel::bottom("tweaks_batch_bar")
            .frame(
                egui::Frame::NONE
                    .fill(theme::ACCENT_CYAN_SOFT_BG)
                    .stroke(Stroke::new(1.0_f32, theme::ACCENT_CYAN.linear_multiply(0.6)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{selected_count} melhoria(s) selecionada(s)"))
                            .strong()
                            .size(13.5)
                            .color(theme::TEXT_PRIMARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !app.checking_all,
                                egui::Button::new(
                                    RichText::new(format!("Aplicar ({selected_count})"))
                                        .strong()
                                        .color(Color32::WHITE),
                                )
                                .fill(theme::ACCENT_CYAN_BTN),
                            )
                            .on_disabled_hover_text("Aguarde a verificação inicial terminar...")
                            .clicked()
                        {
                            let batch: Vec<_> = catalog
                                .iter()
                                .filter(|tweak| {
                                    let meta = tweak.meta();
                                    app.selected_tweaks.contains(meta.id)
                                        && (!meta.requires_admin || app.elevated)
                                        && !matches!(
                                            app.statuses.get(meta.id),
                                            Some(TweakStatus::NotApplicable(_))
                                        )
                                })
                                .cloned()
                                .collect();
                            app.request_batch_apply(batch, ctx);
                        }

                        if selected_with_backup > 0
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(format!(
                                            "Reverter ({selected_with_backup})"
                                        ))
                                        .color(Color32::WHITE),
                                    )
                                    .fill(theme::DANGER_BTN),
                                )
                                .clicked()
                        {
                            let batch: Vec<_> = catalog
                                .iter()
                                .filter(|tweak| {
                                    let meta = tweak.meta();
                                    app.selected_tweaks.contains(meta.id)
                                        && *app.backup_flags.get(meta.id).unwrap_or(&false)
                                        && (!meta.requires_admin || app.elevated)
                                })
                                .cloned()
                                .collect();
                            app.trigger_batch_tweaks(batch, false, ctx);
                        }

                        if ui.button("Limpar seleção").clicked() {
                            app.selected_tweaks.clear();
                        }
                    });
                });
            });
    }

    // 3. Main tweaks list workspace
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.inner_margin(Margin {
            left: 12,
            right: 0,
            top: 0,
            bottom: 0,
        }))
        .show_inside(ui, |ui| {
            // Security-sensitive confirmation banner
            if app.pending_sensitive_single.is_some() || app.pending_sensitive_batch.is_some() {
                let includes_defender_off = app.pending_sensitive_includes_defender_off();
                let is_single_defender = app
                    .pending_sensitive_single
                    .as_ref()
                    .is_some_and(|tweak| tweak.meta().id == "sys.defender_realtime_off");
                let defender_guards = app.cached_defender_guards;
                let defender_guards_block =
                    includes_defender_off && defender_guards.blocks_disable_tweak();

                egui::Frame::NONE
                    .fill(theme::DANGER_BG)
                    .stroke(Stroke::new(1.0_f32, theme::DANGER_FG))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::same(12))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(
                                "Atenção: a ação abaixo DESLIGA proteções de segurança do Windows:",
                            )
                            .strong()
                            .color(Color32::from_rgb(254, 202, 202)),
                        );
                        ui.add_space(4.0);
                        for name in &app.pending_sensitive_names {
                            ui.label(
                                RichText::new(format!("• {name}"))
                                    .size(12.0)
                                    .color(Color32::from_rgb(254, 226, 226)),
                            );
                        }

                        if includes_defender_off {
                            ui.add_space(8.0);
                            if defender_guards_block {
                                egui::Frame::NONE
                                    .fill(theme::WARNING_BG)
                                    .stroke(Stroke::new(1.0_f32, theme::WARNING_FG))
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(Margin::same(10))
                                    .show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.label(
                                            RichText::new(
                                                "Passo obrigatório antes de desativar os motores do Windows Defender:",
                                            )
                                            .strong()
                                            .size(12.2)
                                            .color(theme::WARNING_FG),
                                        );
                                        ui.add_space(4.0);
                                        ui.horizontal_wrapped(|ui| {
                                            theme::pill_badge(
                                                ui,
                                                if defender_guards.realtime_protection_enabled {
                                                    "Proteção em tempo real: ATIVA"
                                                } else {
                                                    "Proteção em tempo real: Desativada"
                                                },
                                                if defender_guards.realtime_protection_enabled {
                                                    theme::DANGER_FG
                                                } else {
                                                    theme::SUCCESS_FG
                                                },
                                                if defender_guards.realtime_protection_enabled {
                                                    theme::DANGER_BG
                                                } else {
                                                    theme::SUCCESS_BG
                                                },
                                            );
                                            theme::pill_badge(
                                                ui,
                                                if defender_guards.tamper_protection_enabled {
                                                    "Proteção contra adulterações: ATIVA"
                                                } else {
                                                    "Proteção contra adulterações: Desativada"
                                                },
                                                if defender_guards.tamper_protection_enabled {
                                                    theme::DANGER_FG
                                                } else {
                                                    theme::SUCCESS_FG
                                                },
                                                if defender_guards.tamper_protection_enabled {
                                                    theme::DANGER_BG
                                                } else {
                                                    theme::SUCCESS_BG
                                                },
                                            );
                                        });
                                        ui.add_space(5.0);
                                        ui.label(
                                            RichText::new(
                                                "1. Clique em 'Abrir Segurança do Windows' abaixo (ambas as opções ficam na mesma tela).\n2. Desligue manualmente 'Proteção em tempo real' e 'Proteção contra adulterações'.\n3. Volte aqui e clique em 'Reverificar travas' — quando ambas estiverem Desativadas, confirme para desativar os motores restantes (comportamental, IOAV, scripts, arquivos, rede e nuvem MAPS) sem bloqueio do Defender.",
                                            )
                                            .size(11.8)
                                            .color(Color32::from_rgb(254, 243, 199)),
                                        );
                                        ui.add_space(6.0);
                                        ui.horizontal(|ui| {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("Abrir Segurança do Windows")
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                    )
                                                    .fill(theme::WARNING_BTN),
                                                )
                                                .clicked()
                                            {
                                                if let Err(err) =
                                                    crate::tools::open_windows_defender_threat_settings(
                                                    )
                                                {
                                                    app.banner = Some((false, err));
                                                }
                                            }
                                            let recheck_label = if app.defender_guards_checking {
                                                "Verificando..."
                                            } else {
                                                "Reverificar travas"
                                            };
                                            if ui
                                                .add_enabled(
                                                    !app.defender_guards_checking,
                                                    egui::Button::new(recheck_label),
                                                )
                                                .clicked()
                                            {
                                                app.trigger_refresh_defender_guards(ctx, true);
                                            }
                                        });
                                    });
                            } else {
                                theme::pill_badge(
                                    ui,
                                    "Travas do Defender desativadas — pronto para aplicar os motores restantes",
                                    theme::SUCCESS_FG,
                                    theme::SUCCESS_BG,
                                );
                            }
                        }

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui.button("Cancelar").clicked() {
                                app.cancel_pending_sensitive();
                            }
                            let confirm_blocked = is_single_defender
                                && (defender_guards_block || app.defender_guards_checking);
                            let confirm_label = if defender_guards_block && !is_single_defender {
                                "Confirmar lote (Defender requer os 2 passos acima)"
                            } else {
                                "Confirmar aplicação mesmo assim"
                            };
                            if ui
                                .add_enabled(
                                    !confirm_blocked,
                                    egui::Button::new(
                                        RichText::new(confirm_label)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(theme::DANGER_BTN),
                                )
                                .on_disabled_hover_text(
                                    "Desative primeiro 'Proteção em tempo real' e 'Proteção contra adulterações' na Segurança do Windows e clique em 'Reverificar travas'.",
                                )
                                .clicked()
                            {
                                app.confirm_pending_sensitive(ctx);
                            }
                        });
                    });
                ui.add_space(10.0);
            }

            // Single clean toolbar: Search + Status Filter + Selection Menu
            theme::compact_card_frame().show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.search_query)
                            .desired_width(250.0)
                            .hint_text("Buscar nome, id, registro ou serviço..."),
                    );
                    if !app.search_query.is_empty() && ui.small_button("×").clicked() {
                        app.search_query.clear();
                    }

                    ui.separator();

                    for (filter, label) in [
                        (StatusFilter::All, "Todas"),
                        (StatusFilter::Pending, "Pendentes"),
                        (StatusFilter::Partial, "Parciais"),
                        (StatusFilter::Applied, "Aplicadas"),
                        (StatusFilter::HasBackup, "Backup"),
                    ] {
                        if theme::segmented_tab(ui, app.status_filter == filter, label).clicked() {
                            app.status_filter = filter;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.menu_button("Lote...", |ui| {
                            if ui
                                .add_enabled(
                                    !app.checking_all,
                                    egui::Button::new("Selecionar tudo (todas as categorias)"),
                                )
                                .on_hover_text(
                                    "Marca todas as otimizações aplicáveis do catálogo (exceto power.plan_01lowos quando power.balanced_io_max está disponível).",
                                )
                                .clicked()
                            {
                                select_all_applicable(app, &catalog);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    !app.checking_all,
                                    egui::Button::new("Selecionar visíveis (filtro atual)"),
                                )
                                .on_hover_text(
                                    "Marca apenas as otimizações exibidas no filtro/categoria atual.",
                                )
                                .clicked()
                            {
                                select_visible_applicable(app, &visible_items);
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    !app.checking_all,
                                    egui::Button::new("Selecionar apenas Risco Baixo"),
                                )
                                .clicked()
                            {
                                for (id, risk, is_na) in &visible_items {
                                    if *risk == RiskLevel::Low && !*is_na {
                                        app.selected_tweaks.insert(id.clone());
                                    }
                                }
                                ui.close_menu();
                            }
                            if ui
                                .add_enabled(
                                    !app.checking_all,
                                    egui::Button::new("Selecionar Preset Jogos Seguro"),
                                )
                                .clicked()
                            {
                                app.select_safe_gaming_preset();
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui
                                .add_enabled(
                                    !app.selected_tweaks.is_empty(),
                                    egui::Button::new("Limpar seleção"),
                                )
                                .clicked()
                            {
                                app.selected_tweaks.clear();
                                ui.close_menu();
                            }
                        });

                        if ui
                            .add_enabled(
                                !app.checking_all,
                                egui::Button::new("Selecionar tudo"),
                            )
                            .on_hover_text(
                                "Marca todas as otimizações aplicáveis (evita conflito de plano de energia com power.plan_01lowos).",
                            )
                            .on_disabled_hover_text("Aguarde a verificação inicial terminar...")
                            .clicked()
                        {
                            select_all_applicable(app, &catalog);
                        }
                    });
                });
            });

            ui.add_space(6.0);

            // Context header line
            ui.horizontal(|ui| {
                let category_heading = app
                    .category_filter
                    .map(|cat| cat.label())
                    .unwrap_or("Todas as Categorias");
                ui.label(
                    RichText::new(category_heading)
                        .size(14.5)
                        .strong()
                        .color(theme::TEXT_PRIMARY),
                );
                ui.label(
                    RichText::new(format!("• {} item(ns) exibido(s)", visible_items.len()))
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
            });
            ui.add_space(6.0);

            // Scrollable cards list
            egui::ScrollArea::vertical()
                .id_salt("tweaks_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut rendered_count = 0usize;

                    for tweak in &catalog {
                        let meta = tweak.meta();
                        if let Some(category) = app.category_filter {
                            if meta.category != category {
                                continue;
                            }
                        }
                        let status = app
                            .statuses
                            .get(meta.id)
                            .cloned()
                            .unwrap_or(TweakStatus::NotApplied);
                        let has_backup = *app.backup_flags.get(meta.id).unwrap_or(&false);
                        if !matches_status_filter(app.status_filter, &status, has_backup) {
                            continue;
                        }
                        if !query_lower.is_empty() && !matches_query(meta, &query_lower) {
                            continue;
                        }

                        rendered_count += 1;
                        let is_busy = app.busy_tweaks.contains(meta.id);
                        let is_selected = app.selected_tweaks.contains(meta.id);
                        let (status_fg, status_bg, stripe_color) = status_colors(&status);

                        let card_stroke = if is_selected {
                            Stroke::new(1.0_f32, theme::ACCENT_CYAN.linear_multiply(0.75))
                        } else {
                            Stroke::new(1.0_f32, theme::BORDER_SUBTLE)
                        };

                        let card_out = egui::Frame::NONE
                            .fill(theme::BG_SURFACE)
                            .stroke(card_stroke)
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(Margin {
                                left: 14,
                                right: 12,
                                top: 10,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    let mut checked = is_selected;
                                    if ui.checkbox(&mut checked, "").changed() {
                                        if checked {
                                            app.selected_tweaks.insert(meta.id.to_string());
                                        } else {
                                            app.selected_tweaks.remove(meta.id);
                                        }
                                    }

                                    let actions_reserved_width = 275.0;
                                    let text_width =
                                        (ui.available_width() - actions_reserved_width).max(240.0);

                                    ui.allocate_ui_with_layout(
                                        Vec2::new(text_width, 0.0),
                                        egui::Layout::top_down(egui::Align::LEFT),
                                        |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                ui.label(
                                                    RichText::new(meta.name)
                                                        .strong()
                                                        .size(13.8)
                                                        .color(theme::TEXT_PRIMARY),
                                                );
                                            });
                                            ui.add_space(4.0);
                                            ui.horizontal_wrapped(|ui| {
                                                theme::pill_badge(
                                                    ui,
                                                    &status.label(),
                                                    status_fg,
                                                    status_bg,
                                                );
                                                if app.category_filter.is_none() {
                                                    theme::pill_badge(
                                                        ui,
                                                        meta.category.label(),
                                                        theme::INFO_FG,
                                                        theme::INFO_BG,
                                                    );
                                                }
                                                match meta.risk {
                                                    RiskLevel::Low => {}
                                                    RiskLevel::Medium => theme::pill_badge(
                                                        ui,
                                                        "Risco Médio",
                                                        theme::WARNING_FG,
                                                        theme::WARNING_BG,
                                                    ),
                                                    RiskLevel::High => theme::pill_badge(
                                                        ui,
                                                        "Risco Alto",
                                                        theme::DANGER_FG,
                                                        theme::DANGER_BG,
                                                    ),
                                                }
                                                if meta.requires_reboot {
                                                    theme::pill_badge(
                                                        ui,
                                                        "Reinício",
                                                        theme::PURPLE_FG,
                                                        theme::PURPLE_BG,
                                                    );
                                                }
                                                if has_backup {
                                                    theme::pill_badge(
                                                        ui,
                                                        "Backup",
                                                        theme::SUCCESS_FG,
                                                        theme::SUCCESS_BG,
                                                    );
                                                }
                                            });
                                            ui.add_space(5.0);
                                            ui.label(
                                                RichText::new(meta.description)
                                                    .size(12.2)
                                                    .color(theme::TEXT_SECONDARY),
                                            );
                                            if meta.id == "sys.defender_realtime_off"
                                                && !matches!(
                                                    status,
                                                    TweakStatus::Applied
                                                        | TweakStatus::NotApplicable(_)
                                                )
                                                && app.cached_defender_guards.blocks_disable_tweak()
                                            {
                                                let guards = app.cached_defender_guards;
                                                let badge_text = if guards.tamper_protection_enabled
                                                    && guards.realtime_protection_enabled
                                                {
                                                    "Pré-requisito: desligue 'Proteção em tempo real' e 'Proteção contra adulterações'"
                                                } else if guards.tamper_protection_enabled {
                                                    "Pré-requisito: desligue 'Proteção contra adulterações'"
                                                } else {
                                                    "Pré-requisito: desligue 'Proteção em tempo real'"
                                                };
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    theme::pill_badge(
                                                        ui,
                                                        badge_text,
                                                        theme::WARNING_FG,
                                                        theme::WARNING_BG,
                                                    );
                                                    if ui
                                                        .small_button("Abrir Segurança do Windows")
                                                        .clicked()
                                                    {
                                                        if let Err(err) =
                                                            crate::tools::open_windows_defender_threat_settings(
                                                            )
                                                        {
                                                            app.banner = Some((false, err));
                                                        }
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            !app.defender_guards_checking,
                                                            egui::Button::new(
                                                                if app.defender_guards_checking {
                                                                    "Verificando..."
                                                                } else {
                                                                    "Reverificar"
                                                                },
                                                            )
                                                            .small(),
                                                        )
                                                        .clicked()
                                                    {
                                                        app.trigger_refresh_defender_guards(
                                                            ctx, true,
                                                        );
                                                    }
                                                });
                                            }
                                        },
                                    );

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Min),
                                        |ui| {
                                            let status_known = app.statuses.contains_key(meta.id);
                                            let can_apply = !is_busy
                                                && status_known
                                                && (!meta.requires_admin || app.elevated)
                                                && !matches!(status, TweakStatus::NotApplicable(_));
                                            let can_revert = !is_busy
                                                && (!meta.requires_admin || app.elevated)
                                                && has_backup;
                                            let show_reset_default = !has_backup
                                                && matches!(
                                                    status,
                                                    TweakStatus::Applied | TweakStatus::Partial(_)
                                                )
                                                && tweak.can_reset_default();

                                            let is_applied = matches!(status, TweakStatus::Applied);
                                            let apply_label = if is_busy {
                                                "..."
                                            } else if is_applied {
                                                "Reaplicar"
                                            } else {
                                                "Aplicar"
                                            };
                                            let apply_fill = if is_applied {
                                                theme::BG_SURFACE_ALT
                                            } else {
                                                theme::ACCENT_CYAN_BTN
                                            };

                                            if ui
                                                .add_enabled(
                                                    can_apply,
                                                    egui::Button::new(
                                                        RichText::new(apply_label).color(
                                                            if is_applied {
                                                                theme::TEXT_PRIMARY
                                                            } else {
                                                                Color32::WHITE
                                                            },
                                                        ),
                                                    )
                                                    .fill(apply_fill),
                                                )
                                                .on_disabled_hover_text(if is_busy {
                                                    "Operação em andamento..."
                                                } else if !status_known {
                                                    "Verificando status inicial..."
                                                } else if matches!(
                                                    status,
                                                    TweakStatus::NotApplicable(_)
                                                ) {
                                                    "Não aplicável neste computador/hardware."
                                                } else {
                                                    "Execute o 01LowOS como Administrador para aplicar."
                                                })
                                                .clicked()
                                            {
                                                app.request_apply_tweak(tweak.clone(), ctx);
                                            }

                                            if show_reset_default {
                                                let can_reset = !is_busy
                                                    && (!meta.requires_admin || app.elevated);
                                                if ui
                                                    .add_enabled(
                                                        can_reset,
                                                        egui::Button::new("Padrão Win")
                                                            .fill(theme::WARNING_BTN),
                                                    )
                                                    .on_hover_text(
                                                        "Sem backup local: restaura para os valores padrão do Windows.",
                                                    )
                                                    .clicked()
                                                {
                                                    app.trigger_reset_default_tweak(
                                                        tweak.clone(),
                                                        ctx,
                                                    );
                                                }
                                            } else if has_backup
                                                && ui
                                                    .add_enabled(
                                                        can_revert,
                                                        egui::Button::new("Reverter")
                                                            .fill(theme::DANGER_BG),
                                                    )
                                                    .on_hover_text(
                                                        "Restaura o estado original salvo no backup.",
                                                    )
                                                    .clicked()
                                            {
                                                app.trigger_revert_tweak(tweak.clone(), ctx);
                                            }

                                            let is_open = app.expanded_details.contains(meta.id);
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new(if is_open {
                                                            "Ocultar"
                                                        } else {
                                                            "Detalhes"
                                                        })
                                                        .size(12.0)
                                                        .color(theme::TEXT_SECONDARY),
                                                    )
                                                    .fill(Color32::TRANSPARENT)
                                                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE)),
                                                )
                                                .on_hover_text(if is_open {
                                                    "Ocultar detalhes técnicos"
                                                } else {
                                                    "Ver ID e detalhes técnicos"
                                                })
                                                .clicked()
                                            {
                                                if is_open {
                                                    app.expanded_details.remove(meta.id);
                                                } else {
                                                    app.expanded_details
                                                        .insert(meta.id.to_string());
                                                }
                                            }
                                        },
                                    );
                                });

                                if app.expanded_details.contains(meta.id) {
                                    ui.add_space(8.0);
                                    theme::inset_frame().show(ui, |ui| {
                                        ui.set_min_width(ui.available_width());
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(format!("ID: {}", meta.id))
                                                    .monospace()
                                                    .size(11.5)
                                                    .color(theme::ACCENT_CYAN),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "• Categoria: {}  • Risco: {}  • Admin: {}",
                                                    meta.category.label(),
                                                    meta.risk.label(),
                                                    if meta.requires_admin { "Sim" } else { "Não" }
                                                ))
                                                .size(11.5)
                                                .color(theme::TEXT_MUTED),
                                            );
                                        });
                                        if !meta.details.is_empty() {
                                            ui.add_space(4.0);
                                            for detail in &meta.details {
                                                ui.label(
                                                    RichText::new(format!("• {detail}"))
                                                        .monospace()
                                                        .size(11.0)
                                                        .color(theme::TEXT_SECONDARY),
                                                );
                                            }
                                        }
                                    });
                                }
                            });

                        theme::paint_left_accent_stripe(ui, card_out.response.rect, stripe_color);
                        ui.add_space(6.0);
                    }

                    if rendered_count == 0 {
                        ui.add_space(36.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(
                                    "Nenhuma melhoria corresponde aos filtros selecionados.",
                                )
                                .size(14.0)
                                .color(theme::TEXT_SECONDARY),
                            );
                            ui.add_space(8.0);
                            if ui.button("Limpar filtros").clicked() {
                                app.search_query.clear();
                                app.category_filter = None;
                                app.status_filter = StatusFilter::All;
                            }
                        });
                    }
                });
        });
}

fn status_colors(status: &TweakStatus) -> (Color32, Color32, Color32) {
    match status {
        TweakStatus::Applied => (theme::SUCCESS_FG, theme::SUCCESS_BG, theme::SUCCESS_FG),
        TweakStatus::NotApplied => (theme::NEUTRAL_FG, theme::NEUTRAL_BG, theme::BORDER_STRONG),
        TweakStatus::Partial(_) => (theme::WARNING_FG, theme::WARNING_BG, theme::WARNING_FG),
        TweakStatus::NotApplicable(_) => (
            theme::TEXT_MUTED,
            Color32::from_rgb(20, 26, 36),
            theme::BORDER_SUBTLE,
        ),
        TweakStatus::Error(_) => (theme::DANGER_FG, theme::DANGER_BG, theme::DANGER_FG),
    }
}

fn matches_status_filter(filter: StatusFilter, status: &TweakStatus, has_backup: bool) -> bool {
    match filter {
        StatusFilter::All => true,
        StatusFilter::Applied => matches!(status, TweakStatus::Applied),
        StatusFilter::Partial => matches!(status, TweakStatus::Partial(_)),
        StatusFilter::Pending => !matches!(
            status,
            TweakStatus::Applied | TweakStatus::NotApplicable(_)
        ),
        StatusFilter::HasBackup => has_backup,
    }
}

fn matches_query(meta: &crate::tweaks::TweakMeta, query_lower: &str) -> bool {
    meta.id.to_ascii_lowercase().contains(query_lower)
        || meta.name.to_ascii_lowercase().contains(query_lower)
        || meta.description.to_ascii_lowercase().contains(query_lower)
        || meta
            .details
            .iter()
            .any(|detail| detail.to_ascii_lowercase().contains(query_lower))
}

fn count_for_category(app: &LowOsApp, category: Option<Category>) -> (usize, usize, usize) {
    let mut applied = 0usize;
    let mut partial = 0usize;
    let mut applicable = 0usize;
    for tweak in &app.catalog {
        let meta = tweak.meta();
        if let Some(target_category) = category {
            if meta.category != target_category {
                continue;
            }
        }
        match app.statuses.get(meta.id) {
            Some(TweakStatus::NotApplicable(_)) => {}
            Some(TweakStatus::Applied) => {
                applied += 1;
                applicable += 1;
            }
            Some(TweakStatus::Partial(_)) => {
                partial += 1;
                applicable += 1;
            }
            _ => {
                applicable += 1;
            }
        }
    }
    (applied, partial, applicable)
}

fn render_category_row(
    ui: &mut egui::Ui,
    label: &str,
    applied: usize,
    partial: usize,
    applicable: usize,
    selected: bool,
) -> egui::Response {
    let fill = if selected {
        theme::ACCENT_CYAN_SOFT_BG
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0_f32, theme::ACCENT_CYAN.linear_multiply(0.65))
    } else {
        Stroke::NONE
    };
    let dot_color = if partial > 0 {
        theme::WARNING_FG
    } else if applied == applicable && applicable > 0 {
        theme::SUCCESS_FG
    } else {
        theme::TEXT_MUTED
    };

    let frame_out = egui::Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                theme::paint_status_dot(ui, dot_color);
                ui.label(
                    RichText::new(label)
                        .size(12.2)
                        .color(if selected {
                            theme::ACCENT_CYAN
                        } else {
                            theme::TEXT_PRIMARY
                        }),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{applied}/{applicable}"))
                            .size(11.0)
                            .color(if selected {
                                theme::ACCENT_CYAN
                            } else {
                                theme::TEXT_MUTED
                            }),
                    );
                });
            });
        });

    let interact = ui.interact(
        frame_out.response.rect,
        ui.id().with(("cat_rail", label)),
        egui::Sense::click(),
    );
    if interact.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if !selected {
            ui.painter().rect_filled(
                frame_out.response.rect,
                CornerRadius::same(7),
                Color32::from_white_alpha(9),
            );
        }
    }
    interact
}

fn select_all_applicable(app: &mut LowOsApp, catalog: &[std::sync::Arc<dyn crate::tweaks::Tweak>]) {
    let balanced_applicable = catalog.iter().any(|tweak| {
        tweak.meta().id == "power.balanced_io_max"
            && !matches!(
                app.statuses.get("power.balanced_io_max"),
                Some(TweakStatus::NotApplicable(_))
            )
    });
    for tweak in catalog {
        let id = tweak.meta().id;
        if matches!(app.statuses.get(id), Some(TweakStatus::NotApplicable(_))) {
            continue;
        }
        if balanced_applicable && id == "power.plan_01lowos" {
            continue;
        }
        app.selected_tweaks.insert(id.to_string());
    }
}

fn select_visible_applicable(app: &mut LowOsApp, visible_items: &[(String, RiskLevel, bool)]) {
    let balanced_visible = visible_items
        .iter()
        .any(|(id, _, is_na)| id == "power.balanced_io_max" && !*is_na);
    for (id, _, is_na) in visible_items {
        if *is_na {
            continue;
        }
        if balanced_visible && id == "power.plan_01lowos" {
            continue;
        }
        app.selected_tweaks.insert(id.clone());
    }
}

fn save_user_preset(app: &mut LowOsApp) {
    let mut ids: Vec<String> = app.selected_tweaks.iter().cloned().collect();
    ids.sort();
    let path = std::path::PathBuf::from(&app.preset_path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    match serde_json::to_string_pretty(&ids)
        .map_err(|error| error.to_string())
        .and_then(|json| std::fs::write(&path, json).map_err(|error| error.to_string()))
    {
        Ok(()) => {
            app.banner = Some((
                true,
                format!("Preset salvo com {} itens em {}", ids.len(), path.display()),
            ));
        }
        Err(error) => {
            app.banner = Some((false, format!("Falha ao salvar preset: {error}")));
        }
    }
}

fn load_user_preset(app: &mut LowOsApp) {
    let path = std::path::PathBuf::from(&app.preset_path);
    match std::fs::read_to_string(&path)
        .map_err(|error| error.to_string())
        .and_then(|raw| {
            serde_json::from_str::<Vec<String>>(&raw).map_err(|error| error.to_string())
        }) {
        Ok(ids) => {
            app.selected_tweaks = ids.into_iter().collect();
            app.banner = Some((
                true,
                format!("Preset carregado ({} itens).", app.selected_tweaks.len()),
            ));
        }
        Err(error) => {
            app.banner = Some((false, format!("Falha ao carregar preset: {error}")));
        }
    }
}
