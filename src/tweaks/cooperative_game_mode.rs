//! Modo Jogo Cooperativo (opt-in, 100% seguro para anti-cheat).
//!
//! Usa apenas APIs cooperativas oficiais do Windows 11 (Microsoft Learn):
//! - `SetProcessDefaultCpuSets`: politica soft que direciona processos pesados de fundo
//!   (CEF/WebView2/navegadores) para os ultimos threads logicos sem nunca causar deadlock ou
//!   congelamento (o kernel empresta outros nucleos se houver saturacao).
//! - `SetProcessInformation(ProcessPowerThrottling)` (EcoQoS): reduz prioridade energetica e
//!   wakeups de timers de apps web em segundo plano enquanto um jogo esta em primeiro plano.
//! - `SetPriorityClass(BELOW_NORMAL_PRIORITY_CLASS)`: nunca usa IDLE_PRIORITY_CLASS (evita o
//!   anti-starvation priority-15 boost do agendador do Windows).
//!
//! Regras estritas de seguranca:
//! - Nunca abre handle de escrita em jogos, anti-cheats, servicos da Sessao 0, dwm.exe,
//!   explorer.exe, audiodg.exe, Discord ou OBS.
//! - Devolve imediatamente qualquer processo ao padrao no Alt+Tab, ao fechar o jogo ou ao parar.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::ptr::{null, null_mut};

use serde::{Deserialize, Serialize};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, MAX_PATH, RECT, WAIT_OBJECT_0,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::SystemInformation::{
    GetSystemCpuSetInformation, SYSTEM_CPU_SET_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, GetCurrentProcessId, OpenEventW, OpenMutexW, OpenProcess,
    ProcessPowerThrottling, QueryFullProcessImageNameW, SetEvent, SetPriorityClass,
    SetProcessDefaultCpuSets, SetProcessInformation, WaitForSingleObject,
    BELOW_NORMAL_PRIORITY_CLASS, EVENT_MODIFY_STATE, NORMAL_PRIORITY_CLASS,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_LIMITED_INFORMATION,
};

#[link(name = "kernel32")]
extern "system" {
    fn ProcessIdToSessionId(process_id: u32, session_id: *mut u32) -> i32;
}
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, GetWindowThreadProcessId,
};

use crate::sys::backup::BackupStore;
use crate::sys::elevation::to_wide_null;
use crate::sys::registry::{delete_value, read_value, write_value, RegHive, RegValue};
use crate::tweaks::{Category, RiskLevel, Tweak, TweakMeta, TweakStatus};

const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE_NAME: &str = "01LowOS_CooperativeGameMode";
const SINGLE_INSTANCE_MUTEX_NAME: &str = r"Local\01LowOS_CooperativeGameMode_Mutex";
const STOP_EVENT_NAME: &str = r"Local\01LowOS_CooperativeGameMode_StopEvent";
const POLL_INTERVAL_MILLISECONDS: u32 = 2000;
const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

/// Lista explicita de processos de fundo pesados (CEF, WebView2, navegadores, bloat de bandeja)
/// seguros para isolamento cooperativo durante o jogo.
/// Nunca inclui audiodg, discord, dwm, explorer, obs, launchers principais ou servicos.
const THROTTLEABLE_BACKGROUND_PROCESSES: &[&str] = &[
    "steamwebhelper.exe",
    "msedgewebview2.exe",
    "eacefsubprocess.exe",
    "epicwebhelper.exe",
    "chrome.exe",
    "msedge.exe",
    "brave.exe",
    "firefox.exe",
    "opera.exe",
    "vivaldi.exe",
    "spotify.exe",
    "widgets.exe",
    "widgetservice.exe",
    "phoneexperiencehost.exe",
    "searchhost.exe",
    "copilot.exe",
    "overwolfbrowser.exe",
    "radeonsoftware.exe",
    "armourycrate.exe",
    "icue.exe",
    "lghub_agent.exe",
];

const PROTECTED_NEVER_TOUCH_PROCESSES: &[&str] = &[
    "01lowos.exe",
    "audiodg.exe",
    "discord.exe",
    "dwm.exe",
    "explorer.exe",
    "obs64.exe",
    "obs32.exe",
    "csrss.exe",
    "lsass.exe",
    "svchost.exe",
    "steam.exe",
    "gameoverlayui.exe",
    "gameoverlayui64.exe",
    "vgc.exe",
    "vgtray.exe",
];

