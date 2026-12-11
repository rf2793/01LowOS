use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{CloseHandle, FreeLibrary, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
};

use crate::sys::cmd::run_powershell_checked;
use crate::sys::elevation::to_wide_null;

const RIOT_VANGUARD_BLOCKED: &[&str] = &[
    "valorant",
    "league",
    "riotclient",
    "vgc",
    "vgtray",
    "vanguard",
    "packman",
];

pub fn normalize_exe_name(input: &str) -> Result<String, String> {
    let trimmed = input.trim().trim_matches('"').trim();
    if trimmed.is_empty() {
        return Err("Informe o nome do executável (ex.: Cyberpunk2077.exe).".into());
    }
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.is_empty() {
        return Err("Nome de executável inválido.".into());
    }
    if !base
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' '))
    {
        return Err("Use apenas letras, números, ponto, hífen, sublinhado ou espaço.".into());
    }
    if base.to_ascii_lowercase().ends_with(".exe") {
        Ok(base.to_string())
    } else {
        Ok(format!("{base}.exe"))
    }
}

pub fn is_riot_vanguard_blocked(exe_name: &str) -> bool {
    let stem = exe_name
        .trim()
        .strip_suffix(".exe")
        .or_else(|| exe_name.trim().strip_suffix(".EXE"))
        .unwrap_or(exe_name.trim())
        .to_ascii_lowercase();
    RIOT_VANGUARD_BLOCKED
        .iter()
        .any(|pat| stem.contains(pat))
}

pub fn list_cfg_disabled_exes() -> Result<Vec<String>, String> {
    let script = r#"
$all = @(Get-ProcessMitigation -FullPolicy -ErrorAction Stop)
$out = @($all | Where-Object { $_.Cfg -and "$($_.Cfg.Enable)" -eq 'OFF' } | ForEach-Object { $_.ProcessName } | Where-Object { $_ } | Sort-Object -Unique)
if ($out.Count) { ConvertTo-Json -InputObject @($out) -Compress } else { '[]' }
"#;
    let res = run_powershell_checked(script)?;
    let list: Vec<String> = serde_json::from_str(res.stdout.trim())
        .map_err(|e| format!("Falha ao ler políticas CFG: {e}"))?;
    Ok(list)
}

pub fn disable_cfg_for_exe(input: &str) -> Result<String, String> {
    let exe = normalize_exe_name(input)?;
    if is_riot_vanguard_blocked(&exe) {
        return Err(format!(
            "Bloqueado por segurança: '{exe}' usa Riot Vanguard, que recusa abrir (erro VAN9002) se o CFG for desativado."
        ));
    }
    let escaped = exe.replace('\'', "''");
    let script = format!(
        "Set-ProcessMitigation -Name '{escaped}' -Disable CFG -ErrorAction Stop"
    );
    run_powershell_checked(&script)?;
    Ok(format!(
        "CFG desativado apenas para '{exe}' (reinicie o jogo para aplicar)."
    ))
}

pub fn restore_cfg_for_exe(exe_name: &str) -> Result<String, String> {
    let exe = normalize_exe_name(exe_name)?;
    let escaped = exe.replace('\'', "''");
    let script = format!(
        "Set-ProcessMitigation -Name '{escaped}' -Remove -Disable CFG -ErrorAction Stop"
    );
    run_powershell_checked(&script)?;
    Ok(format!("CFG restaurado ao padrão do sistema para '{exe}'."))
}

#[derive(Debug, Clone)]
pub struct ShaderCacheDir {
    pub label: String,
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
}

fn candidate_shader_dirs() -> Vec<(&'static str, PathBuf)> {
    let mut dirs = Vec::new();
    if let Some(la) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        dirs.push(("NVIDIA DXCache", la.join("NVIDIA").join("DXCache")));
        dirs.push(("NVIDIA GLCache", la.join("NVIDIA").join("GLCache")));
        dirs.push(("AMD DxCache", la.join("AMD").join("DxCache")));
        dirs.push(("AMD GLCache", la.join("AMD").join("GLCache")));
        dirs.push(("AMD VkCache", la.join("AMD").join("VkCache")));
        dirs.push(("Intel ShaderCache", la.join("Intel").join("ShaderCache")));
        dirs.push(("DirectX D3DSCache", la.join("D3DSCache")));
    }
    let pd = std::env::var_os("ProgramData")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"));
    dirs.push((
        "NVIDIA NV_Cache",
        pd.join("NVIDIA Corporation").join("NV_Cache"),
    ));
    dirs
}

fn dir_stats(dir: &Path) -> (usize, u64) {
    let mut files = 0usize;
    let mut bytes = 0u64;
    let Ok(rd) = fs::read_dir(dir) else {
        return (0, 0);
    };
    for entry in rd.flatten() {
        let p = entry.path();
        // file_type() nao segue links: juncoes/symlinks ficam fora da contagem (evita loop e
        // contar arquivos de outra pasta).
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            let (f, b) = dir_stats(&p);
            files += f;
            bytes += b;
        } else if let Ok(meta) = entry.metadata() {
            files += 1;
            bytes += meta.len();
        }
    }
    (files, bytes)
}

pub fn scan_shader_caches() -> Vec<ShaderCacheDir> {
    candidate_shader_dirs()
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(label, path)| {
            let (files, bytes) = dir_stats(&path);
            ShaderCacheDir {
                label: label.to_string(),
                path,
                files,
                bytes,
            }
        })
        .collect()
}

fn clear_dir_files(dir: &Path) -> (usize, u64, usize) {
    let mut deleted = 0usize;
    let mut freed = 0u64;
    let mut skipped = 0usize;
    let Ok(rd) = fs::read_dir(dir) else {
        return (0, 0, 0);
    };
    for entry in rd.flatten() {
        let p = entry.path();
        // Nunca entrar em juncao/symlink: a limpeza roda elevada e um link dentro de %TEMP%
        // apontando para outra pasta faria apagar arquivos fora do cache.
        let Ok(ft) = entry.file_type() else {
            skipped += 1;
            continue;
        };
        if ft.is_symlink() {
            skipped += 1;
            continue;
        }
        if ft.is_dir() {
            let (d, f, s) = clear_dir_files(&p);
            deleted += d;
            freed += f;
            skipped += s;
            let _ = fs::remove_dir(&p);
        } else {
            let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
            match fs::remove_file(&p) {
                Ok(()) => {
                    deleted += 1;
                    freed += len;
                }
                Err(_) => skipped += 1,
            }
        }
    }
    (deleted, freed, skipped)
}

