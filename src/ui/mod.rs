pub mod apps_view;
pub mod backups_view;
pub mod dashboard_view;
pub mod iso_view;
pub mod theme;
pub mod tools_view;
pub mod tweaks_view;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::Local;
use eframe::egui::{self, Color32, RichText, Stroke};

use crate::apps::{detect_installed, install_app, load_catalog, AppEntry};
use crate::iso::{inspect_iso_state, IsoBuildState};
use crate::sys::backup::{BackupRecord, BackupStore};
use crate::sys::elevation::{is_elevated, relaunch_elevated};
use crate::tweaks::catalog::build_catalog;
use crate::tweaks::{Category, Tweak, TweakStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Dashboard,
    Tweaks,
    Tools,
    Apps,
    Backups,
    IsoBuild,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolsSubTab {
    GamesCompat,
    MemoryStorage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupsSubTab {
    SavedBackups,
    SessionLogs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    All,
    Applied,
    Partial,
    Pending,
    HasBackup,
}

pub enum AppMsg {
    TweakChecked {
        id: String,
        status: TweakStatus,
        has_backup: bool,
    },
    TweakFinished {
        id: String,
        is_apply: bool,
        result: Result<String, String>,
        new_status: TweakStatus,
        has_backup: bool,
    },
    CheckAllFinished,
    AppsChecked(Vec<(String, bool)>),
    AppLog(String),
    AppInstallDone {
        name: String,
        result: Result<String, String>,
        installed: bool,
    },
    AppsBatchDone,
    IsoLog(String),
    IsoDone(Result<(), String>),
    BackupsLoaded(Vec<BackupRecord>),
    SelfTestLog(String),
    SelfTestDone {
        passed: usize,
        failed: usize,
        skipped: usize,
        report: String,
    },
    Banner {
        ok: bool,
        text: String,
    },
    CfgListLoaded(Vec<String>),
    ShaderScanLoaded(Vec<crate::tools::ShaderCacheDir>),
    TempScanLoaded(Vec<crate::tools::ShaderCacheDir>),
    ToolBusyDone {
        ok: bool,
        text: String,
        refresh_cfg: bool,
        refresh_shaders: bool,
        refresh_temp: bool,
    },
    DefenderGuardsChecked {
        state: crate::tools::DefenderGuardState,
        notify_user: bool,
    },
}

pub struct LowOsApp {
    pub tab: Tab,
    pub elevated: bool,
    pub catalog: Vec<Arc<dyn Tweak>>,
    pub backups: BackupStore,

    pub statuses: HashMap<String, TweakStatus>,
    pub backup_flags: HashMap<String, bool>,
    pub expanded_details: HashSet<String>,
    pub selected_tweaks: HashSet<String>,
    pub preset_path: String,
    pub busy_tweaks: HashSet<String>,
    pub checking_all: bool,

    pub search_query: String,
    pub category_filter: Option<Category>,
    pub status_filter: StatusFilter,

    pub apps: Vec<AppEntry>,
    pub apps_installed: HashMap<String, bool>,
    pub apps_busy: bool,
    pub apps_cache_dir: String,
    pub apps_search_query: String,
    pub apps_logs: Vec<String>,

    pub iso_state: IsoBuildState,
    pub iso_logs: Vec<String>,
    pub iso_busy: bool,
    pub iso_phases_input: String,
    pub iso_confirm_full: bool,

    pub backup_records: Vec<BackupRecord>,
    pub backups_sub_tab: BackupsSubTab,
    pub backups_search_query: String,
    pub logs_only_errors: bool,
    pub confirm_revert_all: bool,
    pub self_test_busy: bool,
    pub session_logs: Vec<String>,
    pub banner: Option<(bool, String)>,
    pub show_donate_modal: bool,

    pub tools_sub_tab: ToolsSubTab,
    pub cfg_exe_input: String,
    pub cfg_disabled_list: Vec<String>,
    pub fso_exe_input: String,
    pub fso_disabled_list: Vec<String>,
    pub shader_dirs: Vec<crate::tools::ShaderCacheDir>,
    pub temp_dirs: Vec<crate::tools::ShaderCacheDir>,
    pub tools_busy: bool,
    pub confirm_clean_shaders: bool,
    pub confirm_clean_temp: bool,
    pub tools_cfg_loaded_once: bool,
    pub cached_gaming_health: Vec<crate::tools::HealthItem>,
    pub cached_runtime_alerts: Vec<crate::tools::RuntimePerformanceAlert>,
    pub cached_runasadmin_entries: Vec<crate::tools::GameRunAsAdminEntry>,
    pub cached_defender_guards: crate::tools::DefenderGuardState,
    pub defender_guards_checking: bool,
    pub cached_ram_info: Option<crate::sys::memory::RamSnapshot>,
    pub last_tools_diagnostics_refresh: Option<Instant>,

    pub restore_point_gate: Arc<Mutex<bool>>,
    pub pending_sensitive_single: Option<Arc<dyn Tweak>>,
    pub pending_sensitive_batch: Option<Vec<Arc<dyn Tweak>>>,
    pub pending_sensitive_names: Vec<String>,

    pub tx: Sender<AppMsg>,
    pub rx: Receiver<AppMsg>,
}

impl LowOsApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::configure_theme(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let catalog: Vec<Arc<dyn Tweak>> = build_catalog().into_iter().map(Arc::from).collect();
        let apps = load_catalog().unwrap_or_default();
        let backups = BackupStore::default_store();
        let elevated = is_elevated();

        let preset_path = if elevated {
            std::env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        } else {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
        }
        .join("01LowOS")
        .join("preset_selecao.json")
        .to_string_lossy()
        .to_string();

        let init_msg = format!(
            "01LowOS inicializado (Admin: {}).",
            if elevated { "SIM" } else { "NÃO" }
        );
        crate::sys::logger::append_log(&init_msg);
        let mut app = Self {
            tab: Tab::Dashboard,
            elevated,
            catalog,
            backups,
            statuses: HashMap::new(),
            backup_flags: HashMap::new(),
            expanded_details: HashSet::new(),
            selected_tweaks: HashSet::new(),
            preset_path,
            busy_tweaks: HashSet::new(),
            checking_all: false,
            search_query: String::new(),
            category_filter: None,
            status_filter: StatusFilter::All,
            apps,
            apps_installed: HashMap::new(),
            apps_busy: false,
            apps_cache_dir: r"C:\ISO_Apps".to_string(),
            apps_search_query: String::new(),
            apps_logs: Vec::new(),
            iso_state: inspect_iso_state(),
            iso_logs: Vec::new(),
            iso_busy: false,
            iso_phases_input: "05,06".to_string(),
            iso_confirm_full: false,
            backup_records: Vec::new(),
            backups_sub_tab: BackupsSubTab::SavedBackups,
            backups_search_query: String::new(),
            logs_only_errors: false,
            confirm_revert_all: false,
            self_test_busy: false,
            session_logs: vec![format!(
                "{} 01LowOS inicializado (Admin: {}).",
                Local::now().format("%H:%M:%S"),
                if elevated { "SIM" } else { "NÃO" }
            )],
            banner: None,
            show_donate_modal: false,
            tools_sub_tab: ToolsSubTab::GamesCompat,
            cfg_exe_input: String::new(),
            cfg_disabled_list: Vec::new(),
            fso_exe_input: String::new(),
            fso_disabled_list: crate::tools::list_fso_disabled_exes(),
            shader_dirs: Vec::new(),
            temp_dirs: Vec::new(),
            tools_busy: false,
            confirm_clean_shaders: false,
            confirm_clean_temp: false,
            tools_cfg_loaded_once: false,
            cached_gaming_health: Vec::new(),
            cached_runtime_alerts: Vec::new(),
            cached_runasadmin_entries: Vec::new(),
            cached_defender_guards: crate::tools::read_defender_guard_state_fast(),
            defender_guards_checking: false,
            cached_ram_info: None,
            last_tools_diagnostics_refresh: None,
            restore_point_gate: Arc::new(Mutex::new(false)),
            pending_sensitive_single: None,
            pending_sensitive_batch: None,
            pending_sensitive_names: Vec::new(),
            tx,
            rx,
        };

        app.trigger_check_all(&cc.egui_ctx);
        app.trigger_refresh_backups(&cc.egui_ctx);
        app.trigger_check_apps(&cc.egui_ctx);
        app.trigger_scan_shaders(&cc.egui_ctx);
        app.trigger_scan_temp(&cc.egui_ctx);
        app.trigger_refresh_defender_guards(&cc.egui_ctx, false);
        if elevated {
            app.trigger_startup_migrations(&cc.egui_ctx);
        }
        app
    }

    pub fn select_safe_gaming_preset(&mut self) {
        self.selected_tweaks.clear();
        for &id in crate::tweaks::catalog::SAFE_GAMING_PRESET {
            let is_na = matches!(
                self.statuses.get(id),
                Some(TweakStatus::NotApplicable(_))
            );
            if !is_na && self.catalog.iter().any(|tweak| tweak.meta().id == id) {
                self.selected_tweaks.insert(id.to_string());
            }
        }
        self.banner = Some((
            true,
            format!(
                "Preset Jogos Seguro selecionado ({} itens aplicáveis).",
                self.selected_tweaks.len()
            ),
        ));
    }

    pub fn refresh_tools_diagnostics_if_stale(&mut self, force_refresh: bool) {
        let should_refresh = force_refresh
            || self
                .last_tools_diagnostics_refresh
                .is_none_or(|last_instant| last_instant.elapsed() >= Duration::from_secs(2));
        if should_refresh {
            self.cached_gaming_health = crate::tools::read_gaming_health();
            self.cached_runtime_alerts = crate::tools::detect_runtime_performance_alerts();
            self.cached_runasadmin_entries = crate::tools::list_game_runasadmin_entries();
            self.cached_ram_info = crate::sys::memory::query_ram();
            self.last_tools_diagnostics_refresh = Some(Instant::now());
        }
    }

    pub fn trigger_refresh_defender_guards(&mut self, ctx: &egui::Context, notify_user: bool) {
        if self.defender_guards_checking {
            return;
        }
        self.defender_guards_checking = true;
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let state = crate::tools::query_defender_guard_state_exact();
            let _ = tx.send(AppMsg::DefenderGuardsChecked { state, notify_user });
            ctx.request_repaint();
        });
    }

    pub fn push_session_log(&mut self, msg: String) {
        crate::sys::logger::append_log(&msg);
        self.session_logs
            .push(format!("{} {msg}", Local::now().format("%H:%M:%S")));
        if self.session_logs.len() > 400 {
            let excess = self.session_logs.len() - 400;
            self.session_logs.drain(0..excess);
        }
    }

    pub fn trigger_check_all(&mut self, ctx: &egui::Context) {
        if self.checking_all {
            return;
        }
        self.checking_all = true;
        let shared_catalog = Arc::new(self.catalog.clone());
        let shared_backups = Arc::new(self.backups.clone());
        let message_sender = self.tx.clone();
        let repaint_context = ctx.clone();

        std::thread::spawn(move || {
            let total_tweaks = shared_catalog.len();
            let worker_count = total_tweaks.clamp(1, 6);
            let next_index = Arc::new(AtomicUsize::new(0));
            let mut worker_handles = Vec::with_capacity(worker_count);

            for _ in 0..worker_count {
                let worker_catalog = Arc::clone(&shared_catalog);
                let worker_backups = Arc::clone(&shared_backups);
                let worker_cursor = Arc::clone(&next_index);
                let worker_sender = message_sender.clone();
                let worker_context = repaint_context.clone();
                worker_handles.push(std::thread::spawn(move || {
                    loop {
                        let current_index = worker_cursor.fetch_add(1, Ordering::Relaxed);
                        if current_index >= worker_catalog.len() {
                            break;
                        }
                        let tweak = &worker_catalog[current_index];
                        let tweak_id = tweak.meta().id.to_string();
                        let status = tweak.check();
                        let has_backup = worker_backups.exists(&tweak_id);
                        let _ = worker_sender.send(AppMsg::TweakChecked {
                            id: tweak_id,
                            status,
                            has_backup,
                        });
                        worker_context.request_repaint();
                    }
                }));
            }

            for handle in worker_handles {
                let _ = handle.join();
            }
            let _ = message_sender.send(AppMsg::CheckAllFinished);
            repaint_context.request_repaint();
        });
    }

    /// Executa o ponto de restauracao de forma sincrona dentro do worker antes
    /// da primeira alteracao real no sistema, evitando concorrencia com tweaks
    /// que alteram VSS/System Restore.
    fn run_restore_point_once_blocking(
        restore_point_gate: &Arc<Mutex<bool>>,
        message_sender: &Sender<AppMsg>,
        repaint_context: &egui::Context,
    ) {
        let mut attempted_guard = match restore_point_gate.lock() {
            Ok(locked_guard) => locked_guard,
            Err(poisoned_error) => poisoned_error.into_inner(),
        };
        if *attempted_guard {
            return;
        }
        *attempted_guard = true;
        match crate::sys::restore_point::try_create_restore_point() {
            Ok(restore_message) => {
                let _ = message_sender.send(AppMsg::SelfTestLog(format!(
                    "[Ponto de restauracao] {restore_message}"
                )));
            }
            Err(restore_error) => {
                let _ = message_sender.send(AppMsg::Banner {
                    ok: false,
                    text: format!(
                        "Aviso: ponto de restauracao nao criado: {restore_error} \
                         A aplicacao segue com o backup interno de cada melhoria."
                    ),
                });
            }
        }
        repaint_context.request_repaint();
    }

    pub fn pending_sensitive_includes_defender_off(&self) -> bool {
        if let Some(single) = &self.pending_sensitive_single {
            if single.meta().id == "sys.defender_realtime_off" {
                return true;
            }
        }
        if let Some(batch) = &self.pending_sensitive_batch {
            if batch
                .iter()
                .any(|tweak| tweak.meta().id == "sys.defender_realtime_off")
            {
                return true;
            }
        }
        false
    }

    /// Porta de entrada para aplicar UMA melhoria: se ela desliga proteções
    /// do Windows (`SECURITY_SENSITIVE_IDS`), guarda o pedido e exige a
    /// confirmação extra exibida em `tweaks_view`; senão aplica direto.
    pub fn request_apply_tweak(&mut self, tweak: Arc<dyn Tweak>, ctx: &egui::Context) {
        if crate::tweaks::is_security_sensitive(tweak.meta().id) {
            let is_defender = tweak.meta().id == "sys.defender_realtime_off";
            self.pending_sensitive_names =
                vec![format!("{} [{}]", tweak.meta().name, tweak.meta().id)];
            self.pending_sensitive_single = Some(tweak);
            self.pending_sensitive_batch = None;
            if is_defender {
                self.trigger_refresh_defender_guards(ctx, false);
            }
            return;
        }
        self.trigger_apply_tweak(tweak, ctx);
    }

    /// Porta de entrada para aplicar um LOTE: se qualquer item do lote
    /// desliga proteções, guarda o lote inteiro e exige uma única
    /// confirmação extra listando os itens sensíveis do lote.
    pub fn request_batch_apply(&mut self, batch: Vec<Arc<dyn Tweak>>, ctx: &egui::Context) {
        let sensitive_names: Vec<String> = batch
            .iter()
            .filter(|t| crate::tweaks::is_security_sensitive(t.meta().id))
            .map(|t| format!("{} [{}]", t.meta().name, t.meta().id))
            .collect();
        if !sensitive_names.is_empty() {
            let includes_defender = batch
                .iter()
                .any(|tweak| tweak.meta().id == "sys.defender_realtime_off");
            self.pending_sensitive_names = sensitive_names;
            self.pending_sensitive_batch = Some(batch);
            self.pending_sensitive_single = None;
            if includes_defender {
                self.trigger_refresh_defender_guards(ctx, false);
            }
            return;
        }
        self.trigger_batch_tweaks(batch, true, ctx);
    }

    /// Confirma a aplicação guardada por `request_apply_tweak` /
    /// `request_batch_apply` e limpa o pedido pendente.
    pub fn confirm_pending_sensitive(&mut self, ctx: &egui::Context) {
        self.pending_sensitive_names.clear();
        if let Some(tweak) = self.pending_sensitive_single.take() {
            self.trigger_apply_tweak(tweak, ctx);
        } else if let Some(batch) = self.pending_sensitive_batch.take() {
            self.trigger_batch_tweaks(batch, true, ctx);
        }
    }

    /// Cancela a aplicação guardada aguardando confirmação extra.
    pub fn cancel_pending_sensitive(&mut self) {
        self.pending_sensitive_names.clear();
        self.pending_sensitive_single = None;
        self.pending_sensitive_batch = None;
    }

    pub fn trigger_apply_tweak(&mut self, tweak: Arc<dyn Tweak>, ctx: &egui::Context) {
        let id = tweak.meta().id.to_string();
        if self.busy_tweaks.contains(&id) {
            return;
        }
        self.busy_tweaks.insert(id.clone());
        let backups = self.backups.clone();
        let restore_point_gate = self.restore_point_gate.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            Self::run_restore_point_once_blocking(&restore_point_gate, &tx, &ctx);
            let result = tweak.apply(&backups);
            let new_status = tweak.check();
            let has_backup = backups.exists(&id);
            let _ = tx.send(AppMsg::TweakFinished {
                id,
                is_apply: true,
                result,
                new_status,
                has_backup,
            });
            ctx.request_repaint();
        });
    }

    pub fn trigger_revert_tweak(&mut self, tweak: Arc<dyn Tweak>, ctx: &egui::Context) {
        let id = tweak.meta().id.to_string();
        if self.busy_tweaks.contains(&id) {
            return;
        }
        self.busy_tweaks.insert(id.clone());
        let backups = self.backups.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let result = tweak.revert(&backups);
            let new_status = tweak.check();
            let has_backup = backups.exists(&id);
            let _ = tx.send(AppMsg::TweakFinished {
                id,
                is_apply: false,
                result,
                new_status,
                has_backup,
            });
            ctx.request_repaint();
        });
    }

    pub fn trigger_reset_default_tweak(&mut self, tweak: Arc<dyn Tweak>, ctx: &egui::Context) {
        let id = tweak.meta().id.to_string();
        if self.busy_tweaks.contains(&id) {
            return;
        }
        self.busy_tweaks.insert(id.clone());
        let backups = self.backups.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            let result = tweak.reset_to_default();
            let new_status = tweak.check();
            let has_backup = backups.exists(&id);
            let _ = tx.send(AppMsg::TweakFinished {
                id,
                is_apply: false,
                result,
                new_status,
                has_backup,
            });
            ctx.request_repaint();
        });
    }

    pub fn trigger_batch_tweaks(
        &mut self,
        tweaks: Vec<Arc<dyn Tweak>>,
        is_apply: bool,
        ctx: &egui::Context,
    ) {
        let mut queue = Vec::new();
        for t in tweaks {
            let id = t.meta().id.to_string();
            if self.busy_tweaks.insert(id) {
                queue.push(t);
            }
        }
        if queue.is_empty() {
            return;
        }
        let backups = self.backups.clone();
        let restore_point_gate = self.restore_point_gate.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            if is_apply {
                Self::run_restore_point_once_blocking(&restore_point_gate, &tx, &ctx);
            }
            for tweak in queue {
                let id = tweak.meta().id.to_string();
                let result = if is_apply {
                    tweak.apply(&backups)
                } else {
                    tweak.revert(&backups)
                };
                let new_status = tweak.check();
                let has_backup = backups.exists(&id);
                let _ = tx.send(AppMsg::TweakFinished {
                    id,
                    is_apply,
                    result,
                    new_status,
                    has_backup,
                });
                ctx.request_repaint();
            }
        });
    }

    pub fn trigger_refresh_backups(&self, ctx: &egui::Context) {
        let backups = self.backups.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Ok(list) = backups.list_all() {
                let _ = tx.send(AppMsg::BackupsLoaded(list));
                ctx.request_repaint();
            }
        });
    }

    fn trigger_startup_migrations(&self, ctx: &egui::Context) {
        let backups = self.backups.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let ps = r#"
$t = Get-ScheduledTask -TaskPath '\01LowOS\' -TaskName '01LowOS_Vigia_Rust' -ErrorAction SilentlyContinue
if ($null -ne $t) {
    Stop-ScheduledTask -TaskPath '\01LowOS\' -TaskName '01LowOS_Vigia_Rust' -ErrorAction SilentlyContinue
    Unregister-ScheduledTask -TaskPath '\01LowOS\' -TaskName '01LowOS_Vigia_Rust' -Confirm:$false -ErrorAction SilentlyContinue
    Write-Output 'REMOVED'
}
"#;
            let removed = crate::sys::cmd::run_powershell(ps)
                .map(|o| o.stdout.contains("REMOVED"))
                .unwrap_or(false);

            let program_data_dir = std::env::var_os("ProgramData")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
                .join("01LowOS");

            let staged = program_data_dir.join("01LowOS.exe");
            if staged.is_file() {
                let is_self = std::env::current_exe()
                    .ok()
                    .map(|p| {
                        p.to_string_lossy()
                            .eq_ignore_ascii_case(&staged.to_string_lossy())
                    })
                    .unwrap_or(false);
                if !is_self {
                    let _ = std::fs::remove_file(&staged);
                }
            }

            let legacy_cfg = program_data_dir.join("watchdog_config.json");
            if legacy_cfg.is_file() {
                let _ = std::fs::remove_file(&legacy_cfg);
            }

            let (reverted, errors) =
                crate::tweaks::catalog::revert_removed_tweaks_if_backed_up(&backups);
            if !reverted.is_empty() {
                for id in &reverted {
                    crate::sys::logger::append_log(&format!(
                        "[Migracao] [{id}] Revertido automaticamente pelo backup salvo."
                    ));
                }
                if let Ok(list) = backups.list_all() {
                    let _ = tx.send(AppMsg::BackupsLoaded(list));
                }
                let _ = tx.send(AppMsg::Banner {
                    ok: errors.is_empty(),
                    text: format!(
                        "Ajustes removidos revertidos pelo backup ({}) — reinicie o PC para aplicar totalmente.",
                        reverted.join(", ")
                    ),
                });
                ctx.request_repaint();
            } else if !errors.is_empty() {
                let msg = format!("Falha ao reverter ajustes removidos: {}", errors.join("; "));
                crate::sys::logger::append_log(&format!("[Migracao] ERRO: {msg}"));
                let _ = tx.send(AppMsg::Banner {
                    ok: false,
                    text: msg,
                });
                ctx.request_repaint();
            } else if removed {
                let _ = tx.send(AppMsg::Banner {
                    ok: true,
                    text: "Tarefa legada do Vigia de Afinidade (01LowOS_Vigia_Rust) removida do Agendador de Tarefas.".into(),
                });
                ctx.request_repaint();
            }
        });
    }

    pub fn trigger_refresh_cfg(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            if let Ok(list) = crate::tools::list_cfg_disabled_exes() {
                let _ = tx.send(AppMsg::CfgListLoaded(list));
                ctx.request_repaint();
            }
        });
    }

    pub fn trigger_scan_shaders(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let list = crate::tools::scan_shader_caches();
            let _ = tx.send(AppMsg::ShaderScanLoaded(list));
            ctx.request_repaint();
        });
    }

    pub fn trigger_scan_temp(&self, ctx: &egui::Context) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let list = crate::tools::scan_temp_caches();
            let _ = tx.send(AppMsg::TempScanLoaded(list));
            ctx.request_repaint();
        });
    }

    pub fn trigger_check_apps(&self, ctx: &egui::Context) {
        let apps = self.apps.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let results: Vec<(String, bool)> = apps
                .iter()
                .map(|a| (a.nome.clone(), detect_installed(a)))
                .collect();
            let _ = tx.send(AppMsg::AppsChecked(results));
            ctx.request_repaint();
        });
    }

    pub fn trigger_install_apps(&mut self, targets: Vec<AppEntry>, ctx: &egui::Context) {
        if self.apps_busy || targets.is_empty() {
            return;
        }
        self.apps_busy = true;
        let cache = PathBuf::from(&self.apps_cache_dir);
        let tx = self.tx.clone();
        let ctx = ctx.clone();

        std::thread::spawn(move || {
            for entry in targets {
                let name = entry.nome.clone();
                let res = install_app(&entry, &cache, |line| {
                    let _ = tx.send(AppMsg::AppLog(line.to_string()));
                    ctx.request_repaint();
                });
                let installed = detect_installed(&entry);
                let _ = tx.send(AppMsg::AppInstallDone {
                    name,
                    result: res,
                    installed,
                });
                ctx.request_repaint();
            }
            let _ = tx.send(AppMsg::AppsBatchDone);
            ctx.request_repaint();
        });
    }

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AppMsg::TweakChecked {
                    id,
                    status,
                    has_backup,
                } => {
                    if matches!(status, TweakStatus::NotApplicable(_)) {
                        self.selected_tweaks.remove(&id);
                    }
                    self.statuses.insert(id.clone(), status);
                    self.backup_flags.insert(id, has_backup);
                }
                AppMsg::TweakFinished {
                    id,
                    is_apply,
                    result,
                    new_status,
                    has_backup,
                } => {
                    self.busy_tweaks.remove(&id);
                    self.statuses.insert(id.clone(), new_status);
                    self.backup_flags.insert(id.clone(), has_backup);
                    let verb = if is_apply { "Aplicação" } else { "Reversão" };
                    match result {
                        Ok(msg) => {
                            let text = format!("[{id}] {verb}: {msg}");
                            self.banner = Some((true, text.clone()));
                            self.push_session_log(text);
                        }
                        Err(err) => {
                            let text = format!("[{id}] ERRO na {verb}: {err}");
                            self.banner = Some((false, text.clone()));
                            self.push_session_log(text);
                        }
                    }
                    self.trigger_refresh_backups(ctx);
                    if id == "sys.defender_realtime_off" {
                        self.trigger_refresh_defender_guards(ctx, false);
                    }
                }
                AppMsg::CheckAllFinished => {
                    self.checking_all = false;
                }
                AppMsg::AppsChecked(rows) => {
                    for (name, inst) in rows {
                        self.apps_installed.insert(name, inst);
                    }
                }
                AppMsg::AppLog(line) => {
                    self.apps_logs.push(line.clone());
                    self.push_session_log(format!("[Apps] {line}"));
                }
                AppMsg::AppInstallDone {
                    name,
                    result,
                    installed,
                } => {
                    self.apps_installed.insert(name.clone(), installed);
                    match result {
                        Ok(m) => {
                            self.apps_logs.push(m.clone());
                            self.banner = Some((true, m.clone()));
                            self.push_session_log(m);
                        }
                        Err(e) => {
                            let text = format!("{name}: FALHA {e}");
                            self.apps_logs.push(text.clone());
                            self.banner = Some((false, text.clone()));
                            self.push_session_log(text);
                        }
                    }
                }
                AppMsg::AppsBatchDone => {
                    self.apps_busy = false;
                }
                AppMsg::IsoLog(line) => {
                    self.iso_logs.push(line);
                    if self.iso_logs.len() > 600 {
                        let excess = self.iso_logs.len() - 600;
                        self.iso_logs.drain(0..excess);
                    }
                }
                AppMsg::IsoDone(res) => {
                    self.iso_busy = false;
                    self.iso_state = inspect_iso_state();
                    match res {
                        Ok(()) => {
                            self.banner = Some((true, "Operação de build ISO concluída.".into()));
                            self.push_session_log("[ISO] Concluído com sucesso.".into());
                        }
                        Err(e) => {
                            self.banner = Some((false, format!("Erro no build ISO: {e}")));
                            self.push_session_log(format!("[ISO] ERRO: {e}"));
                        }
                    }
                }
                AppMsg::BackupsLoaded(list) => {
                    self.backup_records = list;
                }
                AppMsg::SelfTestLog(line) => {
                    self.push_session_log(line);
                }
                AppMsg::SelfTestDone {
                    passed,
                    failed,
                    skipped,
                    report,
                } => {
                    self.self_test_busy = false;
                    self.banner = Some((
                        failed == 0,
                        format!("Auto-teste: PASS={passed}, FAIL={failed}, SKIP={skipped} ({report})"),
                    ));
                    self.trigger_check_all(ctx);
                    self.trigger_refresh_backups(ctx);
                    self.trigger_refresh_defender_guards(ctx, false);
                }
                AppMsg::Banner { ok, text } => {
                    self.banner = Some((ok, text.clone()));
                    self.push_session_log(text);
                }
                AppMsg::CfgListLoaded(list) => {
                    self.cfg_disabled_list = list;
                }
                AppMsg::ShaderScanLoaded(list) => {
                    self.shader_dirs = list;
                }
                AppMsg::TempScanLoaded(list) => {
                    self.temp_dirs = list;
                }
                AppMsg::ToolBusyDone {
                    ok,
                    text,
                    refresh_cfg,
                    refresh_shaders,
                    refresh_temp,
                } => {
                    self.tools_busy = false;
                    self.banner = Some((ok, text.clone()));
                    self.push_session_log(text);
                    if refresh_cfg {
                        self.trigger_refresh_cfg(ctx);
                    }
                    if refresh_shaders {
                        self.trigger_scan_shaders(ctx);
                    }
                    if refresh_temp {
                        self.trigger_scan_temp(ctx);
                    }
                }
                AppMsg::DefenderGuardsChecked { state, notify_user } => {
                    self.defender_guards_checking = false;
                    self.cached_defender_guards = state;
                    if notify_user {
                        let (ok, message) = if !state.blocks_disable_tweak() {
                            (
                                true,
                                "Travas do Defender desativadas — pronto para aplicar os motores restantes."
                                    .to_string(),
                            )
                        } else if state.tamper_protection_enabled
                            && state.realtime_protection_enabled
                        {
                            (
                                false,
                                "Ainda estão ATIVAS na Segurança do Windows: 'Proteção em tempo real' e 'Proteção contra adulterações'."
                                    .to_string(),
                            )
                        } else if state.tamper_protection_enabled {
                            (
                                false,
                                "'Proteção contra adulterações' ainda está ATIVA na Segurança do Windows."
                                    .to_string(),
                            )
                        } else {
                            (
                                false,
                                "'Proteção em tempo real' ainda está ATIVA na Segurança do Windows (desligue-a na mesma tela para evitar bloqueio do Defender)."
                                    .to_string(),
                            )
                        };
                        self.banner = Some((ok, message));
                    }
                }
            }
        }
    }
}

