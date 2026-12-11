use eframe::egui::{self, Color32, RichText};

use crate::apps::AppEntry;
use crate::ui::theme;
use crate::ui::LowOsApp;

pub fn render(app: &mut LowOsApp, ui: &mut egui::Ui, ctx: &egui::Context) {
    let installed_count = app
        .apps
        .iter()
        .filter(|entry| *app.apps_installed.get(&entry.nome).unwrap_or(&false))
        .count();
    let missing_installable: Vec<AppEntry> = app
        .apps
        .iter()
        .filter(|entry| {
            !*app.apps_installed.get(&entry.nome).unwrap_or(&false)
                && (!entry.escopo.eq_ignore_ascii_case("Maquina") || app.elevated)
        })
        .cloned()
        .collect();

    // Clean top toolbar
    theme::compact_card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.apps_search_query)
                    .desired_width(240.0)
                    .hint_text("Filtrar aplicativo..."),
            );
            if !app.apps_search_query.is_empty() && ui.small_button("×").clicked() {
                app.apps_search_query.clear();
            }

            ui.separator();
            theme::pill_badge(
                ui,
                &format!("Instalados: {installed_count}/{}", app.apps.len()),
                theme::SUCCESS_FG,
                theme::SUCCESS_BG,
            );
            ui.label(
                RichText::new("Validação oficial via Authenticode / SHA-256")
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!app.apps_busy, egui::Button::new("Atualizar status"))
                    .clicked()
                {
                    app.trigger_check_apps(ctx);
                }
                if ui
                    .add_enabled(
                        !app.apps_busy && !missing_installable.is_empty(),
                        egui::Button::new(
                            RichText::new(format!(
                                "Instalar ausentes ({})",
                                missing_installable.len()
                            ))
                            .strong()
                            .color(Color32::WHITE),
                        )
                        .fill(theme::ACCENT_CYAN_BTN),
                    )
                    .on_disabled_hover_text(if app.apps_busy {
                        "Instalação em andamento..."
                    } else if !app.elevated {
                        "Aplicativos de escopo Máquina exigem execução como Administrador."
                    } else {
                        "Todos os aplicativos já estão instalados."
                    })
                    .clicked()
                {
                    app.trigger_install_apps(missing_installable, ctx);
                }
            });
        });

        ui.add_space(4.0);
        egui::CollapsingHeader::new(
            RichText::new("Opções avançadas (cache offline)")
                .size(11.5)
                .color(theme::TEXT_MUTED),
        )
        .default_open(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Pasta de cache offline:").size(12.0));
                ui.add(
                    egui::TextEdit::singleline(&mut app.apps_cache_dir).desired_width(280.0),
                );
            });
        });
    });

    ui.add_space(10.0);

    let log_panel_height = if app.apps_logs.is_empty() { 0.0 } else { 155.0 };
    let list_height = (ui.available_height() - log_panel_height).max(200.0);
    let apps_clone = app.apps.clone();
    let search_lower = app.apps_search_query.trim().to_ascii_lowercase();

    egui::ScrollArea::vertical()
        .id_salt("apps_list")
        .max_height(list_height)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let mut shown = 0usize;
            for entry in &apps_clone {
                if !search_lower.is_empty()
                    && !entry.nome.to_ascii_lowercase().contains(&search_lower)
                    && !entry
                        .assinante
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&search_lower)
                {
                    continue;
                }
                shown += 1;
                let installed = *app.apps_installed.get(&entry.nome).unwrap_or(&false);
                let is_machine = entry.escopo.eq_ignore_ascii_case("Maquina");

                let stripe = if installed {
                    theme::SUCCESS_FG
                } else {
                    theme::BORDER_STRONG
                };

                let frame_out = theme::compact_card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(4.0);
                        ui.vertical(|ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(&entry.nome)
                                        .strong()
                                        .size(14.0)
                                        .color(theme::TEXT_PRIMARY),
                                );
                                if installed {
                                    theme::pill_badge(
                                        ui,
                                        "Instalado",
                                        theme::SUCCESS_FG,
                                        theme::SUCCESS_BG,
                                    );
                                } else {
                                    theme::pill_badge(
                                        ui,
                                        "Disponível",
                                        theme::NEUTRAL_FG,
                                        theme::NEUTRAL_BG,
                                    );
                                }
                                theme::pill_badge(
                                    ui,
                                    &entry.escopo,
                                    theme::INFO_FG,
                                    theme::INFO_BG,
                                );
                            });
                            if let Some(ref signer) = entry.assinante {
                                ui.label(
                                    RichText::new(format!("Publicador verificado: {signer}"))
                                        .size(11.5)
                                        .color(theme::TEXT_SECONDARY),
                                );
                            }
                        });

                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let needs_admin = is_machine && !app.elevated;
                            let button_label = if installed {
                                "Instalado"
                            } else if needs_admin {
                                "Requer Admin"
                            } else {
                                "Instalar"
                            };
                            let mut button = egui::Button::new(
                                RichText::new(button_label).color(if installed || needs_admin {
                                    theme::TEXT_MUTED
                                } else {
                                    Color32::WHITE
                                }),
                            );
                            if !installed && !needs_admin {
                                button = button.fill(theme::ACCENT_CYAN_BTN);
                            }
                            if ui
                                .add_enabled(!installed && !app.apps_busy && !needs_admin, button)
                                .on_hover_text(format!(
                                    "Detectar: {}\nArgs: {}",
                                    entry.detectar, entry.argumentos
                                ))
                                .clicked()
                            {
                                app.trigger_install_apps(vec![entry.clone()], ctx);
                            }
                        });
                    });
                });
                theme::paint_left_accent_stripe(ui, frame_out.response.rect, stripe);
                ui.add_space(6.0);
            }

            if shown == 0 {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("Nenhum aplicativo encontrado para o filtro informado.")
                        .color(theme::TEXT_MUTED),
                );
            }
        });

    if !app.apps_logs.is_empty() {
        ui.add_space(8.0);
        theme::inset_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.label(
                RichText::new("Log de Instalação")
                    .strong()
                    .size(12.5)
                    .color(theme::TEXT_PRIMARY),
            );
            ui.add_space(4.0);
            egui::ScrollArea::vertical()
                .id_salt("apps_logs")
                .stick_to_bottom(true)
                .max_height(110.0)
                .show(ui, |ui| {
                    for line in &app.apps_logs {
                        ui.label(
                            RichText::new(line)
                                .monospace()
                                .size(11.5)
                                .color(theme::TEXT_SECONDARY),
                        );
                    }
                });
        });
    }
}