pub fn clean_shader_caches() -> (usize, u64, usize) {
    let mut deleted = 0usize;
    let mut freed = 0u64;
    let mut skipped = 0usize;
    for (_, path) in candidate_shader_dirs() {
        if path.is_dir() {
            let (d, f, s) = clear_dir_files(&path);
            deleted += d;
            freed += f;
            skipped += s;
        }
    }
    (deleted, freed, skipped)
}

fn candidate_temp_dirs() -> Vec<(&'static str, PathBuf)> {
    let mut dirs = Vec::new();
    if let Some(t) = std::env::var_os("TEMP").map(PathBuf::from) {
        dirs.push(("Temp do Usuário", t));
    }
    let win_root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    dirs.push(("Windows\\Temp", win_root.join("Temp")));
    dirs.push((
        "Cache Windows Update",
        win_root.join("SoftwareDistribution").join("Download"),
    ));
    dirs
}

pub fn scan_temp_caches() -> Vec<ShaderCacheDir> {
    candidate_temp_dirs()
        .into_iter()
        .filter(|(_, p)| p.is_dir())
        .map(|(label, path)| {
            let (files, bytes) = dir_stats(&path);
            ShaderCacheDir {
                label: label.to_string(),
                path,
                files,
                bytes,
            }
        })
        .collect()
}

pub fn clean_temp_caches() -> (usize, u64, usize) {
    let mut deleted = 0usize;
    let mut freed = 0u64;
    let mut skipped = 0usize;
    for (_, path) in candidate_temp_dirs() {
        if path.is_dir() {
            let (d, f, s) = clear_dir_files(&path);
            deleted += d;
            freed += f;
            skipped += s;
        }
    }
    (deleted, freed, skipped)
}

#[derive(Debug, Clone)]
pub struct HealthItem {
    pub label: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone)]
pub struct RuntimePerformanceAlert {
    pub severity_warning: bool,
    pub title: &'static str,
    pub message: String,
}

const DISPLAY_CLASS_GUID: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
const PNP_MANAGER_RESOURCEMAP_KEY: &str = r"HARDWARE\RESOURCEMAP\PnP Manager\PnpManager";
const CM_DRP_PHYSICAL_DEVICE_OBJECT_NAME: u32 = 0x0000_000F;
const CR_SUCCESS: u32 = 0;

/// Interpreta o formato binario REG_RESOURCE_LIST (CM_PARTIAL_RESOURCE_DESCRIPTOR, 20 bytes em x64)
/// exatamente como Verificar_SAM_GPU.ps1, retornando o maior tamanho de BAR de memoria em bytes.
pub fn parse_resource_list_max_memory_bytes(raw_bytes: &[u8]) -> u64 {
    if raw_bytes.len() < 4 {
        return 0;
    }
    let descriptor_list_count =
        u32::from_le_bytes([raw_bytes[0], raw_bytes[1], raw_bytes[2], raw_bytes[3]]) as usize;
    let mut byte_offset = 4usize;
    let mut maximum_memory_bytes = 0u64;

    for _ in 0..descriptor_list_count {
        if byte_offset + 16 > raw_bytes.len() {
            break;
        }
        byte_offset += 12; // InterfaceType (4) + BusNumber (4) + Version (2) + Revision (2)
        let partial_descriptor_count = u32::from_le_bytes([
            raw_bytes[byte_offset],
            raw_bytes[byte_offset + 1],
            raw_bytes[byte_offset + 2],
            raw_bytes[byte_offset + 3],
        ]) as usize;
        byte_offset += 4;

        for _ in 0..partial_descriptor_count {
            if byte_offset + 20 > raw_bytes.len() {
                return maximum_memory_bytes;
            }
            let resource_type = raw_bytes[byte_offset];
            let resource_flags =
                u16::from_le_bytes([raw_bytes[byte_offset + 2], raw_bytes[byte_offset + 3]]);
            let mut resource_length = u32::from_le_bytes([
                raw_bytes[byte_offset + 12],
                raw_bytes[byte_offset + 13],
                raw_bytes[byte_offset + 14],
                raw_bytes[byte_offset + 15],
            ]) as u64;

            if resource_type == 7 {
                // CmResourceTypeMemoryLarge: CM_RESOURCE_MEMORY_LARGE_40 / 48 / 64
                if (resource_flags & 0x0200) != 0 {
                    resource_length <<= 8;
                } else if (resource_flags & 0x0400) != 0 {
                    resource_length <<= 16;
                } else if (resource_flags & 0x0800) != 0 {
                    resource_length <<= 32;
                }
            }
            if resource_type == 3 || resource_type == 7 {
                maximum_memory_bytes = maximum_memory_bytes.max(resource_length);
            }
            byte_offset += 20;
        }
    }
    maximum_memory_bytes
}

fn read_raw_hklm_registry_bytes(subkey: &str, value_name: &str) -> Option<Vec<u8>> {
    let subkey_wide = to_wide_null(subkey);
    let value_wide = to_wide_null(value_name);
    unsafe {
        let mut key_handle: HKEY = null_mut();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            subkey_wide.as_ptr(),
            0,
            KEY_READ,
            &mut key_handle,
        ) != 0
        {
            return None;
        }
        let mut value_type: u32 = 0;
        let mut required_bytes: u32 = 0;
        let size_status = RegQueryValueExW(
            key_handle,
            value_wide.as_ptr(),
            null(),
            &mut value_type,
            null_mut(),
            &mut required_bytes,
        );
        if size_status != 0 || required_bytes == 0 {
            RegCloseKey(key_handle);
            return None;
        }
        let mut buffer = vec![0u8; required_bytes as usize];
        let read_status = RegQueryValueExW(
            key_handle,
            value_wide.as_ptr(),
            null(),
            &mut value_type,
            buffer.as_mut_ptr(),
            &mut required_bytes,
        );
        RegCloseKey(key_handle);
        if read_status != 0 {
            return None;
        }
        buffer.truncate(required_bytes as usize);
        Some(buffer)
    }
}

