mod apps;
mod iso;
mod links;
mod sys;
mod tools;
mod tweaks;
mod ui;

use std::sync::Arc;

use eframe::egui;

use crate::sys::backup::BackupStore;
use crate::sys::elevation::is_elevated;
use crate::tweaks::catalog::{
    build_catalog, revert_removed_tweaks_if_backed_up, validate_catalog,
};
use crate::ui::LowOsApp;

fn print_help() {
    println!("01LowOS — Software Modular em Rust");
    println!("Uso:");
    println!("  01LowOS.exe                Abre a interface gráfica");
    println!("  01LowOS.exe --list         Lista todas as melhorias disponíveis");
    println!("  01LowOS.exe --status       Verifica o estado atual no sistema (somente leitura)");
    println!("  01LowOS.exe --apply <id>         Aplica uma melhoria específica com backup");
    println!("  01LowOS.exe --revert <id>        Reverte uma melhoria específica pelo backup");
    println!("  01LowOS.exe --reset-default <id> Restaura para o padrão do Windows sem backup");
    println!("  01LowOS.exe --revert-removed     Reverte pelo backup ajustes removidos do catálogo");
    println!("  01LowOS.exe --self-test          Testa aplicar+reverter melhorias pendentes");
    println!("  01LowOS.exe --self-test-all      Inclui AppX e Optional Features no auto-teste");
    println!("  01LowOS.exe --cooperative-game-mode  Executa o agente cooperativo de isolamento");
}

fn run_list() -> i32 {
    let catalog = build_catalog();
    if let Err(e) = validate_catalog(&catalog) {
        eprintln!("ERRO no catálogo: {e}");
        return 1;
    }
    println!("{:<40} | {:<20} | {:<6} | Nome", "ID", "Categoria", "Risco");
    println!("{}", "-".repeat(108));
    for t in &catalog {
        let m = t.meta();
        println!(
            "{:<40} | {:<20} | {:<6} | {}",
            m.id,
            m.category.label(),
            m.risk.label(),
            m.name
        );
    }
    println!("\nTotal: {} melhorias.", catalog.len());
    0
}

fn run_status() -> i32 {
    let catalog = build_catalog();
    let backups = BackupStore::default_store();
    println!(
        "01LowOS Status (Admin: {})\n",
        if is_elevated() { "SIM" } else { "NÃO" }
    );
    println!(
        "{:<40} | {:<26} | {:<8} | Nome",
        "ID", "Status", "Backup"
    );
    println!("{}", "-".repeat(113));
    for t in &catalog {
        let m = t.meta();
        let st = t.check();
        let bk = if backups.exists(m.id) { "SIM" } else { "-" };
        println!("{:<40} | {:<26} | {:<8} | {}", m.id, st.label(), bk, m.name);
    }
    0
}