impl eframe::App for LowOsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);

        // Left navigation sidebar
        let applied_total = self
            .statuses
            .values()
            .filter(|status| matches!(status, TweakStatus::Applied))
            .count();
        let not_applicable_total = self
            .statuses
            .values()
            .filter(|status| matches!(status, TweakStatus::NotApplicable(_)))
            .count();
        let applicable_total = self.catalog.len().saturating_sub(not_applicable_total);
        let backups_total = self.backup_flags.values().filter(|&&flag| flag).count();
        let apps_installed_total = self.apps_installed.values().filter(|&&flag| flag).count();
        let overlay_alert_count = self.cached_runasadmin_entries.len();

        egui::SidePanel::left("sidebar")
            .resizable(false)
            .exact_width(226.0)
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_SIDEBAR)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(12, 14)),
            )
            .show(ctx, |ui| {
                // Brand block
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("01LowOS")
                            .size(20.0)
                            .strong()
                            .color(theme::ACCENT_CYAN),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        theme::pill_badge(
                            ui,
                            concat!("v", env!("CARGO_PKG_VERSION")),
                            theme::TEXT_MUTED,
                            theme::BG_SURFACE_DEEP,
                        );
                    });
                });
                ui.label(
                    RichText::new("Otimizador Modular para Jogos")
                        .size(11.5)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(12.0);
                ui.separator();
                ui.add_space(10.0);

                // Primary navigation group
                theme::sidebar_group_label(ui, "PRINCIPAL");
                ui.add_space(6.0);

                if render_sidebar_nav_item(
                    ui,
                    "Visão Geral",
                    None,
                    self.tab == Tab::Dashboard,
                    false,
                )
                .clicked()
                {
                    self.tab = Tab::Dashboard;
                }
                ui.add_space(3.0);

                if render_sidebar_nav_item(
                    ui,
                    "Otimizações",
                    Some(&format!("{applied_total}/{applicable_total}")),
                    self.tab == Tab::Tweaks,
                    false,
                )
                .clicked()
                {
                    self.tab = Tab::Tweaks;
                }
                ui.add_space(3.0);

                let tools_badge = if overlay_alert_count > 0 {
                    Some(format!("{overlay_alert_count}!"))
                } else {
                    None
                };
                if render_sidebar_nav_item(
                    ui,
                    "Ferramentas",
                    tools_badge.as_deref(),
                    self.tab == Tab::Tools,
                    overlay_alert_count > 0,
                )
                .clicked()
                {
                    self.tab = Tab::Tools;
                }
                ui.add_space(3.0);

                if render_sidebar_nav_item(
                    ui,
                    "Aplicativos",
                    Some(&format!("{apps_installed_total}/{}", self.apps.len())),
                    self.tab == Tab::Apps,
                    false,
                )
                .clicked()
                {
                    self.tab = Tab::Apps;
                }

                ui.add_space(14.0);
                theme::sidebar_group_label(ui, "SISTEMA");
                ui.add_space(6.0);

                if render_sidebar_nav_item(
                    ui,
                    "Backups & Logs",
                    Some(&backups_total.to_string()),
                    self.tab == Tab::Backups,
                    false,
                )
                .clicked()
                {
                    self.tab = Tab::Backups;
                }
                ui.add_space(3.0);

                if render_sidebar_nav_item(
                    ui,
                    "Build de ISO",
                    None,
                    self.tab == Tab::IsoBuild,
                    false,
                )
                .clicked()
                {
                    self.tab = Tab::IsoBuild;
                }

                // Sidebar footer
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(2.0);
                    ui.horizontal(|ui| {
                        let half = (ui.available_width() - 6.0) * 0.5;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Apoiar").size(12.0).color(Color32::WHITE),
                                )
                                .fill(theme::SUCCESS_BTN)
                                .min_size(egui::vec2(half, 28.0)),
                            )
                            .on_hover_text("O 01LowOS é 100% gratuito e open-source. Apoie o projeto!")
                            .clicked()
                        {
                            self.show_donate_modal = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Bug / Issue").size(12.0))
                                    .fill(theme::BG_SURFACE_ALT)
                                    .min_size(egui::vec2(half, 28.0)),
                            )
                            .on_hover_text("Abre o GitHub Issues com diagnóstico técnico anônimo")
                            .clicked()
                        {
                            let topo = crate::sys::cpu::detect_cpu_topology();
                            let recent_errs: Vec<String> = self
                                .session_logs
                                .iter()
                                .rev()
                                .filter(|line| line.contains("ERRO") || line.contains("FALHA"))
                                .take(5)
                                .cloned()
                                .collect();
                            let url = crate::links::build_bug_report_url(
                                env!("CARGO_PKG_VERSION"),
                                self.elevated,
                                topo.logical_count,
                                topo.physical_cores,
                                topo.smt_enabled,
                                &recent_errs,
                            );
                            if let Err(error) = crate::links::open_url(&url) {
                                self.banner = Some((false, error));
                            }
                        }
                    });
                    ui.add_space(8.0);

                    let fraction = if applicable_total > 0 {
                        applied_total as f32 / applicable_total as f32
                    } else {
                        0.0
                    };
                    theme::inset_frame().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Progresso")
                                    .size(11.0)
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{}%",
                                            (fraction * 100.0).round() as usize
                                        ))
                                        .size(11.0)
                                        .strong()
                                        .color(theme::SUCCESS_FG),
                                    );
                                },
                            );
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .desired_height(5.0)
                                .fill(theme::SUCCESS_FG)
                                .animate(self.checking_all || !self.busy_tweaks.is_empty()),
                        );
                    });
                });
            });

        // Clean top header bar
        let (page_title, page_subtitle) = match self.tab {
            Tab::Dashboard => (
                "Visão Geral",
                "Resumo de saúde gamer, alertas em tempo real e progresso por categoria",
            ),
            Tab::Tweaks => (
                "Otimizações Individuais",
                "Gerencie, aplique ou reverta cada ajuste com snapshot independente",
            ),
            Tab::Tools => (
                "Ferramentas & Manutenção",
                "Compatibilidade de jogos (UIPI/FSO/CFG), limpeza de RAM, shaders e ReTrim NVMe",
            ),
            Tab::Apps => (
                "Gerenciador de Aplicativos",
                "Catálogo oficial verificado por assinatura Authenticode ou SHA-256",
            ),
            Tab::Backups => (
                "Backups & Logs",
                "Snapshots individuais de reversão, relatório do sistema e auto-teste",
            ),
            Tab::IsoBuild => (
                "Build de ISO",
                "Orquestrador local do pipeline Projeto_ISO_Definitiva (fases 01–08)",
            ),
        };

        egui::TopBottomPanel::top("header")
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_BASE)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(16, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        theme::section_title(ui, page_title, page_subtitle);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.checking_all,
                                egui::Button::new(if self.checking_all {
                                    "Verificando..."
                                } else {
                                    "Reverificar tudo"
                                }),
                            )
                            .clicked()
                        {
                            self.trigger_check_all(ctx);
                        }

                        if self.elevated {
                            theme::pill_badge(
                                ui,
                                "ADMIN ATIVO",
                                theme::SUCCESS_FG,
                                theme::SUCCESS_BG,
                            );
                        } else {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Reiniciar como Admin")
                                            .color(Color32::WHITE),
                                    )
                                    .fill(theme::WARNING_BTN),
                                )
                                .clicked()
                            {
                                match relaunch_elevated() {
                                    Ok(()) => std::process::exit(0),
                                    Err(error) => self.banner = Some((false, error)),
                                }
                            }
                            theme::pill_badge(
                                ui,
                                "SEM ADMIN",
                                theme::WARNING_FG,
                                theme::WARNING_BG,
                            );
                        }

                        if !self.busy_tweaks.is_empty() {
                            theme::pill_badge(
                                ui,
                                &format!("Executando {} tarefa(s)...", self.busy_tweaks.len()),
                                theme::ACCENT_CYAN,
                                theme::ACCENT_CYAN_SOFT_BG,
                            );
                        }
                    });
                });

                if let Some((ok, text)) = self.banner.clone() {
                    ui.add_space(8.0);
                    let (fg, bg) = if ok {
                        (theme::SUCCESS_FG, theme::SUCCESS_BG)
                    } else {
                        (theme::DANGER_FG, theme::DANGER_BG)
                    };
                    egui::Frame::NONE
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, fg.linear_multiply(0.55)))
                        .corner_radius(egui::CornerRadius::same(7))
                        .inner_margin(egui::Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&text).size(12.0).color(fg));
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×").strong().color(fg),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::NONE),
                                            )
                                            .clicked()
                                        {
                                            self.banner = None;
                                        }
                                    },
                                );
                            });
                        });
                }
            });

        // Main central workspace
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(theme::BG_BASE)
                    .inner_margin(egui::Margin::same(14)),
            )
            .show(ctx, |ui| match self.tab {
                Tab::Dashboard => dashboard_view::render(self, ui, ctx),
                Tab::Tweaks => tweaks_view::render(self, ui, ctx),
                Tab::Tools => tools_view::render(self, ui, ctx),
                Tab::Apps => apps_view::render(self, ui, ctx),
                Tab::Backups => backups_view::render(self, ui, ctx),
                Tab::IsoBuild => iso_view::render(self, ui, ctx),
            });

        if self.show_donate_modal {
            let mut open = true;
            egui::Window::new("Apoiar o 01LowOS")
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(ctx, |ui| {
                    ui.set_max_width(420.0);
                    ui.label("O 01LowOS é 100% gratuito e de código aberto (licença GPL-3.0).");
                    ui.label(
                        RichText::new(
                            "Se o software melhorou seus FPS/latência, você pode apoiar o desenvolvimento:",
                        )
                        .small()
                        .color(theme::TEXT_SECONDARY),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Apoiar no GitHub Sponsors").color(Color32::WHITE),
                                )
                                .fill(theme::SUCCESS_BTN),
                            )
                            .clicked()
                        {
                            if let Err(error) = crate::links::open_url(crate::links::GITHUB_SPONSORS_URL)
                            {
                                self.banner = Some((false, error));
                            }
                        }
                        if ui.button("Abrir no GitHub (Dar Estrela)").clicked() {
                            if let Err(error) = crate::links::open_url(crate::links::GITHUB_REPO_URL) {
                                self.banner = Some((false, error));
                            }
                        }
                    });
                    if !crate::links::DONATE_PIX_KEY.is_empty() {
                        ui.add_space(8.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("PIX: {}", crate::links::DONATE_PIX_KEY))
                                    .monospace(),
                            );
                            if ui.button("Copiar chave PIX").clicked() {
                                ctx.copy_text(crate::links::DONATE_PIX_KEY.to_string());
                                self.banner = Some((
                                    true,
                                    "Chave PIX copiada para a área de transferência.".into(),
                                ));
                            }
                        });
                    }
                    ui.add_space(10.0);
                    if ui.button("Fechar").clicked() {
                        self.show_donate_modal = false;
                    }
                });
            if !open {
                self.show_donate_modal = false;
            }
        }
    }
}