fn query_device_pdo_name(device_instance_id: &str) -> Option<String> {
    type FnCmLocateDevNodeW = unsafe extern "system" fn(*mut u32, *const u16, u32) -> u32;
    type FnCmGetDevNodeRegistryPropertyW = unsafe extern "system" fn(
        u32,
        u32,
        *mut u32,
        *mut c_void,
        *mut u32,
        u32,
    ) -> u32;

    let library_name = to_wide_null("cfgmgr32.dll");
    unsafe {
        let module_handle = LoadLibraryExW(
            library_name.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module_handle.is_null() {
            return None;
        }
        let locate_proc = GetProcAddress(module_handle, c"CM_Locate_DevNodeW".as_ptr().cast());
        let prop_proc = GetProcAddress(
            module_handle,
            c"CM_Get_DevNode_Registry_PropertyW".as_ptr().cast(),
        );
        let (Some(locate_raw), Some(prop_raw)) = (locate_proc, prop_proc) else {
            FreeLibrary(module_handle);
            return None;
        };
        let locate_fn: FnCmLocateDevNodeW = std::mem::transmute(locate_raw);
        let prop_fn: FnCmGetDevNodeRegistryPropertyW = std::mem::transmute(prop_raw);

        let instance_wide = to_wide_null(device_instance_id);
        let mut device_node: u32 = 0;
        if locate_fn(&mut device_node, instance_wide.as_ptr(), 0) != CR_SUCCESS {
            FreeLibrary(module_handle);
            return None;
        }
        let mut property_type: u32 = 0;
        let mut byte_length: u32 = 512;
        let mut wide_buffer = vec![0u16; 256];
        let status = prop_fn(
            device_node,
            CM_DRP_PHYSICAL_DEVICE_OBJECT_NAME,
            &mut property_type,
            wide_buffer.as_mut_ptr() as *mut c_void,
            &mut byte_length,
            0,
        );
        FreeLibrary(module_handle);
        if status != CR_SUCCESS || byte_length < 2 {
            return None;
        }
        let char_count = (byte_length as usize / 2).min(wide_buffer.len());
        let trimmed_len = wide_buffer[..char_count]
            .iter()
            .position(|&code_unit| code_unit == 0)
            .unwrap_or(char_count);
        Some(String::from_utf16_lossy(&wide_buffer[..trimmed_len]))
    }
}

/// Le o maior tamanho real de BAR de memoria das GPUs PCI via RESOURCEMAP do PnP (sem o bug de 256 MB do WMI).
pub fn probe_gpu_resizable_bar_max_bytes() -> Option<u64> {
    use crate::sys::registry::{list_subkeys, read_value, RegHive, RegValue};

    let mut maximum_gpu_bar_bytes: Option<u64> = None;
    for vendor_key in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\PCI") {
        let vendor_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{vendor_key}");
        for instance_key in list_subkeys(RegHive::Hklm, &vendor_path) {
            let device_path = format!(r"{vendor_path}\{instance_key}");
            let class_guid = match read_value(RegHive::Hklm, &device_path, "ClassGUID") {
                Ok(Some(RegValue::String(text))) => text.to_ascii_lowercase(),
                _ => continue,
            };
            if class_guid != DISPLAY_CLASS_GUID {
                continue;
            }
            let device_instance_id = format!(r"PCI\{vendor_key}\{instance_key}");
            let Some(pdo_name) = query_device_pdo_name(&device_instance_id) else {
                continue;
            };
            let raw_value_name = format!("{pdo_name}.Raw");
            if let Some(raw_bytes) =
                read_raw_hklm_registry_bytes(PNP_MANAGER_RESOURCEMAP_KEY, &raw_value_name)
            {
                let bar_bytes = parse_resource_list_max_memory_bytes(&raw_bytes);
                if bar_bytes > 0 {
                    maximum_gpu_bar_bytes = Some(
                        maximum_gpu_bar_bytes.map_or(bar_bytes, |previous| previous.max(bar_bytes)),
                    );
                }
            }
        }
    }
    maximum_gpu_bar_bytes
}

/// Consulta a resolucao atual do timer do kernel via ntdll!NtQueryTimerResolution (unidades de 100 ns -> ms).
pub fn query_timer_resolution_milliseconds() -> Option<(f64, f64, f64)> {
    type FnNtQueryTimerResolution =
        unsafe extern "system" fn(*mut u32, *mut u32, *mut u32) -> i32;

    let library_name = to_wide_null("ntdll.dll");
    unsafe {
        let module_handle = LoadLibraryExW(
            library_name.as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module_handle.is_null() {
            return None;
        }
        let proc = GetProcAddress(
            module_handle,
            c"NtQueryTimerResolution".as_ptr().cast(),
        );
        let Some(raw_proc) = proc else {
            FreeLibrary(module_handle);
            return None;
        };
        let query_fn: FnNtQueryTimerResolution = std::mem::transmute(raw_proc);
        let mut minimum_resolution = 0u32;
        let mut maximum_resolution = 0u32;
        let mut current_resolution = 0u32;
        let status = query_fn(
            &mut minimum_resolution,
            &mut maximum_resolution,
            &mut current_resolution,
        );
        FreeLibrary(module_handle);
        if status != 0 {
            return None;
        }
        Some((
            minimum_resolution as f64 / 10_000.0,
            maximum_resolution as f64 / 10_000.0,
            current_resolution as f64 / 10_000.0,
        ))
    }
}

fn collect_running_process_names_lowercase() -> Vec<String> {
    let mut process_names = Vec::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot.is_null() || snapshot == INVALID_HANDLE_VALUE {
            return process_names;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&code_unit| code_unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                process_names
                    .push(String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase());
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }
    process_names
}

/// Le o bit 31 de ECX na folha CPUID 0x1 (Hypervisor Present): indica em tempo real
/// se o hipervisor / VBS esta realmente rodando na CPU, sem falso verde do registro.
pub fn is_hypervisor_present_cpuid() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        let leaf_one = std::arch::x86_64::__cpuid(1);
        (leaf_one.ecx & (1 << 31)) != 0
    }
    #[cfg(target_arch = "x86")]
    {
        let leaf_one = std::arch::x86::__cpuid(1);
        (leaf_one.ecx & (1 << 31)) != 0
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}