const GAME_LIBRARY_PATH_MARKERS: &[&str] = &[
    r"\steamapps\common\",
    r"\epic games\",
    r"\riot games\",
    r"\ea games\",
    r"\ubisoft game launcher\games\",
    r"\battle.net\",
    r"\xboxgames\",
    r"\gog galaxy\games\",
    r"\rockstar games\",
    r"\amazon games\",
    r"\games\",
];

const NON_GAME_EXECUTABLE_MARKERS: &[&str] = &[
    "steam.exe",
    "steamwebhelper.exe",
    "epicgameslauncher.exe",
    "epicwebhelper.exe",
    "eadesktop.exe",
    "eabackgroundservice.exe",
    "eacefsubprocess.exe",
    "ubisoftconnect.exe",
    "upc.exe",
    "battle.net.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "vgc.exe",
    "vgtray.exe",
    "easyanticheat",
    "beservice",
    "bedaisy",
    "eaanticheat",
    "faceit",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "losslessscaling.exe",
    "dsx.exe",
    "crashreporter",
    "vcredist",
    "dxsetup",
    "unins",
];

/// Seleciona os IDs de CPU Set finais (fora do Core 0 e dos nucleos principais do jogo).
/// - < 4 threads: retorna vazio (aplica apenas EcoQoS).
/// - 4..11 threads: usa os 2 ultimos threads logicos.
/// - >= 12 threads: usa os 4 ultimos threads logicos (ex.: Cores 6-7 num 8C/16T, ou CCD1/E-cores).
pub fn select_background_cpu_set_ids(ordered_cpu_set_ids: &[u32]) -> Vec<u32> {
    let total_count = ordered_cpu_set_ids.len();
    if total_count < 4 {
        return Vec::new();
    }
    let reserved_background_count = if total_count >= 12 { 4 } else { 2 };
    ordered_cpu_set_ids[total_count - reserved_background_count..].to_vec()
}

pub fn is_throttleable_background_process_name(process_name: &str) -> bool {
    let lowercase_name = process_name.trim().to_ascii_lowercase();
    if PROTECTED_NEVER_TOUCH_PROCESSES.contains(&lowercase_name.as_str()) {
        return false;
    }
    THROTTLEABLE_BACKGROUND_PROCESSES.contains(&lowercase_name.as_str())
}

pub fn is_likely_game_executable_path(executable_path: &str) -> bool {
    let lowercase_path = executable_path.trim().to_ascii_lowercase();
    if lowercase_path.is_empty() || lowercase_path.contains(r"\windows\") {
        return false;
    }
    let file_name = lowercase_path
        .rsplit('\\')
        .next()
        .unwrap_or(&lowercase_path);
    if NON_GAME_EXECUTABLE_MARKERS
        .iter()
        .any(|marker| file_name.contains(marker))
    {
        return false;
    }
    GAME_LIBRARY_PATH_MARKERS
        .iter()
        .any(|marker| lowercase_path.contains(marker))
}

fn query_ordered_system_cpu_set_ids() -> Vec<u32> {
    unsafe {
        let mut required_bytes: u32 = 0;
        GetSystemCpuSetInformation(null_mut(), 0, &mut required_bytes, null_mut(), 0);
        if required_bytes == 0 {
            return Vec::new();
        }
        let mut buffer = vec![0u8; required_bytes as usize];
        let succeeded = GetSystemCpuSetInformation(
            buffer.as_mut_ptr() as *mut SYSTEM_CPU_SET_INFORMATION,
            required_bytes,
            &mut required_bytes,
            null_mut(),
            0,
        );
        if succeeded == 0 {
            return Vec::new();
        }
        let valid_length = buffer.len().min(required_bytes as usize);
        let mut entries: Vec<(u16, u8, u32)> = Vec::new();
        let mut byte_offset = 0usize;
        while byte_offset + 8 <= valid_length {
            let record_pointer =
                buffer.as_ptr().add(byte_offset) as *const SYSTEM_CPU_SET_INFORMATION;
            let record_size = std::ptr::addr_of!((*record_pointer).Size).read_unaligned() as usize;
            let record_type = std::ptr::addr_of!((*record_pointer).Type).read_unaligned();
            if record_size < 16 || byte_offset + record_size > valid_length {
                break;
            }
            if record_type == 0 {
                let cpu_set = std::ptr::addr_of!((*record_pointer).Anonymous.CpuSet).read_unaligned();
                entries.push((cpu_set.Group, cpu_set.LogicalProcessorIndex, cpu_set.Id));
            }
            byte_offset += record_size;
        }
        entries.sort_by_key(|&(group_index, logical_index, _)| (group_index, logical_index));
        entries
            .into_iter()
            .filter(|&(group_index, _, _)| group_index == 0)
            .map(|(_, _, cpu_set_id)| cpu_set_id)
            .collect()
    }
}