fn run_apply_or_revert(id: &str, mode: u8) -> i32 {
    let catalog = build_catalog();
    let Some(tweak) = catalog.iter().find(|t| t.meta().id == id) else {
        eprintln!("Melhoria não encontrada: {id}");
        return 1;
    };
    if tweak.meta().requires_admin && !is_elevated() {
        eprintln!("Esta melhoria requer execução como Administrador.");
        return 1;
    }
    let backups = BackupStore::default_store();
    if mode == 0 {
        // Best-effort: tenta um ponto de restauração do Windows antes de
        // aplicar. Falha (inclusive a limitação de 1 ponto a cada 24h do
        // próprio Windows) NÃO bloqueia a aplicação — o backup interno da
        // melhoria continua sendo a rede principal — só fica registrada.
        match crate::sys::restore_point::try_create_restore_point() {
            Ok(msg) => {
                crate::sys::logger::append_log(&format!("[CLI] Ponto de restauração: {msg}"));
                println!("Ponto de restauração: {msg}");
            }
            Err(e) => {
                crate::sys::logger::append_log(&format!(
                    "[CLI] Ponto de restauração não criado: {e}"
                ));
                eprintln!("Aviso: ponto de restauração não criado: {e}");
            }
        }
    }
    let res = match mode {
        0 => tweak.apply(&backups),
        1 => tweak.revert(&backups),
        _ => tweak.reset_to_default(),
    };
    match res {
        Ok(msg) => {
            crate::sys::logger::append_log(&format!("[CLI] OK [{id}]: {msg}"));
            println!("OK [{id}]: {msg}");
            0
        }
        Err(err) => {
            crate::sys::logger::append_log(&format!("[CLI] ERRO [{id}]: {err}"));
            eprintln!("ERRO [{id}]: {err}");
            1
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = args.first().map(String::as_str) {
        let code = match cmd {
            "--help" | "-h" => {
                print_help();
                0
            }
            "--list" => run_list(),
            "--status" => run_status(),
            "--apply" => match args.get(1) {
                Some(id) => run_apply_or_revert(id, 0),
                None => {
                    eprintln!("Uso: 01LowOS.exe --apply <id>");
                    1
                }
            },
            "--revert" => match args.get(1) {
                Some(id) => run_apply_or_revert(id, 1),
                None => {
                    eprintln!("Uso: 01LowOS.exe --revert <id>");
                    1
                }
            },
            "--reset-default" => match args.get(1) {
                Some(id) => run_apply_or_revert(id, 2),
                None => {
                    eprintln!("Uso: 01LowOS.exe --reset-default <id>");
                    1
                }
            },
            "--revert-removed" => {
                if !is_elevated() {
                    eprintln!("Requer execução como Administrador.");
                    1
                } else {
                    let backups = BackupStore::default_store();
                    let (reverted, errors) = revert_removed_tweaks_if_backed_up(&backups);
                    if reverted.is_empty() && errors.is_empty() {
                        println!("Nenhum backup de ajuste removido encontrado.");
                    } else {
                        for id in &reverted {
                            crate::sys::logger::append_log(&format!(
                                "[CLI] OK [{id}]: Revertido pelo backup."
                            ));
                            println!("OK [{id}]: Revertido pelo backup.");
                        }
                        for err in &errors {
                            crate::sys::logger::append_log(&format!("[CLI] ERRO: {err}"));
                            eprintln!("ERRO: {err}");
                        }
                    }
                    if errors.is_empty() { 0 } else { 1 }
                }
            }
            "--self-test" => {
                let catalog: Vec<std::sync::Arc<dyn crate::tweaks::Tweak>> =
                    build_catalog().into_iter().map(std::sync::Arc::from).collect();
                let backups = BackupStore::default_store();
                let summary = crate::tweaks::run_self_test(&catalog, &backups, false, |line| {
                    println!("{line}");
                });
                println!("Relatório salvo em: {}", summary.report_path.display());
                if summary.failed == 0 { 0 } else { 1 }
            }
            "--self-test-all" => {
                let catalog: Vec<std::sync::Arc<dyn crate::tweaks::Tweak>> =
                    build_catalog().into_iter().map(std::sync::Arc::from).collect();
                let backups = BackupStore::default_store();
                let summary = crate::tweaks::run_self_test(&catalog, &backups, true, |line| {
                    println!("{line}");
                });
                println!("Relatório salvo em: {}", summary.report_path.display());
                if summary.failed == 0 { 0 } else { 1 }
            }
            "--cooperative-game-mode" => {
                unsafe {
                    windows_sys::Win32::System::Console::FreeConsole();
                }
                crate::tweaks::cooperative_game_mode::run_cooperative_game_mode_worker()
            }
            other => {
                eprintln!("Argumento desconhecido: {other}");
                print_help();
                1
            }
        };
        std::process::exit(code);
    }

    unsafe {
        windows_sys::Win32::System::Console::FreeConsole();
    }

    let icon_rgba = include_bytes!(concat!(env!("OUT_DIR"), "/icon.rgba")).to_vec();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 820.0])
            .with_min_inner_size([980.0, 640.0])
            .with_icon(Arc::new(egui::IconData {
                rgba: icon_rgba,
                width: 32,
                height: 32,
            })),
        ..Default::default()
    };

    if let Err(err) = eframe::run_native(
        "01LowOS — Otimizador Modular em Rust",
        options,
        Box::new(|cc| Ok(Box::new(LowOsApp::new(cc)))),
    ) {
        eprintln!("Erro ao iniciar interface gráfica: {err}");
        std::process::exit(1);
    }
}