pub fn detect_runtime_performance_alerts() -> Vec<RuntimePerformanceAlert> {
    let running_processes = collect_running_process_names_lowercase();
    let mut alerts = Vec::new();

    if is_hypervisor_present_cpuid() {
        alerts.push(RuntimePerformanceAlert {
            severity_warning: true,
            title: "Hipervisor / VBS ativo em execucao (CPUID)",
            message: "O hipervisor do Windows ainda esta carregado na CPU. Aplique sys.vbs_hvci_off (inclui WindowsHello VBS) + sys.hypervisor_off (hypervisorlaunchtype + vsmlaunchtype off) e reinicie; se persistir, ha UEFI Lock na NVRAM (SecConfig.efi ou desativar SVM/VT-x na BIOS).".into(),
        });
    }

    if running_processes
        .iter()
        .any(|name| name == "nvidia overlay.exe")
    {
        alerts.push(RuntimePerformanceAlert {
            severity_warning: true,
            title: "NVIDIA App Overlay ativo",
            message: "Confira no NVIDIA App > Configuracoes > Recursos se 'Filtros de Jogo e Modo Foto' esta DESLIGADO (quando ativo, pode reduzir FPS e 1% low em 2%-15% mesmo sem filtros aplicados).".into(),
        });
    }

    if running_processes
        .iter()
        .any(|name| name == "msiafterburner.exe")
    {
        alerts.push(RuntimePerformanceAlert {
            severity_warning: true,
            title: "MSI Afterburner em execucao",
            message: "Desative o monitoramento do sensor 'GPU Power / Power %' no Afterburner: o polling periodico desse sensor causa picos de frametime (microstutter) em GPUs NVIDIA.".into(),
        });
    }

    if running_processes
        .iter()
        .any(|name| name == "discord.exe")
    {
        alerts.push(RuntimePerformanceAlert {
            severity_warning: false,
            title: "Discord em execucao",
            message: "Se notar quedas de 1% low, desligue 'Aceleracao de Hardware' e o Overlay dentro do Discord para evitar disputa com filas de GPU/MPO durante partidas.".into(),
        });
    }

    if let Ok((active_guid, _)) = crate::tweaks::power::PowerPlanTweak::get_active_scheme_line() {
        if !active_guid.eq_ignore_ascii_case("381b4222-f694-41f0-9685-ff5bb260df2e") {
            alerts.push(RuntimePerformanceAlert {
                severity_warning: true,
                title: "Plano de energia fora do Equilibrado",
                message: "O Power Mode Overlay ('Melhor desempenho') do Windows 11 e o core parking em CPUs X3D Dual-CCD atuam sobre o plano Equilibrado. Prefira 'power.balanced_io_max' + 'power.overlay_best_perf'.".into(),
            });
        }
    }

    let alerts_entries = list_game_runasadmin_entries();
    if !alerts_entries.is_empty() {
        let preview: Vec<String> = alerts_entries
            .iter()
            .take(3)
            .map(|entry| {
                let file_name = Path::new(&entry.executable_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&entry.executable_path);
                format!("{file_name} [{}]", entry.location_label)
            })
            .collect();
        let extra = if alerts_entries.len() > 3 {
            format!(" (+{})", alerts_entries.len() - 3)
        } else {
            String::new()
        };
        alerts.push(RuntimePerformanceAlert {
            severity_warning: true,
            title: "Conflito UIPI / Overlay Steam (RUNASADMIN)",
            message: format!(
                "Detectado RUNASADMIN em {}{extra}. Jogos/launchers elevados impedem a Steam (sem Admin) de injetar GameOverlayRenderer64.dll via UIPI — mesmo ocultos em HKLM\\WOW6432Node. Remova em Ferramentas #5 ou aplique 'gpu.steam_overlay_uipi_clean'.",
                preview.join(", ")
            ),
        });
    }

    if is_steam_running_elevated() {
        alerts.push(RuntimePerformanceAlert {
            severity_warning: true,
            title: "Steam rodando como Administrador",
            message: "steam.exe esta elevado (Admin) com UAC ativo, o que quebra overlay/drag-and-drop e pode falhar launchers como EA App. Feche a Steam e abra novamente sem privilegios de Administrador.".into(),
        });
    }

    alerts
}

/// Executa ReTrim sob demanda em todos os volumes SSD/NVMe fixos (importante quando a manutencao automatica esta desativada).
pub fn run_ssd_retrim_now() -> Result<String, String> {
    let script = r#"
$vols = @(Get-Volume | Where-Object { $_.DriveLetter -and $_.DriveType -eq 'Fixed' -and $_.FileSystem -in @('NTFS','ReFS') })
if (-not $vols.Count) { throw 'Nenhum volume NTFS/ReFS fixo encontrado.' }
$done = @()
$failed = @()
foreach ($v in $vols) {
    try {
        Optimize-Volume -DriveLetter $v.DriveLetter -ReTrim -ErrorAction Stop | Out-Null
        $done += "$($v.DriveLetter):"
    } catch {
        $failed += "$($v.DriveLetter): ($($_.Exception.Message))"
    }
}
if (-not $done.Count -and $failed.Count) { throw ($failed -join '; ') }
$msg = "ReTrim executado em: $($done -join ', ')"
if ($failed.Count) { $msg += " | Ignorados/erros: $($failed -join '; ')" }
Write-Output $msg
"#;
    let output = run_powershell_checked(script)?;
    Ok(output.stdout.trim().to_string())
}

fn svc_not_disabled(name: &str) -> bool {
    let subkey = format!(r"SYSTEM\CurrentControlSet\Services\{name}");
    !matches!(
        crate::sys::registry::read_value(crate::sys::registry::RegHive::Hklm, &subkey, "Start"),
        Ok(Some(crate::sys::registry::RegValue::DWord(4)))
    )
}