fn query_process_image_path(process_id: u32) -> Option<String> {
    if process_id == 0 {
        return None;
    }
    unsafe {
        let process_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process_id);
        if process_handle.is_null() {
            return None;
        }
        let mut path_buffer = vec![0u16; MAX_PATH as usize * 2];
        let mut character_length = path_buffer.len() as u32;
        let query_ok = QueryFullProcessImageNameW(
            process_handle,
            0,
            path_buffer.as_mut_ptr(),
            &mut character_length,
        );
        CloseHandle(process_handle);
        if query_ok == 0 || character_length == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(
            &path_buffer[..character_length as usize],
        ))
    }
}

fn is_window_covering_monitor(window_handle: windows_sys::Win32::Foundation::HWND) -> bool {
    unsafe {
        let mut window_rect: RECT = std::mem::zeroed();
        if GetWindowRect(window_handle, &mut window_rect) == 0 {
            return false;
        }
        let monitor_handle = MonitorFromWindow(window_handle, MONITOR_DEFAULTTONEAREST);
        if monitor_handle.is_null() {
            return false;
        }
        let mut monitor_info: MONITORINFO = std::mem::zeroed();
        monitor_info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor_handle, &mut monitor_info) == 0 {
            return false;
        }
        let window_width = window_rect.right - window_rect.left;
        let window_height = window_rect.bottom - window_rect.top;
        let monitor_width = monitor_info.rcMonitor.right - monitor_info.rcMonitor.left;
        let monitor_height = monitor_info.rcMonitor.bottom - monitor_info.rcMonitor.top;
        window_width >= (monitor_width * 9) / 10 && window_height >= (monitor_height * 9) / 10
    }
}

fn detect_foreground_game_process() -> (u32, bool) {
    unsafe {
        let foreground_window = GetForegroundWindow();
        if foreground_window.is_null() {
            return (0, false);
        }
        let mut foreground_process_id: u32 = 0;
        GetWindowThreadProcessId(foreground_window, &mut foreground_process_id);
        if foreground_process_id == 0 {
            return (0, false);
        }
        let Some(executable_path) = query_process_image_path(foreground_process_id) else {
            return (foreground_process_id, false);
        };
        let is_game = is_likely_game_executable_path(&executable_path)
            && is_window_covering_monitor(foreground_window);
        (foreground_process_id, is_game)
    }
}