fn render_sidebar_nav_item(
    ui: &mut egui::Ui,
    label: &str,
    counter: Option<&str>,
    selected: bool,
    warning_badge: bool,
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

    let frame_out = egui::Frame::NONE
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(label)
                        .size(13.5)
                        .strong()
                        .color(if selected {
                            theme::ACCENT_CYAN
                        } else {
                            theme::TEXT_PRIMARY
                        }),
                );
                if let Some(count_text) = counter {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (fg, bg) = if warning_badge {
                            (theme::WARNING_FG, theme::WARNING_BG)
                        } else if selected {
                            (theme::ACCENT_CYAN, theme::BG_SURFACE_DEEP)
                        } else {
                            (theme::TEXT_MUTED, theme::BG_SURFACE_DEEP)
                        };
                        theme::pill_badge(ui, count_text, fg, bg);
                    });
                }
            });
        });

    if selected {
        theme::paint_left_accent_stripe(ui, frame_out.response.rect, theme::ACCENT_CYAN);
    }

    let interact = ui.interact(
        frame_out.response.rect,
        ui.id().with(("sidebar_nav", label)),
        egui::Sense::click(),
    );
    if interact.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        if !selected {
            ui.painter().rect_filled(
                frame_out.response.rect,
                egui::CornerRadius::same(8),
                Color32::from_white_alpha(8),
            );
        }
    }
    interact
}