pub fn read_gaming_health() -> Vec<HealthItem> {
    use crate::sys::registry::{read_value, RegHive, RegValue};

    let hags = matches!(
        read_value(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers",
            "HwSchMode"
        ),
        Ok(Some(RegValue::DWord(2)))
    );
    let hvci_off = !matches!(
        read_value(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\DeviceGuard\Scenarios\HypervisorEnforcedCodeIntegrity",
            "Enabled"
        ),
        Ok(Some(RegValue::DWord(1)))
    );
    let game_mode = matches!(
        read_value(
            RegHive::Hkcu,
            r"Software\Microsoft\GameBar",
            "AutoGameModeEnabled"
        ),
        Ok(Some(RegValue::DWord(1)))
    );
    let onedrive_ok = svc_not_disabled("CldFlt");
    let exitlag_ok =
        svc_not_disabled("WinHttpAutoProxySvc") && svc_not_disabled("iphlpsvc") && svc_not_disabled("Wcmsvc");
    let ms_acc_ok = svc_not_disabled("TokenBroker") && svc_not_disabled("wlidsvc");
    let trim_ok = !matches!(
        read_value(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\FileSystem",
            "DisableDeleteNotify"
        ),
        Ok(Some(RegValue::DWord(1)))
    );
    let power_throttling_off = matches!(
        read_value(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\Power\PowerThrottling",
            "PowerThrottlingOff"
        ),
        Ok(Some(RegValue::DWord(1)))
    );
    let resizable_bar_item = match probe_gpu_resizable_bar_max_bytes() {
        Some(bytes) if bytes >= 1024 * 1024 * 1024 => {
            let gigabytes = bytes / (1024 * 1024 * 1024);
            HealthItem {
                label: "Resizable BAR / SAM",
                ok: true,
                detail: format!("Ativo ({gigabytes} GB)"),
            }
        }
        Some(bytes) => {
            let megabytes = bytes / (1024 * 1024);
            HealthItem {
                label: "Resizable BAR / SAM",
                ok: false,
                detail: format!("Inativo ({megabytes} MB)"),
            }
        }
        None => HealthItem {
            label: "Resizable BAR / SAM",
            ok: false,
            detail: "Nao detectado".into(),
        },
    };
    let timer_item = match query_timer_resolution_milliseconds() {
        Some((_, _, current_ms)) => HealthItem {
            label: "Timer Kernel",
            ok: true,
            detail: format!("{current_ms:.3} ms"),
        },
        None => HealthItem {
            label: "Timer Kernel",
            ok: false,
            detail: "Indisponivel".into(),
        },
    };
    let cooperative_mode_active =
        crate::tweaks::cooperative_game_mode::is_cooperative_worker_running();

    let hypervisor_running = is_hypervisor_present_cpuid();
    let vbs_real_off = hvci_off && !hypervisor_running;
    let vbs_detail = if vbs_real_off {
        "Desligado (Real)".into()
    } else if !hvci_off {
        "HVCI + Hipervisor ATIVO".into()
    } else {
        "Hipervisor/VBS ATIVO (CPUID)".into()
    };

    let runasadmin_entries = list_game_runasadmin_entries();
    let steam_elevated = is_steam_running_elevated();
    let overlay_uipi_ok = runasadmin_entries.is_empty() && !steam_elevated;
    let overlay_uipi_detail = if steam_elevated {
        "steam.exe elevado (Admin)".into()
    } else if !runasadmin_entries.is_empty() {
        format!("{} jogo(s) com RUNASADMIN", runasadmin_entries.len())
    } else {
        "Sem conflito UIPI".into()
    };

    vec![
        HealthItem {
            label: "HAGS",
            ok: hags,
            detail: if hags { "Ativo (2)".into() } else { "Inativo".into() },
        },
        resizable_bar_item,
        HealthItem {
            label: "VBS / Hipervisor",
            ok: vbs_real_off,
            detail: vbs_detail,
        },
        HealthItem {
            label: "Overlay Steam (UIPI)",
            ok: overlay_uipi_ok,
            detail: overlay_uipi_detail,
        },
        timer_item,
        HealthItem {
            label: "Modo Jogo Coop",
            ok: cooperative_mode_active,
            detail: if cooperative_mode_active {
                "Ativo".into()
            } else {
                "Parado".into()
            },
        },
        HealthItem {
            label: "Modo de Jogo",
            ok: game_mode,
            detail: if game_mode { "Ativo".into() } else { "Inativo".into() },
        },
        HealthItem {
            label: "TRIM SSD",
            ok: trim_ok,
            detail: if trim_ok { "Ativo".into() } else { "Desativado".into() },
        },
        HealthItem {
            label: "Power Throttling",
            ok: power_throttling_off,
            detail: if power_throttling_off { "Desligado".into() } else { "Padrao Win".into() },
        },
        HealthItem {
            label: "OneDrive (CldFlt)",
            ok: onedrive_ok,
            detail: if onedrive_ok { "Preservado".into() } else { "Desativado".into() },
        },
        HealthItem {
            label: "ExitLag / VPNs",
            ok: exitlag_ok,
            detail: if exitlag_ok { "Pronto".into() } else { "Servico bloqueado".into() },
        },
        HealthItem {
            label: "Conta Microsoft",
            ok: ms_acc_ok,
            detail: if ms_acc_ok { "Preservada".into() } else { "Servico bloqueado".into() },
        },
    ]
}

const APPCOMPAT_LAYERS_KEY: &str =
    r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const APPCOMPAT_LAYERS_HKLM_KEY: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const APPCOMPAT_LAYERS_WOW64_KEY: &str =
    r"SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const FSO_DISABLE_FLAG: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";
const RUNASADMIN_FLAG: &str = "RUNASADMIN";

pub const APPCOMPAT_LAYERS_LOCATIONS: &[(crate::sys::registry::RegHive, &str, &str)] = &[
    (
        crate::sys::registry::RegHive::Hkcu,
        APPCOMPAT_LAYERS_KEY,
        "HKCU",
    ),
    (
        crate::sys::registry::RegHive::Hklm,
        APPCOMPAT_LAYERS_HKLM_KEY,
        "HKLM",
    ),
    (
        crate::sys::registry::RegHive::Hklm,
        APPCOMPAT_LAYERS_WOW64_KEY,
        "HKLM\\WOW6432Node",
    ),
];

const GAME_RUNASADMIN_DIR_MARKERS: &[&str] = &[
    r"\games\",
    r"\jogos\",
    r"\steamapps\",
    r"\steamlibrary\",
    r"\epic games\",
    r"\riot games\",
    r"\ea games\",
    r"\origin games\",
    r"\ubisoft game launcher\",
    r"\battle.net\",
    r"\xboxgames\",
    r"\gog galaxy\",
    r"\rockstar games\",
    r"\amazon games\",
    r"\playnite\",
];