fn enumerate_throttleable_user_session_processes(
    current_session_id: u32,
    excluded_process_ids: &HashSet<u32>,
) -> Vec<(u32, String)> {
    let mut matched_processes = Vec::new();
    unsafe {
        let snapshot_handle = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot_handle.is_null()
            || snapshot_handle == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE
        {
            return matched_processes;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot_handle, &mut entry) != 0 {
            loop {
                let process_id = entry.th32ProcessID;
                if process_id > 4 && !excluded_process_ids.contains(&process_id) {
                    let name_length = entry
                        .szExeFile
                        .iter()
                        .position(|&code_unit| code_unit == 0)
                        .unwrap_or(entry.szExeFile.len());
                    let process_name = String::from_utf16_lossy(&entry.szExeFile[..name_length]);
                    if is_throttleable_background_process_name(&process_name) {
                        let mut process_session_id: u32 = u32::MAX;
                        if ProcessIdToSessionId(process_id, &mut process_session_id) != 0
                            && process_session_id == current_session_id
                            && process_session_id != 0
                        {
                            matched_processes.push((process_id, process_name));
                        }
                    }
                }
                if Process32NextW(snapshot_handle, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot_handle);
    }
    matched_processes
}

fn apply_cooperative_throttle(process_id: u32, background_cpu_set_ids: &[u32]) -> bool {
    unsafe {
        let process_handle = OpenProcess(PROCESS_SET_LIMITED_INFORMATION, 0, process_id);
        if process_handle.is_null() {
            return false;
        }
        if !background_cpu_set_ids.is_empty() {
            let _ = SetProcessDefaultCpuSets(
                process_handle,
                background_cpu_set_ids.as_ptr(),
                background_cpu_set_ids.len() as u32,
            );
        }
        let throttling_state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetProcessInformation(
            process_handle,
            ProcessPowerThrottling,
            &throttling_state as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        let _ = SetPriorityClass(process_handle, BELOW_NORMAL_PRIORITY_CLASS);
        CloseHandle(process_handle);
        true
    }
}

fn restore_cooperative_throttle(process_id: u32) {
    unsafe {
        let process_handle = OpenProcess(PROCESS_SET_LIMITED_INFORMATION, 0, process_id);
        if process_handle.is_null() {
            return;
        }
        let _ = SetProcessDefaultCpuSets(process_handle, null(), 0);
        let clear_throttling_state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: 0,
            StateMask: 0,
        };
        let _ = SetProcessInformation(
            process_handle,
            ProcessPowerThrottling,
            &clear_throttling_state as *const _ as *const c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        let _ = SetPriorityClass(process_handle, NORMAL_PRIORITY_CLASS);
        CloseHandle(process_handle);
    }
}

fn restore_all_throttled(throttled_processes: &mut HashMap<u32, String>) {
    for &process_id in throttled_processes.keys() {
        restore_cooperative_throttle(process_id);
    }
    throttled_processes.clear();
}

pub fn is_cooperative_worker_running() -> bool {
    unsafe {
        let mutex_wide = to_wide_null(SINGLE_INSTANCE_MUTEX_NAME);
        let handle = OpenMutexW(SYNCHRONIZE, 0, mutex_wide.as_ptr());
        if handle.is_null() {
            false
        } else {
            CloseHandle(handle);
            true
        }
    }
}

pub fn signal_cooperative_worker_stop() -> bool {
    unsafe {
        let event_wide = to_wide_null(STOP_EVENT_NAME);
        let event_handle = OpenEventW(EVENT_MODIFY_STATE, 0, event_wide.as_ptr());
        if event_handle.is_null() {
            return false;
        }
        let signaled = SetEvent(event_handle) != 0;
        CloseHandle(event_handle);
        signaled
    }
}

/// Ponto de entrada do processo background: `01LowOS.exe --cooperative-game-mode`.
pub fn run_cooperative_game_mode_worker() -> i32 {
    let mutex_wide = to_wide_null(SINGLE_INSTANCE_MUTEX_NAME);
    let event_wide = to_wide_null(STOP_EVENT_NAME);

    let mutex_handle: HANDLE = unsafe { CreateMutexW(null(), 1, mutex_wide.as_ptr()) };
    if mutex_handle.is_null() {
        return 1;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(mutex_handle) };
        return 0;
    }

    let stop_event_handle: HANDLE = unsafe { CreateEventW(null(), 1, 0, event_wide.as_ptr()) };
    if stop_event_handle.is_null() {
        unsafe { CloseHandle(mutex_handle) };
        return 1;
    }

    let current_process_id = unsafe { GetCurrentProcessId() };
    let mut current_session_id: u32 = 0;
    unsafe {
        let _ = ProcessIdToSessionId(current_process_id, &mut current_session_id);
    }

    let ordered_cpu_set_ids = query_ordered_system_cpu_set_ids();
    let background_cpu_set_ids = select_background_cpu_set_ids(&ordered_cpu_set_ids);
    let mut throttled_processes: HashMap<u32, String> = HashMap::new();

    crate::sys::logger::append_log(&format!(
        "[ModoJogoCooperativo] Iniciado (sessao {current_session_id}, CPU Sets de fundo: {:?}).",
        background_cpu_set_ids
    ));

    loop {
        let wait_status = unsafe { WaitForSingleObject(stop_event_handle, POLL_INTERVAL_MILLISECONDS) };
        if wait_status == WAIT_OBJECT_0 {
            break;
        }

        let (foreground_process_id, game_active) = detect_foreground_game_process();
        if game_active {
            // Se o processo atualmente em foco estava contido, libera imediatamente.
            if throttled_processes.remove(&foreground_process_id).is_some() {
                restore_cooperative_throttle(foreground_process_id);
            }
            let mut excluded_process_ids = HashSet::new();
            excluded_process_ids.insert(current_process_id);
            excluded_process_ids.insert(foreground_process_id);

            let candidates = enumerate_throttleable_user_session_processes(
                current_session_id,
                &excluded_process_ids,
            );
            let live_candidate_ids: HashSet<u32> =
                candidates.iter().map(|(process_id, _)| *process_id).collect();
            throttled_processes.retain(|process_id, _| live_candidate_ids.contains(process_id));

            for (candidate_process_id, candidate_name) in candidates {
                if !throttled_processes.contains_key(&candidate_process_id)
                    && apply_cooperative_throttle(candidate_process_id, &background_cpu_set_ids)
                {
                    throttled_processes.insert(candidate_process_id, candidate_name);
                }
            }
        } else if !throttled_processes.is_empty() {
            restore_all_throttled(&mut throttled_processes);
        }
    }

    restore_all_throttled(&mut throttled_processes);
    crate::sys::logger::append_log("[ModoJogoCooperativo] Encerrado com restauracao completa.");
    unsafe {
        CloseHandle(stop_event_handle);
        CloseHandle(mutex_handle);
    }
    0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CooperativeGameModeBackup {
    existed: bool,
    previous_command: Option<String>,
}

pub struct CooperativeGameModeTweak {
    meta: TweakMeta,
}

impl CooperativeGameModeTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.cooperative_game_mode",
                name: "Modo Jogo Cooperativo: Isolar apps web de fundo (Soft CPU Sets + EcoQoS)",
                category: Category::SystemKernel,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: false,
                description: "Executa um agente leve em segundo plano (01LowOS.exe --cooperative-game-mode) que, somente enquanto um jogo esta em tela cheia/sem borda em foco, aplica Windows Soft CPU Sets (ultimos 2-4 threads fora do Core 0) + EcoQoS + prioridade BelowNormal APENAS em processos web pesados de fundo (steamwebhelper, msedgewebview2, navegadores, Spotify, Widgets). Nunca usa prioridade Idle, nunca toca em jogos, anti-cheats, servicos da Sessao 0, dwm, explorer, audiodg ou Discord, e devolve tudo automaticamente no Alt+Tab ou ao fechar o jogo.",
                details: vec![
                    format!(r"HKCU\{RUN_SUBKEY}\{RUN_VALUE_NAME} = 01LowOS.exe --cooperative-game-mode"),
                    "APIs oficiais Win11: SetProcessDefaultCpuSets (soft) + SetProcessInformation(ProcessPowerThrottling / EcoQoS) + BelowNormal".into(),
                    "Preserva 100% jogos, anti-cheats, Sessao 0, audiodg, Discord, dwm e explorer".into(),
                ],
            },
        }
    }

    fn expected_run_command() -> Result<String, String> {
        let executable_path = std::env::current_exe()
            .map_err(|error| format!("Falha ao localizar executavel 01LowOS: {error}"))?;
        Ok(format!(
            "\"{}\" --cooperative-game-mode",
            executable_path.display()
        ))
    }

    fn spawn_worker_detached() -> Result<(), String> {
        let executable_path = std::env::current_exe()
            .map_err(|error| format!("Falha ao localizar executavel 01LowOS: {error}"))?;
        // Nota Win32: CREATE_NO_WINDOW e DETACHED_PROCESS sao mutuamente exclusivos no CreateProcessW
        // (combinar ambos retorna os error 50 / ERROR_NOT_SUPPORTED no Windows 11).
        Command::new(executable_path)
            .arg("--cooperative-game-mode")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .spawn()
            .map_err(|error| format!("Falha ao iniciar Modo Jogo Cooperativo: {error}"))?;
        Ok(())
    }
}