const GAME_LAUNCHER_EXES: &[&str] = &[
    "steam.exe",
    "epicgameslauncher.exe",
    "eadesktop.exe",
    "ubisoftconnect.exe",
    "upc.exe",
    "battle.net.exe",
    "galaxyclient.exe",
    "riotclientservices.exe",
    "riotclientux.exe",
    "playnite.desktopapp.exe",
    "playnite.fullscreenapp.exe",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameRunAsAdminEntry {
    pub hive: crate::sys::registry::RegHive,
    pub subkey: &'static str,
    pub location_label: &'static str,
    pub executable_path: String,
    pub raw_flags: String,
}

pub fn has_runasadmin_flag(raw_flags: &str) -> bool {
    raw_flags
        .split_whitespace()
        .any(|token| token.eq_ignore_ascii_case(RUNASADMIN_FLAG))
}

pub fn remove_runasadmin_flag(raw_flags: &str) -> Option<String> {
    let remaining: Vec<&str> = raw_flags
        .split_whitespace()
        .filter(|token| *token != "~" && !token.eq_ignore_ascii_case(RUNASADMIN_FLAG))
        .collect();
    if remaining.is_empty() {
        None
    } else {
        Some(format!("~ {}", remaining.join(" ")))
    }
}

pub fn is_game_or_launcher_executable_path(executable_path: &str) -> bool {
    let normalized = executable_path
        .trim()
        .trim_matches('"')
        .replace('/', "\\")
        .to_ascii_lowercase();
    if !normalized.ends_with(".exe") {
        return false;
    }
    if GAME_RUNASADMIN_DIR_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
    {
        return true;
    }
    let file_name = normalized.rsplit('\\').next().unwrap_or(&normalized);
    GAME_LAUNCHER_EXES.contains(&file_name)
}

/// Escaneia HKCU, HKLM e HKLM\WOW6432Node (AppCompatFlags\Layers) em busca de executaveis
/// de jogos ou launchers marcados com RUNASADMIN (causa direta de bloqueio UIPI no Overlay Steam).
pub fn list_game_runasadmin_entries() -> Vec<GameRunAsAdminEntry> {
    use crate::sys::registry::{list_value_names, read_value, RegValue};

    let mut entries = Vec::new();
    for &(hive, subkey, location_label) in APPCOMPAT_LAYERS_LOCATIONS {
        for value_name in list_value_names(hive, subkey) {
            if !is_game_or_launcher_executable_path(&value_name) {
                continue;
            }
            if let Ok(Some(RegValue::String(raw_flags))) = read_value(hive, subkey, &value_name) {
                if has_runasadmin_flag(&raw_flags) {
                    entries.push(GameRunAsAdminEntry {
                        hive,
                        subkey,
                        location_label,
                        executable_path: value_name,
                        raw_flags,
                    });
                }
            }
        }
    }
    entries.sort_by(|left, right| {
        left.executable_path
            .to_ascii_lowercase()
            .cmp(&right.executable_path.to_ascii_lowercase())
            .then_with(|| left.location_label.cmp(right.location_label))
    });
    entries
}

pub fn remove_runasadmin_for_entry(entry: &GameRunAsAdminEntry) -> Result<String, String> {
    use crate::sys::registry::{delete_value, read_value, write_value, RegValue};

    let current = match read_value(entry.hive, entry.subkey, &entry.executable_path)? {
        Some(RegValue::String(value)) => value,
        _ => {
            return Ok(format!(
                "RUNASADMIN ja estava ausente para '{}' ({}).",
                entry.executable_path, entry.location_label
            ));
        }
    };

    if let Some(updated_flags) = remove_runasadmin_flag(&current) {
        write_value(
            entry.hive,
            entry.subkey,
            &entry.executable_path,
            &RegValue::String(updated_flags),
        )?;
    } else {
        delete_value(entry.hive, entry.subkey, &entry.executable_path)?;
    }

    Ok(format!(
        "RUNASADMIN removido de '{}' ({}).",
        entry.executable_path, entry.location_label
    ))
}

pub fn is_steam_running_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    // Com EnableLUA=0 (UAC completamente desligado), todos os processos rodam elevados sem split-token.
    if matches!(
        crate::sys::registry::read_value(
            crate::sys::registry::RegHive::Hklm,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System",
            "EnableLUA",
        ),
        Ok(Some(crate::sys::registry::RegValue::DWord(0)))
    ) {
        return false;
    }

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found_elevated = false;

        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&code_unit| code_unit == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if exe_name.eq_ignore_ascii_case("steam.exe") {
                    let process_handle =
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                    if !process_handle.is_null() {
                        let mut token_handle = std::ptr::null_mut();
                        if OpenProcessToken(process_handle, TOKEN_QUERY, &mut token_handle) != 0
                            && !token_handle.is_null()
                        {
                            let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
                            let mut returned_bytes: u32 = 0;
                            if GetTokenInformation(
                                token_handle,
                                TokenElevation,
                                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                                &mut returned_bytes,
                            ) != 0
                                && elevation.TokenIsElevated != 0
                            {
                                found_elevated = true;
                            }
                            CloseHandle(token_handle);
                        }
                        CloseHandle(process_handle);
                    }
                    if found_elevated {
                        break;
                    }
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
        found_elevated
    }
}

pub fn validate_full_exe_path(input: &str) -> Result<String, String> {
    let clean = input.trim().trim_matches('"').trim().to_string();
    let bytes = clean.as_bytes();
    if bytes.len() < 7
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return Err("Informe o caminho completo do .exe (ex.: C:\\Jogos\\Game\\game.exe).".into());
    }
    if !clean.to_ascii_lowercase().ends_with(".exe") {
        return Err("O arquivo precisa terminar com .exe.".into());
    }
    if !Path::new(&clean).is_file() {
        return Err(format!("Executável não encontrado em '{clean}'."));
    }
    Ok(clean)
}

fn add_fso_flag(existing: Option<&str>) -> String {
    let mut tokens: Vec<&str> = existing
        .unwrap_or("")
        .split_whitespace()
        .filter(|t| *t != "~" && !t.eq_ignore_ascii_case(FSO_DISABLE_FLAG))
        .collect();
    tokens.push(FSO_DISABLE_FLAG);
    format!("~ {}", tokens.join(" "))
}

fn remove_fso_flag(existing: &str) -> Option<String> {
    let tokens: Vec<&str> = existing
        .split_whitespace()
        .filter(|t| *t != "~" && !t.eq_ignore_ascii_case(FSO_DISABLE_FLAG))
        .collect();
    if tokens.is_empty() {
        None
    } else {
        Some(format!("~ {}", tokens.join(" ")))
    }
}

const DEFENDER_ROOT_KEY: &str = r"SOFTWARE\Microsoft\Windows Defender";
const DEFENDER_FEATURES_KEY: &str = r"SOFTWARE\Microsoft\Windows Defender\Features";
const DEFENDER_REALTIME_KEY: &str = r"SOFTWARE\Microsoft\Windows Defender\Real-Time Protection";
const DEFENDER_POLICY_REALTIME_KEY: &str =
    r"SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DefenderGuardState {
    pub service_running: bool,
    pub tamper_protection_enabled: bool,
    pub realtime_protection_enabled: bool,
}

impl DefenderGuardState {
    pub fn blocks_disable_tweak(&self) -> bool {
        self.service_running
            && (self.tamper_protection_enabled || self.realtime_protection_enabled)
    }
}

pub fn is_tamper_protection_dword_enabled(value: u32) -> bool {
    (value & 1) != 0
}

/// Le o estado de "Protecao contra adulteracoes" (Tamper Protection) direto do registro
/// (somente leitura, <0.1 ms, sem PowerShell). Valores impares (1, 5) indicam ativo; pares (0, 4) inativo.
pub fn is_defender_tamper_protection_enabled() -> bool {
    matches!(
        crate::sys::registry::read_value(
            crate::sys::registry::RegHive::Hklm,
            DEFENDER_FEATURES_KEY,
            "TamperProtection",
        ),
        Ok(Some(crate::sys::registry::RegValue::DWord(value)))
            if is_tamper_protection_dword_enabled(value)
    )
}

/// Leitura instantanea via registro das travas do Windows Defender para estado inicial da UI.
pub fn read_defender_guard_state_fast() -> DefenderGuardState {
    use crate::sys::registry::{read_value, RegHive, RegValue};

    let service_running = !matches!(
        read_value(RegHive::Hklm, DEFENDER_ROOT_KEY, "IsServiceRunning"),
        Ok(Some(RegValue::DWord(0)))
    );
    if !service_running {
        return DefenderGuardState {
            service_running: false,
            tamper_protection_enabled: false,
            realtime_protection_enabled: false,
        };
    }

    let tamper_protection_enabled = is_defender_tamper_protection_enabled();
    let realtime_disabled_in_registry = matches!(
        read_value(RegHive::Hklm, DEFENDER_REALTIME_KEY, "DisableRealtimeMonitoring"),
        Ok(Some(RegValue::DWord(1)))
    ) || matches!(
        read_value(
            RegHive::Hklm,
            DEFENDER_POLICY_REALTIME_KEY,
            "DisableRealtimeMonitoring",
        ),
        Ok(Some(RegValue::DWord(1)))
    );

    DefenderGuardState {
        service_running: true,
        tamper_protection_enabled,
        realtime_protection_enabled: !realtime_disabled_in_registry,
    }
}