impl Tweak for CooperativeGameModeTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let registered = matches!(
            read_value(RegHive::Hkcu, RUN_SUBKEY, RUN_VALUE_NAME),
            Ok(Some(RegValue::String(command_text))) if command_text.contains("--cooperative-game-mode")
        );
        let running = is_cooperative_worker_running();
        match (registered, running) {
            (true, true) => TweakStatus::Applied,
            (false, false) => TweakStatus::NotApplied,
            (true, false) => TweakStatus::Partial("Registrado no logon (agente parado)".into()),
            (false, true) => TweakStatus::Partial("Agente em execucao (sem logon)".into()),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let command_string = Self::expected_run_command()?;
        let previous = read_value(RegHive::Hkcu, RUN_SUBKEY, RUN_VALUE_NAME)?;
        let backup_record = CooperativeGameModeBackup {
            existed: previous.is_some(),
            previous_command: match previous {
                Some(RegValue::String(text)) => Some(text),
                _ => None,
            },
        };
        let backup_json = serde_json::to_value(&backup_record).map_err(|error| error.to_string())?;
        let created_backup = backups.save_if_absent(self.meta.id, backup_json)?;

        if let Err(write_error) = write_value(
            RegHive::Hkcu,
            RUN_SUBKEY,
            RUN_VALUE_NAME,
            &RegValue::String(command_string),
        ) {
            if created_backup {
                let _ = backups.remove(self.meta.id);
            }
            return Err(write_error);
        }

        if !is_cooperative_worker_running() {
            if let Err(spawn_error) = Self::spawn_worker_detached() {
                let _ = delete_value(RegHive::Hkcu, RUN_SUBKEY, RUN_VALUE_NAME);
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(spawn_error);
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
        }

        Ok("Modo Jogo Cooperativo ativado e em execucao (Soft CPU Sets + EcoQoS).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let _ = signal_cooperative_worker_stop();
        std::thread::sleep(std::time::Duration::from_millis(150));

        if let Some(record) = backups.load(self.meta.id)? {
            let parsed: CooperativeGameModeBackup = serde_json::from_value(record.data)
                .map_err(|error| format!("Backup invalido: {error}"))?;
            if parsed.existed {
                if let Some(previous_command) = parsed.previous_command {
                    write_value(
                        RegHive::Hkcu,
                        RUN_SUBKEY,
                        RUN_VALUE_NAME,
                        &RegValue::String(previous_command),
                    )?;
                }
            } else {
                delete_value(RegHive::Hkcu, RUN_SUBKEY, RUN_VALUE_NAME)?;
            }
            backups.remove(self.meta.id)?;
            Ok("Modo Jogo Cooperativo parado e entrada de logon restaurada.".into())
        } else {
            Err("Nenhum backup encontrado para o Modo Jogo Cooperativo.".into())
        }
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let _ = signal_cooperative_worker_stop();
        delete_value(RegHive::Hkcu, RUN_SUBKEY, RUN_VALUE_NAME)?;
        Ok("Modo Jogo Cooperativo desligado e removido do logon.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_background_cpu_set_ids_targets_tail_cores_safely() {
        assert_eq!(select_background_cpu_set_ids(&[256, 257]), Vec::<u32>::new());
        assert_eq!(
            select_background_cpu_set_ids(&[256, 257, 258, 259, 260, 261, 262, 263]),
            vec![262, 263]
        );
        let sixteen_threads: Vec<u32> = (256..272).collect();
        assert_eq!(
            select_background_cpu_set_ids(&sixteen_threads),
            vec![268, 269, 270, 271]
        );
    }

    #[test]
    fn background_process_allowlist_protects_audio_discord_and_system() {
        assert!(is_throttleable_background_process_name("steamwebhelper.exe"));
        assert!(is_throttleable_background_process_name("MsEdgeWebView2.exe"));
        assert!(is_throttleable_background_process_name("chrome.exe"));
        assert!(is_throttleable_background_process_name("Spotify.exe"));

        assert!(!is_throttleable_background_process_name("Discord.exe"));
        assert!(!is_throttleable_background_process_name("audiodg.exe"));
        assert!(!is_throttleable_background_process_name("dwm.exe"));
        assert!(!is_throttleable_background_process_name("explorer.exe"));
        assert!(!is_throttleable_background_process_name("obs64.exe"));
        assert!(!is_throttleable_background_process_name("svchost.exe"));
        assert!(!is_throttleable_background_process_name("vgc.exe"));
    }

    #[test]
    fn game_executable_classifier_accepts_games_and_rejects_launchers_and_anticheats() {
        assert!(is_likely_game_executable_path(
            r"D:\SteamLibrary\steamapps\common\Battlefield 1\bf1.exe"
        ));
        assert!(is_likely_game_executable_path(
            r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"
        ));
        assert!(!is_likely_game_executable_path(
            r"C:\Program Files (x86)\Steam\steam.exe"
        ));
        assert!(!is_likely_game_executable_path(
            r"C:\Program Files (x86)\Steam\bin\cef\cef.win7x64\steamwebhelper.exe"
        ));
        assert!(!is_likely_game_executable_path(
            r"C:\Program Files\Riot Vanguard\vgc.exe"
        ));
        assert!(!is_likely_game_executable_path(
            r"C:\SteamLibrary\steamapps\common\DSX\DSX.exe"
        ));
        assert!(!is_likely_game_executable_path(
            r"C:\Windows\System32\notepad.exe"
        ));
    }
}