pub fn parse_defender_guard_state_output(raw_output: &str) -> Option<DefenderGuardState> {
    let trimmed = raw_output.trim();
    let mut parts = trimmed.split('|');
    let service_flag = parts.next()?.trim();
    let tamper_flag = parts.next()?.trim();
    let realtime_flag = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    let parse_flag = |flag: &str| match flag {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    Some(DefenderGuardState {
        service_running: parse_flag(service_flag)?,
        tamper_protection_enabled: parse_flag(tamper_flag)?,
        realtime_protection_enabled: parse_flag(realtime_flag)?,
    })
}

/// Consulta oficial via Get-MpComputerStatus (somente leitura, executada em thread de fundo)
/// para refletir exatamente os interruptores de Seguranca do Windows.
pub fn query_defender_guard_state_exact() -> DefenderGuardState {
    let script = r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') { Write-Output '0|0|0'; exit 0 }
$status = Get-MpComputerStatus -ErrorAction Stop
$tamper = if ([bool]$status.IsTamperProtected) { 1 } else { 0 }
$realtime = if ([bool]$status.RealTimeProtectionEnabled) { 1 } else { 0 }
Write-Output "1|$tamper|$realtime"
"#;
    match crate::sys::cmd::run_powershell_checked(script) {
        Ok(output) => parse_defender_guard_state_output(&output.stdout)
            .unwrap_or_else(read_defender_guard_state_fast),
        Err(_) => read_defender_guard_state_fast(),
    }
}

/// Abre diretamente a tela "Configuracoes de protecao contra virus e ameacas" da Seguranca do Windows,
/// onde o usuario pode desativar manualmente a "Protecao em tempo real" e a "Protecao contra adulteracoes".
pub fn open_windows_defender_threat_settings() -> Result<(), String> {
    crate::links::open_url("windowsdefender://threatsettings")
}

pub fn list_fso_disabled_exes() -> Vec<String> {
    use crate::sys::registry::{list_value_names, read_value, RegHive, RegValue};
    let mut list = Vec::new();
    for name in list_value_names(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY) {
        if let Ok(Some(RegValue::String(val))) =
            read_value(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY, &name)
        {
            if val
                .split_whitespace()
                .any(|t| t.eq_ignore_ascii_case(FSO_DISABLE_FLAG))
            {
                list.push(name);
            }
        }
    }
    list.sort();
    list
}

pub fn disable_fso_for_exe(input: &str) -> Result<String, String> {
    use crate::sys::registry::{read_value, write_value, RegHive, RegValue};
    let exe_path = validate_full_exe_path(input)?;
    let existing = match read_value(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY, &exe_path)? {
        Some(RegValue::String(s)) => Some(s),
        _ => None,
    };
    let new_val = add_fso_flag(existing.as_deref());
    write_value(
        RegHive::Hkcu,
        APPCOMPAT_LAYERS_KEY,
        &exe_path,
        &RegValue::String(new_val),
    )?;
    let has_runasadmin_anywhere = APPCOMPAT_LAYERS_LOCATIONS.iter().any(|&(hive, subkey, _)| {
        matches!(
            read_value(hive, subkey, &exe_path),
            Ok(Some(RegValue::String(flags))) if has_runasadmin_flag(&flags)
        )
    });
    if has_runasadmin_anywhere {
        Ok(format!(
            "Fullscreen Optimizations desativado para '{exe_path}'. Aviso: RUNASADMIN detectado neste executavel (pode bloquear o Overlay da Steam via UIPI — remova logo abaixo)."
        ))
    } else {
        Ok(format!(
            "Fullscreen Optimizations desativado para '{exe_path}'."
        ))
    }
}

pub fn restore_fso_for_exe(exe_path: &str) -> Result<String, String> {
    use crate::sys::registry::{delete_value, read_value, write_value, RegHive, RegValue};
    let clean = exe_path.trim().trim_matches('"').trim();
    if let Ok(Some(RegValue::String(cur))) =
        read_value(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY, clean)
    {
        if let Some(updated) = remove_fso_flag(&cur) {
            write_value(
                RegHive::Hkcu,
                APPCOMPAT_LAYERS_KEY,
                clean,
                &RegValue::String(updated),
            )?;
        } else {
            delete_value(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY, clean)?;
        }
    } else {
        delete_value(RegHive::Hkcu, APPCOMPAT_LAYERS_KEY, clean)?;
    }
    Ok(format!("FSO restaurado ao padrão para '{clean}'."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn riot_executables_are_blocked_from_cfg_override() {
        assert!(is_riot_vanguard_blocked("VALORANT-Win64-Shipping.exe"));
        assert!(is_riot_vanguard_blocked("League of Legends.exe"));
        assert!(is_riot_vanguard_blocked("RiotClientServices.exe"));
        assert!(is_riot_vanguard_blocked("vgc.exe"));
        assert!(!is_riot_vanguard_blocked("Cyberpunk2077.exe"));
        assert!(!is_riot_vanguard_blocked("bf1.exe"));
    }

    #[test]
    fn normalize_exe_name_works() {
        assert_eq!(normalize_exe_name("bf1").unwrap(), "bf1.exe");
        assert_eq!(
            normalize_exe_name(r#""D:\Jogos\Cyberpunk2077.exe""#).unwrap(),
            "Cyberpunk2077.exe"
        );
        assert!(normalize_exe_name("   ").is_err());
        assert!(normalize_exe_name("bad;cmd").is_err());
    }

    #[test]
    fn cache_cleaner_never_follows_junctions() {
        let base = std::env::temp_dir().join(format!("01lowos_junction_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let cache = base.join("cache");
        let outside = base.join("fora_do_cache");
        fs::create_dir_all(cache.join("sub")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(cache.join("sub").join("lixo.bin"), b"x").unwrap();
        fs::write(outside.join("importante.txt"), b"manter").unwrap();

        let link = cache.join("link");
        let made = crate::sys::cmd::run_hidden(
            "cmd.exe",
            &["/c", "mklink", "/J", &link.to_string_lossy(), &outside.to_string_lossy()],
        )
        .map(|o| o.success())
        .unwrap_or(false);
        assert!(made, "mklink /J falhou");

        let (deleted, _, skipped) = clear_dir_files(&cache);
        assert_eq!(deleted, 1);
        assert!(skipped >= 1);
        assert!(outside.join("importante.txt").is_file(), "limpeza atravessou a juncao");
        assert_eq!(dir_stats(&cache).0, 0);

        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn fso_layer_helpers_preserve_and_clean_flags() {
        assert!(validate_full_exe_path("cs2.exe").is_err());
        assert!(validate_full_exe_path(r"C:\__nonexistent_01lowos__\game.exe").is_err());
        assert_eq!(add_fso_flag(None), "~ DISABLEDXMAXIMIZEDWINDOWEDMODE");
        assert_eq!(
            add_fso_flag(Some("~ HIGHDPIAWARE")),
            "~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE"
        );
        assert_eq!(remove_fso_flag("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"), None);
        assert_eq!(
            remove_fso_flag("~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE").as_deref(),
            Some("~ HIGHDPIAWARE")
        );
    }

    #[test]
    fn runasadmin_flag_helpers_preserve_other_compat_flags() {
        assert!(has_runasadmin_flag("RUNASADMIN"));
        assert!(has_runasadmin_flag("~ HIGHDPIAWARE runasadmin"));
        assert!(!has_runasadmin_flag("~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE"));

        assert_eq!(remove_runasadmin_flag("RUNASADMIN"), None);
        assert_eq!(remove_runasadmin_flag("~ RUNASADMIN"), None);
        assert_eq!(
            remove_runasadmin_flag("~ RUNASADMIN HIGHDPIAWARE").as_deref(),
            Some("~ HIGHDPIAWARE")
        );
        assert_eq!(
            remove_runasadmin_flag("~ DISABLEDXMAXIMIZEDWINDOWEDMODE runasadmin").as_deref(),
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE")
        );
    }

    #[test]
    fn game_or_launcher_path_classifier_targets_games_and_ignores_system_or_dev_apps() {
        assert!(is_game_or_launcher_executable_path(
            r"D:\Games\Grand Theft Auto VI\AmericasLauncher.exe"
        ));
        assert!(is_game_or_launcher_executable_path(
            r"D:\SteamLibrary\steamapps\common\CS2\game\bin\win64\cs2.exe"
        ));
        assert!(is_game_or_launcher_executable_path(
            r"C:\Program Files (x86)\Steam\steam.exe"
        ));
        assert!(is_game_or_launcher_executable_path(
            r"C:\Riot Games\League of Legends\Game\League of Legends.exe"
        ));
        assert!(!is_game_or_launcher_executable_path(
            r"C:\Users\rf279\AppData\Local\Programs\antigravity\Antigravity.exe"
        ));
        assert!(!is_game_or_launcher_executable_path(
            r"C:\Program Files (x86)\AMD\Chipset_Software\QT_Dependencies\Setup.exe"
        ));
    }

    #[test]
    fn tamper_protection_dword_classifier_matches_windows_values() {
        assert!(is_tamper_protection_dword_enabled(1));
        assert!(is_tamper_protection_dword_enabled(5));
        assert!(!is_tamper_protection_dword_enabled(0));
        assert!(!is_tamper_protection_dword_enabled(4));
    }

    #[test]
    fn defender_guard_state_parser_and_blocking_logic_work() {
        let both_on = parse_defender_guard_state_output("1|1|1").unwrap();
        assert!(both_on.blocks_disable_tweak());

        let only_realtime_on = parse_defender_guard_state_output("1|0|1").unwrap();
        assert!(only_realtime_on.blocks_disable_tweak());

        let only_tamper_on = parse_defender_guard_state_output("1|1|0").unwrap();
        assert!(only_tamper_on.blocks_disable_tweak());

        let ready = parse_defender_guard_state_output("1|0|0").unwrap();
        assert!(!ready.blocks_disable_tweak());

        let stopped = parse_defender_guard_state_output("0|0|0").unwrap();
        assert!(!stopped.blocks_disable_tweak());

        assert!(parse_defender_guard_state_output("invalid").is_none());
        assert!(parse_defender_guard_state_output("1|0|2").is_none());
    }

    #[test]
    fn parse_resource_list_decodes_memory_large_40_bar() {
        // Synthetic REG_RESOURCE_LIST with 1 list and 1 CmResourceTypeMemoryLarge (type=7, flags=0x200 => <<8)
        // Raw length = 0x0400_0000 => shifted <<8 = 0x0004_0000_0000 = 16 GiB.
        let mut raw = Vec::new();
        raw.extend_from_slice(&1u32.to_le_bytes()); // Count = 1
        raw.extend_from_slice(&[0u8; 12]); // InterfaceType + BusNumber + Version + Revision
        raw.extend_from_slice(&1u32.to_le_bytes()); // PartialCount = 1
        let mut descriptor = [0u8; 20];
        descriptor[0] = 7; // CmResourceTypeMemoryLarge
        descriptor[2..4].copy_from_slice(&0x0200u16.to_le_bytes()); // LARGE_40
        descriptor[12..16].copy_from_slice(&0x0400_0000u32.to_le_bytes());
        raw.extend_from_slice(&descriptor);

        assert_eq!(
            parse_resource_list_max_memory_bytes(&raw),
            16 * 1024 * 1024 * 1024
        );
    }

    #[test]
    fn live_read_only_probe_resizable_bar_and_timer_resolution() {
        let timer = query_timer_resolution_milliseconds();
        println!("TIMER_RESOLUTION_MS={timer:?}");
        assert!(timer.is_some());

        let bar = probe_gpu_resizable_bar_max_bytes();
        println!("GPU_RESIZABLE_BAR_MAX_BYTES={bar:?}");
    }
}
