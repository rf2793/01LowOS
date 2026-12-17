use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::sys::backup::BackupStore;
use crate::sys::cmd::{run_hidden, run_powershell_checked};
use crate::sys::registry::{
    delete_value, delete_value_backup_restore, key_exists, list_subkeys, list_value_names,
    read_value, write_value, write_value_backup_restore, RegHive, RegValue,
};
use crate::tweaks::registry_tweak::{RegSnapshotEntry, RegistryTweak};
use crate::tweaks::{Category, RiskLevel, Tweak, TweakMeta, TweakStatus};

const PCI_CLASSES: &[&str] = &[
    "{4d36e968-e325-11ce-bfc1-08002be10318}",
    "{4d36e972-e325-11ce-bfc1-08002be10318}",
    "{36fc9e60-c465-11cf-8056-444553540000}",
    "{4d36e97b-e325-11ce-bfc1-08002be10318}",
    "{4d36e96a-e325-11ce-bfc1-08002be10318}",
];

pub struct LegacyHardwareIrqTweak {
    meta: TweakMeta,
}

impl LegacyHardwareIrqTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.legacy_cleanup_irq",
                name: "Limpeza: Remover afinidade fixa legada de IRQ/MSI em dispositivos PCI",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Remove AssignmentSetOverride, DevicePolicy, DevicePriority e MessageNumberLimit gravados por versões antigas quando presentes em Enum\\PCI (preserva MSISupported do driver).",
                details: vec![
                    r"Escaneia HKLM\SYSTEM\CurrentControlSet\Enum\PCI\*\*".into(),
                    "Remove valores apenas onde AssignmentSetOverride foi gravado".into(),
                    "Preserva MSISupported definido pelo INF do driver".into(),
                ],
            },
        }
    }

    fn scan_legacy_targets() -> Vec<(String, String)> {
        let mut ops = Vec::new();
        for vendor in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\PCI") {
            let v_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{vendor}");
            for device in list_subkeys(RegHive::Hklm, &v_path) {
                let dev_path = format!(r"{v_path}\{device}");
                let class_guid = match read_value(RegHive::Hklm, &dev_path, "ClassGUID") {
                    Ok(Some(RegValue::String(s))) => s.to_ascii_lowercase(),
                    _ => continue,
                };
                if !PCI_CLASSES.contains(&class_guid.as_str()) {
                    continue;
                }
                let aff_path = format!(r"{dev_path}\Device Parameters\Interrupt Management\Affinity Policy");
                if !matches!(
                    read_value(RegHive::Hklm, &aff_path, "AssignmentSetOverride"),
                    Ok(Some(_))
                ) {
                    continue;
                }
                for name in ["DevicePolicy", "AssignmentSetOverride", "DevicePriority"] {
                    if matches!(read_value(RegHive::Hklm, &aff_path, name), Ok(Some(_))) {
                        ops.push((aff_path.clone(), name.to_string()));
                    }
                }
                let msi_path = format!(
                    r"{dev_path}\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties"
                );
                if matches!(read_value(RegHive::Hklm, &msi_path, "MessageNumberLimit"), Ok(Some(_))) {
                    ops.push((msi_path, "MessageNumberLimit".to_string()));
                }
            }
        }
        ops
    }
}

impl Tweak for LegacyHardwareIrqTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_legacy_targets();
        if targets.is_empty() {
            TweakStatus::Applied
        } else {
            TweakStatus::NotApplied
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_legacy_targets();
        if targets.is_empty() {
            return Ok("Nenhuma afinidade fixa de IRQ legada encontrada.".into());
        }
        let mut snap = Vec::new();
        for (subkey, name) in &targets {
            let val = read_value(RegHive::Hklm, subkey, name)?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: subkey.clone(),
                name: name.clone(),
                existed: val.is_some(),
                value: val,
                use_backup_restore: false,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for (subkey, name) in &targets {
            if let Err(e) = delete_value(RegHive::Hklm, subkey, name) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!(
            "Removido(s) {} valor(es) legado(s) de afinidade PCI.",
            targets.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup encontrado para esta limpeza.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for entry in &snap {
            if entry.existed {
                if let Some(v) = &entry.value {
                    write_value(entry.hive, &entry.subkey, &entry.name, v)?;
                }
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("Restaurados {} valor(es) PCI.", snap.len()))
    }
}

pub struct MemoryCompressionTweak {
    meta: TweakMeta,
}

impl MemoryCompressionTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.memory_compression_off",
                name: "Desativar Compressão de Memória (MMAgent)",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Desativa compressão de memória em RAM via Disable-MMAgent -MemoryCompression (útil com 32 GB DDR5 para evitar trabalho de CPU comprimindo páginas).",
                details: vec![
                    "Get-MMAgent / Disable-MMAgent -MemoryCompression".into(),
                    "Reversão: garante SysMain rodando e chama Enable-MMAgent -MemoryCompression".into(),
                ],
            },
        }
    }

    fn is_enabled() -> Result<bool, String> {
        let out = run_powershell_checked("Write-Output ([bool](Get-MMAgent).MemoryCompression)")?;
        Ok(out.stdout.trim().eq_ignore_ascii_case("True"))
    }
}

impl Tweak for MemoryCompressionTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        match Self::is_enabled() {
            Ok(false) => TweakStatus::Applied,
            Ok(true) => TweakStatus::NotApplied,
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let was_enabled = Self::is_enabled()?;
        if !was_enabled {
            return Ok("Compressão de memória já estava desativada.".into());
        }
        let json = serde_json::json!({ "memory_compression": was_enabled });
        let created = backups.save_if_absent(self.meta.id, json)?;
        if let Err(e) = run_powershell_checked(
            "Start-Service SysMain -ErrorAction SilentlyContinue; Disable-MMAgent -MemoryCompression -ErrorAction Stop",
        ) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("Compressão de memória desativada (efeito completo após reiniciar).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup encontrado para Compressão de Memória.".into());
        };
        let was_enabled = rec.data["memory_compression"].as_bool().unwrap_or(true);
        if was_enabled {
            run_powershell_checked(
                "Start-Service SysMain -ErrorAction SilentlyContinue; Enable-MMAgent -MemoryCompression -ErrorAction Stop",
            )?;
        }
        backups.remove(self.meta.id)?;
        Ok(format!(
            "Compressão de memória restaurada (era {was_enabled})."
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_powershell_checked(
            "Start-Service SysMain -ErrorAction SilentlyContinue; Enable-MMAgent -MemoryCompression -ErrorAction Stop",
        )?;
        Ok("Compressão de memória reativada (padrão do Windows).".into())
    }
}

const ETW_AUTOLOGGERS: &[&str] = &[
    "AutoLogger-Diagtrack-Listener",
    "Diagtrack-Listener",
    "DiagLog",
    "WdiContextLog",
    "NetCore",
    "LwtNetLog",
    "WiFiSession",
    "RadioMgr",
    "SpoolerLogger",
    "Microsoft-Windows-Rdp-Graphics-RdpIdd-Trace",
    "ReFSLog",
    "DefenderApiLogger",
    "DefenderAuditLogger",
    "NtfsLog",
    "FilterMgr-Logger",
    "CimFSUnionFS-Filter",
    "ReadyBoot",
    "ScreenOnPowerStudyTraceSession",
    "CloudExperienceHostOobe",
    "SQMLogger",
];

/// EventLog Autologgers that must never be disabled so Windows Event Log stays
/// functional for troubleshooting crashes and errors.
pub const PROTECTED_EVENTLOG_AUTOLOGGERS: &[&str] = &[
    "EventLog-Application",
    "EventLog-System",
    "Eventlog-Security",
    "EventLog-Microsoft-Windows-CodeIntegrity-Verbose",
];

#[derive(Debug, Serialize, Deserialize)]
struct EtwSnapshotEntry {
    name: String,
    original_start: u32,
}

pub struct EtwAutologgerTweak {
    meta: TweakMeta,
}

impl EtwAutologgerTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "etw.autologgers_off",
                name: "Desativar 20 sessões de rastreamento ETW (Autologger)",
                category: Category::EtwAutologgers,
                risk: RiskLevel::Medium,
                requires_reboot: true,
                requires_admin: true,
                description: "Define Start=0 via REG_OPTION_BACKUP_RESTORE nos Autologgers não essenciais (incluindo AutoLogger-Diagtrack-Listener, ReadyBoot, ScreenOnPowerStudyTraceSession, CloudExperienceHostOobe, SQMLogger, rede, Wi-Fi e Defender) e envia logman stop. Preserva EventLog (Application/System/Security/CodeIntegrity), UBPM e Circular Kernel Context Logger.",
                details: ETW_AUTOLOGGERS
                    .iter()
                    .map(|n| format!("Autologger\\{n}\\Start = 0"))
                    .collect(),
            },
        }
    }

    fn subkey(name: &str) -> String {
        format!(r"SYSTEM\CurrentControlSet\Control\WMI\Autologger\{name}")
    }

    fn defender_active() -> bool {
        matches!(
            read_value(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Services\WinDefend", "Start"),
            Ok(Some(RegValue::DWord(s))) if s != 4
        )
    }

    fn is_protected_defender_logger(name: &str) -> bool {
        Self::defender_active() && (name == "DefenderApiLogger" || name == "DefenderAuditLogger")
    }

    /// Re-enables EventLog ETW Autologgers if an older version of `etw.autologgers_off`
    /// previously set them to `Start = 0`. Returns how many were restored.
    pub fn restore_eventlog_autologgers_if_disabled() -> Result<usize, String> {
        let mut restored = 0usize;
        let mut errs = Vec::new();
        for name in PROTECTED_EVENTLOG_AUTOLOGGERS {
            let sk = Self::subkey(name);
            if !key_exists(RegHive::Hklm, &sk) {
                continue;
            }
            if matches!(read_value(RegHive::Hklm, &sk, "Start"), Ok(Some(RegValue::DWord(0)))) {
                let val = RegValue::DWord(1);
                if let Err(e) = write_value_backup_restore(RegHive::Hklm, &sk, "Start", &val)
                    .or_else(|_| write_value(RegHive::Hklm, &sk, "Start", &val))
                {
                    errs.push(format!("{name}: {e}"));
                } else {
                    restored += 1;
                }
            }
        }
        if errs.is_empty() {
            Ok(restored)
        } else {
            Err(errs.join("; "))
        }
    }
}

impl Tweak for EtwAutologgerTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let mut present = 0usize;
        let mut off = 0usize;
        for name in ETW_AUTOLOGGERS {
            if Self::is_protected_defender_logger(name) {
                continue;
            }
            let sk = Self::subkey(name);
            if !key_exists(RegHive::Hklm, &sk) {
                continue;
            }
            present += 1;
            if matches!(read_value(RegHive::Hklm, &sk, "Start"), Ok(Some(RegValue::DWord(0)))) {
                off += 1;
            }
        }
        if present == 0 {
            TweakStatus::NotApplicable("Nenhum Autologger alvo encontrado".into())
        } else if off == present {
            TweakStatus::Applied
        } else if off == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{off}/{present} sessões"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let mut snap = Vec::new();
        let mut targets = Vec::new();
        for name in ETW_AUTOLOGGERS {
            if Self::is_protected_defender_logger(name) {
                continue;
            }
            let sk = Self::subkey(name);
            if !key_exists(RegHive::Hklm, &sk) {
                continue;
            }
            if let Ok(Some(RegValue::DWord(v))) = read_value(RegHive::Hklm, &sk, "Start") {
                snap.push(EtwSnapshotEntry {
                    name: (*name).to_string(),
                    original_start: v,
                });
                targets.push((*name, sk));
            }
        }
        if targets.is_empty() {
            return Ok("Nenhum Autologger encontrado.".into());
        }
        let json = serde_json::to_value(&snap).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        let mut errs = Vec::new();
        for (name, sk) in &targets {
            if let Err(e) = write_value_backup_restore(RegHive::Hklm, sk, "Start", &RegValue::DWord(0))
                .or_else(|_| write_value(RegHive::Hklm, sk, "Start", &RegValue::DWord(0)))
            {
                errs.push(format!("{name}: {e}"));
                continue;
            }
            let _ = run_hidden("logman.exe", &["stop", name, "-ets"]);
            if *name == "AutoLogger-Diagtrack-Listener" {
                let _ = run_hidden("logman.exe", &["stop", "Diagtrack-Listener", "-ets"]);
            }
        }
        if errs.is_empty() {
            Ok(format!("{} Autologger(s) desativado(s) (vale completo no boot).", targets.len()))
        } else {
            if created && errs.len() == targets.len() {
                let _ = backups.remove(self.meta.id);
            }
            Err(errs.join("; "))
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de Autologger encontrado.".into());
        };
        let snap: Vec<EtwSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| format!("Backup ETW inválido: {e}"))?;
        let mut errs = Vec::new();
        for entry in &snap {
            if Self::is_protected_defender_logger(&entry.name) {
                continue;
            }
            let sk = Self::subkey(&entry.name);
            if !key_exists(RegHive::Hklm, &sk) {
                continue;
            }
            let val = RegValue::DWord(entry.original_start);
            if let Err(e) = write_value_backup_restore(RegHive::Hklm, &sk, "Start", &val)
                .or_else(|_| write_value(RegHive::Hklm, &sk, "Start", &val))
            {
                errs.push(format!("{}: {e}", entry.name));
            }
        }
        if errs.is_empty() {
            backups.remove(self.meta.id)?;
            Ok(format!("{} Autologger(s) restaurado(s).", snap.len()))
        } else {
            Err(errs.join("; "))
        }
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let mut count = 0usize;
        for name in ETW_AUTOLOGGERS {
            if Self::is_protected_defender_logger(name) {
                continue;
            }
            let sk = Self::subkey(name);
            if !key_exists(RegHive::Hklm, &sk) {
                continue;
            }
            let val = RegValue::DWord(1);
            write_value_backup_restore(RegHive::Hklm, &sk, "Start", &val)
                .or_else(|_| write_value(RegHive::Hklm, &sk, "Start", &val))?;
            count += 1;
        }
        Ok(format!("{count} Autologger(s) definidos para Start=1 (padrão)."))
    }
}

pub struct SmartScreenAclTweak {
    meta: TweakMeta,
}

impl SmartScreenAclTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.smartscreen_acl",
                name: "Bloquear execução COM de smartscreen.exe (ACL)",
                category: Category::SystemKernel,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: true,
                description: "Nega execução para Todos (*S-1-1-0:(X)) em System32\\smartscreen.exe impedindo abertura em segundo plano via COM (-Embedding), salvando o SDDL original. Atenção: desativa a verificação do SmartScreen ao abrir apps.",
                details: vec![
                    r"Arquivo: %SystemRoot%\System32\smartscreen.exe".into(),
                    "Salva SDDL original no backup antes de aplicar icacls /deny *S-1-1-0:(X)".into(),
                    "Devolve propriedade do arquivo para NT SERVICE\\TrustedInstaller".into(),
                ],
            },
        }
    }

    fn exe_path() -> PathBuf {
        let root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        root.join("System32").join("smartscreen.exe")
    }
}

impl Tweak for SmartScreenAclTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let exe = Self::exe_path();
        if !exe.exists() {
            return TweakStatus::NotApplicable("smartscreen.exe ausente".into());
        }
        let p = exe.to_string_lossy().replace('\'', "''");
        let script = format!(
            r#"
$acl = Get-Acl -LiteralPath '{p}'
$hasDeny = @($acl.Access | Where-Object {{ $_.AccessControlType -eq 'Deny' -and $_.IdentityReference -match 'Everyone|Todos|S-1-1-0' }}).Count -gt 0
Write-Output $hasDeny
"#
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                if out.stdout.trim().eq_ignore_ascii_case("True") {
                    TweakStatus::Applied
                } else {
                    TweakStatus::NotApplied
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let exe = Self::exe_path();
        if !exe.exists() {
            return Ok("smartscreen.exe não está presente.".into());
        }
        let p = exe.to_string_lossy().replace('\'', "''");
        let sddl_out = run_powershell_checked(&format!("(Get-Acl -LiteralPath '{p}').Sddl"))?;
        let sddl = sddl_out.stdout.trim().to_string();
        let json = serde_json::json!({ "arquivo": exe.to_string_lossy(), "sddl": sddl });
        let created = backups.save_if_absent(self.meta.id, json)?;

        let apply_script = format!(
            r#"
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class Priv01Low {{
 [StructLayout(LayoutKind.Sequential, Pack=1)] struct TP {{ public int Count; public long Luid; public int Attr; }}
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr h, int acc, out IntPtr t);
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool LookupPrivilegeValue(string s, string n, out long l);
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool AdjustTokenPrivileges(IntPtr t, bool d, ref TP n, int l, IntPtr p, IntPtr r);
 [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
 public static bool Ativar(string nome){{ IntPtr t; if(!OpenProcessToken(GetCurrentProcess(),0x28,out t)) return false; var tp=new TP{{Count=1,Attr=2}}; if(!LookupPrivilegeValue(null,nome,out tp.Luid)) return false; return AdjustTokenPrivileges(t,false,ref tp,0,IntPtr.Zero,IntPtr.Zero) && Marshal.GetLastWin32Error()==0; }} }}
'@ -ErrorAction SilentlyContinue
[void][Priv01Low]::Ativar('SeRestorePrivilege')
[void][Priv01Low]::Ativar('SeTakeOwnershipPrivilege')
$exe = '{p}'
& takeown.exe /f $exe /a | Out-Null
& icacls.exe $exe /deny '*S-1-1-0:(X)' | Out-Null
$a = Get-Acl -LiteralPath $exe
$a.SetOwner((New-Object System.Security.Principal.NTAccount('NT SERVICE','TrustedInstaller')))
Set-Acl -LiteralPath $exe -AclObject $a -ErrorAction Stop
if (-not @((Get-Acl -LiteralPath $exe).Access | Where-Object {{ $_.AccessControlType -eq 'Deny' }}).Count) {{
    throw "Bloqueio ACL não aplicado em $exe"
}}
"#
        );
        match run_powershell_checked(&apply_script) {
            Ok(_) => Ok("Bloqueio de execução aplicado em smartscreen.exe.".into()),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup SDDL de smartscreen.exe encontrado.".into());
        };
        let arquivo = rec.data["arquivo"]
            .as_str()
            .ok_or("Backup SDDL sem caminho de arquivo.")?
            .replace('\'', "''");
        let sddl = rec.data["sddl"]
            .as_str()
            .ok_or("Backup SDDL inválido.")?
            .replace('\'', "''");

        let script = format!(
            r#"
Add-Type -TypeDefinition @'
using System; using System.Runtime.InteropServices;
public static class PrivRev01Low {{
 [StructLayout(LayoutKind.Sequential, Pack=1)] struct TP {{ public int Count; public long Luid; public int Attr; }}
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool OpenProcessToken(IntPtr h, int acc, out IntPtr t);
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool LookupPrivilegeValue(string s, string n, out long l);
 [DllImport("advapi32.dll", SetLastError=true)] static extern bool AdjustTokenPrivileges(IntPtr t, bool d, ref TP n, int l, IntPtr p, IntPtr r);
 [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();
 public static bool Ativar(string nome){{ IntPtr t; if(!OpenProcessToken(GetCurrentProcess(),0x28,out t)) return false; var tp=new TP{{Count=1,Attr=2}}; if(!LookupPrivilegeValue(null,nome,out tp.Luid)) return false; return AdjustTokenPrivileges(t,false,ref tp,0,IntPtr.Zero,IntPtr.Zero) && Marshal.GetLastWin32Error()==0; }} }}
'@ -ErrorAction SilentlyContinue
[void][PrivRev01Low]::Ativar('SeRestorePrivilege')
[void][PrivRev01Low]::Ativar('SeTakeOwnershipPrivilege')
$a = Get-Acl -LiteralPath '{arquivo}'
$a.SetSecurityDescriptorSddlForm('{sddl}')
Set-Acl -LiteralPath '{arquivo}' -AclObject $a -ErrorAction Stop
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok("ACL e proprietário originais de smartscreen.exe restaurados.".into())
    }
}

const SYSTEM_APPX_LIST: &[&str] = &[
    "Windows.CBSPreview",
    "Microsoft.Windows.XGpuEjectDialog",
    "Microsoft.MicrosoftEdgeDevToolsClient",
    "Microsoft.ECApp",
    "Microsoft.Windows.SecureAssessmentBrowser",
    "Microsoft.Windows.ParentalControls",
    "Microsoft.Windows.PeopleExperienceHost",
    "Microsoft.Windows.NarratorQuickStart",
    "Microsoft.Windows.AssignedAccessLockApp",
    "Microsoft.Windows.Apprep.ChxApp",
    "Microsoft.SecHealthUI",
    "Microsoft.Windows.ContentDeliveryManager",
    "Microsoft.Windows.PrintQueueActionCenter",
    "Microsoft.AsyncTextService",
    "MicrosoftWindows.61869720.Voiess",
    "MicrosoftWindows.61869721.Livtop",
    "MicrosoftWindows.61869722.Speion",
    "MicrosoftWindows.Client.CoreAI",
    "Microsoft.AIFabric.CBS.1.6",
    "Microsoft.Windows.AugLoop.CBS",
    "Microsoft.Windows.PinningConfirmationDialog",
];

#[derive(Debug, Serialize, Deserialize)]
struct AppxBackupEntry {
    name: String,
    full: String,
    family: String,
    local: String,
    sids: Vec<String>,
}

pub struct SystemAppxTweak {
    meta: TweakMeta,
}

impl SystemAppxTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.system_appx",
                name: "Desprovisionar 21 pacotes AppX de sistema sem uso para jogos",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: true,
                description: "Marca EndOfLife/Deprovisioned e remove para todos os usuários os 21 pacotes SystemApps não essenciais (preserva shell, OOBE, BioEnrollment/Windows Hello, captura de tela, XboxGameCallableUI e TextInputHost).",
                details: SYSTEM_APPX_LIST
                    .iter()
                    .map(|n| format!("AppX: {n}"))
                    .collect(),
            },
        }
    }

    fn ps_names() -> String {
        SYSTEM_APPX_LIST
            .iter()
            .map(|n| format!("'{n}'"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl Tweak for SystemAppxTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let names = Self::ps_names();
        let all_users = crate::sys::elevation::is_elevated();
        let script = if all_users {
            format!(
                r#"
$nomes = @({names})
$inst = 0
foreach ($n in $nomes) {{
    $p = Get-AppxPackage -AllUsers -Name $n -ErrorAction SilentlyContinue
    if ($p) {{
        $users = @($p | ForEach-Object {{ $_.PackageUserInformation }} | Where-Object {{ $_.UserSecurityId.Sid -ne 'S-1-5-18' -and "$($_.InstallState)" -eq 'Installed' }})
        if ($users.Count) {{ $inst++ }}
    }}
}}
Write-Output $inst
"#
            )
        } else {
            format!(
                r#"
$nomes = @({names})
$inst = 0
foreach ($n in $nomes) {{
    if (Get-AppxPackage -Name $n -ErrorAction SilentlyContinue) {{ $inst++ }}
}}
Write-Output $inst
"#
            )
        };
        match run_powershell_checked(&script) {
            Ok(out) => {
                let remaining: usize = out.stdout.trim().parse().unwrap_or(0);
                if remaining == 0 {
                    TweakStatus::Applied
                } else {
                    TweakStatus::Partial(format!("{remaining} pacote(s) ainda ativo(s)"))
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let names = Self::ps_names();
        let query = format!(
            r#"
function Get-SidsAppx($p){{
    $s=@('S-1-5-18')
    foreach($u in $p.PackageUserInformation){{
        if($u.UserSecurityId.Sid){{ $s+=$u.UserSecurityId.Sid }}
        elseif($u.UserSecurityId.Username){{ try{{ $s+=(New-Object System.Security.Principal.NTAccount($u.UserSecurityId.Username)).Translate([System.Security.Principal.SecurityIdentifier]).Value }}catch{{}} }}
    }}
    $s+=@(Get-CimInstance Win32_UserProfile -ErrorAction SilentlyContinue | Where-Object {{ -not $_.Special }} | ForEach-Object {{ $_.SID }})
    @($s | Where-Object {{ $_ }} | Select-Object -Unique)
}}
$alvo = @(foreach($n in @({names})) {{ Get-AppxPackage -AllUsers -Name $n -ErrorAction SilentlyContinue }})
$rows = foreach ($p in $alvo) {{
    [pscustomobject]@{{ name=$p.Name; full=$p.PackageFullName; family=$p.PackageFamilyName; local=$p.InstallLocation; sids=@(Get-SidsAppx $p) }}
}}
if ($rows) {{ ConvertTo-Json -InputObject @($rows) -Compress }} else {{ '[]' }}
"#
        );
        let out = run_powershell_checked(&query)?;
        let rows: Vec<AppxBackupEntry> =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(format!("Nenhum dos {} pacotes AppX alvo está instalado.", SYSTEM_APPX_LIST.len()));
        }
        let json = serde_json::to_value(&rows).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry["full"].as_str().unwrap_or("").to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
$base = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore'
$falhas = @()
$ok = 0
foreach ($p in $rows) {{
    foreach ($s in @($p.sids)) {{ New-Item -Path "$base\EndOfLife\$s\$($p.full)" -Force | Out-Null }}
    New-Item -Path "$base\Deprovisioned\$($p.family)" -Force | Out-Null
    $msg = $null
    try {{ Remove-AppxPackage -Package $p.full -AllUsers -ErrorAction Stop }} catch {{ $msg = $_.Exception.Message }}
    $resta = @(Get-AppxPackage -AllUsers -Name $p.name -ErrorAction SilentlyContinue | ForEach-Object {{ $_.PackageUserInformation }} |
        Where-Object {{ $_.UserSecurityId.Sid -ne 'S-1-5-18' -and "$($_.InstallState)" -eq 'Installed' }})
    if ($resta.Count) {{ $falhas += "$($p.name) ($msg)" }} else {{ $ok++ }}
}}
if ($falhas.Count) {{ throw ($falhas -join '; ') }}
Write-Output $ok
"#
        );
        match run_powershell_checked(&apply_script) {
            Ok(r) => Ok(format!("{} pacote(s) AppX de sistema removido(s).", r.stdout.trim())),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de AppX encontrado.".into());
        };
        let rows: Vec<AppxBackupEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
$base = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Appx\AppxAllUserStore'
$falhas = @()
foreach ($a in $rows) {{
    foreach ($s in @($a.sids)) {{ Remove-Item -LiteralPath "$base\EndOfLife\$s\$($a.full)" -Force -ErrorAction SilentlyContinue }}
    Remove-Item -LiteralPath "$base\Deprovisioned\$($a.family)" -Force -ErrorAction SilentlyContinue
    try {{ Add-AppxPackage -Register (Join-Path $a.local 'AppxManifest.xml') -DisableDevelopmentMode -ErrorAction Stop }}
    catch {{ $falhas += "$($a.name): $($_.Exception.Message)" }}
}}
if ($falhas.Count) {{ throw ($falhas -join '; ') }}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok(format!("{} pacote(s) AppX re-registrado(s).", rows.len()))
    }
}

const FW_GROUPS: &[&str] = &[
    "Network Discovery",
    "Cast to Device functionality",
    "Remote Assistance",
    "Wi-Fi Direct Network Discovery",
    "Connected Devices Platform",
    "mDNS",
    "WLAN Service - WFD Services Kernel Mode Driver Rules",
    "AllJoyn Router",
    "Wireless Display",
    "Windows Device Management",
    "Windows Default Lock Screen",
    "DIAL protocol server",
];

pub struct FirewallOrphansTweak {
    meta: TweakMeta,
}

impl FirewallOrphansTweak {
    pub fn new() -> Self {
        let mut details: Vec<String> = FW_GROUPS.iter().map(|g| format!("Grupo FW: {g}")).collect();
        details.push("Grupo FW: *SecHealthUI*".into());
        Self {
            meta: TweakMeta {
                id: "bloat.firewall_orphans",
                name: "Desativar regras de firewall órfãs (Descoberta, mDNS, Cast, Miracast, etc.)",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa regras de firewall ativas associadas a recursos removidos/desativados, salvando os nomes exatos para restauração.",
                details,
            },
        }
    }

    fn ps_groups() -> String {
        FW_GROUPS
            .iter()
            .map(|g| format!("'{g}'"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl Tweak for FirewallOrphansTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let groups = Self::ps_groups();
        let script = format!(
            r#"
$g = @({groups})
$active = @(Get-NetFirewallRule -Enabled True -ErrorAction SilentlyContinue | Where-Object {{ $g -contains $_.DisplayGroup -or $_.DisplayGroup -match 'SecHealthUI' }}).Count
Write-Output $active
"#
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                let active: usize = out.stdout.trim().parse().unwrap_or(0);
                if active == 0 {
                    TweakStatus::Applied
                } else {
                    TweakStatus::NotApplied
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let groups = Self::ps_groups();
        let query = format!(
            r#"
$g = @({groups})
$rules = @(Get-NetFirewallRule -Enabled True -ErrorAction SilentlyContinue | Where-Object {{ $g -contains $_.DisplayGroup -or $_.DisplayGroup -match 'SecHealthUI' }} | ForEach-Object {{ $_.Name }})
if ($rules.Count) {{ ConvertTo-Json -InputObject @($rules) -Compress }} else {{ '[]' }}
"#
        );
        let out = run_powershell_checked(&query)?;
        let names: Vec<String> = serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if names.is_empty() {
            return Ok("Nenhuma regra de firewall órfã ativa.".into());
        }
        let json = serde_json::to_value(&names).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry.as_str().unwrap_or("").to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&names)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply = format!(
            r#"
$names = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
if ($names.Count) {{ Disable-NetFirewallRule -Name $names -ErrorAction Stop }}
"#
        );
        match run_powershell_checked(&apply) {
            Ok(_) => Ok(format!("{} regra(s) de firewall desativada(s).", names.len())),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de regras de firewall encontrado.".into());
        };
        let names: Vec<String> =
            serde_json::from_value(rec.data).map_err(|e| format!("Backup inválido: {e}"))?;
        let escaped = serde_json::to_string(&names)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$names = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
if ($names.Count) {{ Enable-NetFirewallRule -Name $names -ErrorAction Stop }}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok(format!("{} regra(s) de firewall reativada(s).", names.len()))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct PnpDeviceEntry {
    name: String,
    instance_id: String,
}

pub struct PnpUnusedDevicesTweak {
    meta: TweakMeta,
}

impl PnpUnusedDevicesTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.pnp_unused",
                name: "Desativar dispositivos PnP sem uso (SATA vazio e Audio HDMI/DP de GPU)",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa controladoras SATA sem nenhum disco conectado e audio HDMI/DP ocioso de GPUs AMD/NVIDIA/Intel (inclusive NVIDIA Virtual Audio WDM), reduzindo dispositivos e interrupcoes ociosas. Preserva NdisVirtualBus (ExitLag/VPN) e placas de som USB/Realtek. Atencao: se usar som pelos alto-falantes do monitor/TV via cabo HDMI/DP, o audio do monitor fica desligado ate reverter.",
                details: vec![
                    "Controladoras SATA sem filhos conectados".into(),
                    "AMD High Definition Audio Device (HDMI/DP)".into(),
                    "NVIDIA High Definition Audio / NVIDIA Virtual Audio Device (HDMI/DP/WDM)".into(),
                    "Intel(R) Display Audio (HDMI/DP)".into(),
                ],
            },
        }
    }

    fn query_targets() -> Result<Vec<PnpDeviceEntry>, String> {
        let script = r#"
$disp = @()
$disp += @(Get-PnpDevice -PresentOnly -Class SCSIAdapter,HDC -ErrorAction SilentlyContinue | Where-Object { $_.FriendlyName -match 'SATA' -and $_.Status -eq 'OK' } |
    Where-Object { -not @((Get-PnpDeviceProperty -InstanceId $_.InstanceId -KeyName DEVPKEY_Device_Children -ErrorAction SilentlyContinue).Data | Where-Object { $_ }).Count })
$gpuAudioNames = @(
    'AMD High Definition Audio Device',
    'NVIDIA High Definition Audio',
    'NVIDIA Virtual Audio Device (Wave Extensible) (WDM)',
    'Intel(R) Display Audio'
)
$disp += @(Get-PnpDevice -PresentOnly -Class MEDIA -ErrorAction SilentlyContinue | Where-Object { $gpuAudioNames -contains $_.FriendlyName -and $_.Status -eq 'OK' })
$rows = foreach ($d in $disp) { [pscustomobject]@{ name = $d.FriendlyName; instance_id = $d.InstanceId } }
if ($rows) { ConvertTo-Json -InputObject @($rows) -Compress } else { '[]' }
"#;
        let out = run_powershell_checked(script)?;
        serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())
    }
}

impl Tweak for PnpUnusedDevicesTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        match Self::query_targets() {
            Ok(list) if list.is_empty() => TweakStatus::Applied,
            Ok(_) => TweakStatus::NotApplied,
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::query_targets()?;
        if targets.is_empty() {
            return Ok("Nenhum dispositivo PnP ocioso ativo encontrado.".into());
        }
        let json = serde_json::to_value(&targets).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry["instance_id"]
                .as_str()
                .unwrap_or("")
                .to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&targets)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
foreach ($d in $rows) {{
    Disable-PnpDevice -InstanceId $d.instance_id -Confirm:$false -ErrorAction Stop
}}
"#
        );
        match run_powershell_checked(&script) {
            Ok(_) => Ok(format!("{} dispositivo(s) PnP desativado(s).", targets.len())),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de dispositivos PnP encontrado.".into());
        };
        let rows: Vec<PnpDeviceEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
foreach ($d in $rows) {{
    Enable-PnpDevice -InstanceId $d.instance_id -Confirm:$false -ErrorAction Stop
}}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok(format!("{} dispositivo(s) PnP reativado(s).", rows.len()))
    }
}

const GPU_CLASS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";

pub struct AmdShaderCacheTweak {
    meta: TweakMeta,
}

impl AmdShaderCacheTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.amd_shader_cache",
                name: "GPU AMD: Cache de Shader em 'Always On'",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Define UMD\\ShaderCache = 32 00 para GPUs AMD (VEN_1002). Marca como N/A em sistemas com GPU NVIDIA (ex.: RTX 5080).",
                details: vec![
                    format!(r"HKLM\{GPU_CLASS_KEY}\00xx\UMD\ShaderCache = [0x32, 0x00]"),
                ],
            },
        }
    }

    fn amd_umd_keys() -> Vec<String> {
        let mut res = Vec::new();
        for sub in list_subkeys(RegHive::Hklm, GPU_CLASS_KEY) {
            if sub.len() != 4 || !sub.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dev_key = format!(r"{GPU_CLASS_KEY}\{sub}");
            if let Ok(Some(RegValue::String(id))) =
                read_value(RegHive::Hklm, &dev_key, "MatchingDeviceId")
            {
                if id.to_ascii_uppercase().contains("VEN_1002") {
                    let umd = format!(r"{dev_key}\UMD");
                    if key_exists(RegHive::Hklm, &umd) {
                        res.push(umd);
                    }
                }
            }
        }
        res
    }
}

impl Tweak for AmdShaderCacheTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let umds = Self::amd_umd_keys();
        if umds.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma GPU AMD (VEN_1002) detectada".into());
        }
        let target = vec![0x32u8, 0x00u8];
        let ok = umds
            .iter()
            .filter(|u| matches!(read_value(RegHive::Hklm, u, "ShaderCache"), Ok(Some(RegValue::Binary(b))) if b == target))
            .count();
        if ok == umds.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} GPUs AMD", umds.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let umds = Self::amd_umd_keys();
        if umds.is_empty() {
            return Err("Nenhuma GPU AMD (VEN_1002) instalada neste PC.".into());
        }
        let mut snap = Vec::new();
        for u in &umds {
            let cur = read_value(RegHive::Hklm, u, "ShaderCache")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: u.clone(),
                name: "ShaderCache".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: false,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for u in &umds {
            if let Err(e) = write_value(
                RegHive::Hklm,
                u,
                "ShaderCache",
                &RegValue::Binary(vec![0x32, 0x00]),
            ) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!("ShaderCache AMD definido em Always On ({} GPU(s)).", umds.len()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup do ShaderCache AMD encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("ShaderCache AMD restaurado ao padrão do driver.".into())
    }
}

pub struct PresentMonFpsTweak {
    meta: TweakMeta,
}

impl PresentMonFpsTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.presentmon_fps",
                name: "NVIDIA App / PresentMon: Permissões para FPS e Frametime",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Adiciona Users e o usuário atual ao grupo 'Performance Log Users' (SID S-1-5-32-559) e registra manifesto ETW FrameViewSDK (nvinstall.cmd) para métricas de FPS/1% low.",
                details: vec![
                    "Grupo local S-1-5-32-559 (Performance Log Users) += Users / usuário atual".into(),
                    r"Executa C:\Program Files\NVIDIA Corporation\FrameViewSDK\etw_nv\nvinstall.cmd se presente".into(),
                ],
            },
        }
    }
}

impl Tweak for PresentMonFpsTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let script = r#"
$g = Get-LocalGroup | Where-Object { $_.SID -eq 'S-1-5-32-559' } | Select-Object -First 1
if (-not $g) { Write-Output 'NA'; exit 0 }
$usersGroup = $null
try {
    $usersGroup = (New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')).Translate([System.Security.Principal.NTAccount]).Value
} catch {}
$members = @(Get-LocalGroupMember -Group $g.Name -ErrorAction SilentlyContinue | ForEach-Object { $_.Name })
$ok = ($members -match '\\Users$|\\Usuários$|\\Gamer$' -or ($usersGroup -and ($members -contains $usersGroup)) -or $members -contains "$env:USERDOMAIN\$env:USERNAME" -or $members -contains "$env:COMPUTERNAME\$env:USERNAME").Count -gt 0
Write-Output $ok
"#;
        match run_powershell_checked(script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NA" {
                    TweakStatus::NotApplicable("Grupo S-1-5-32-559 ausente".into())
                } else if s.eq_ignore_ascii_case("True") {
                    TweakStatus::Applied
                } else {
                    TweakStatus::NotApplied
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let script = r#"
$g = Get-LocalGroup | Where-Object { $_.SID -eq 'S-1-5-32-559' } | Select-Object -First 1
if (-not $g) { throw 'Grupo Performance Log Users (S-1-5-32-559) não encontrado.' }
$usersGroup = 'Users'
try {
    $usersGroup = (New-Object System.Security.Principal.SecurityIdentifier('S-1-5-32-545')).Translate([System.Security.Principal.NTAccount]).Value
} catch {}
$added = @()
$candidates = @($usersGroup, 'Gamer', "$env:USERDOMAIN\$env:USERNAME") | Where-Object { $_ } | Select-Object -Unique
foreach ($m in $candidates) {
    try {
        Add-LocalGroupMember -Group $g.Name -Member $m -ErrorAction Stop
        $added += $m
    } catch {}
}
$nvInst = 'C:\Program Files\NVIDIA Corporation\FrameViewSDK\etw_nv\nvinstall.cmd'
$nvRan = $false
if (Test-Path -LiteralPath $nvInst) {
    Start-Process cmd.exe -ArgumentList "/c cd /d `"$(Split-Path $nvInst)`" && nvinstall.cmd" -Wait -WindowStyle Hidden
    $nvRan = $true
}
[pscustomobject]@{ group = $g.Name; added = @($added); nv = $nvRan } | ConvertTo-Json -Compress
"#;
        let out = run_powershell_checked(script)?;
        let val: serde_json::Value =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        backups.save_if_absent(self.meta.id, val.clone())?;
        Ok(format!(
            "Permissões PresentMon configuradas (adicionados: {}, FrameView ETW: {}).",
            val["added"]
                .as_array()
                .map(|a| a.len())
                .unwrap_or(0),
            val["nv"].as_bool().unwrap_or(false)
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup PresentMon encontrado.".into());
        };
        let group = rec.data["group"].as_str().unwrap_or("Performance Log Users");
        let added = rec.data["added"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect::<Vec<_>>();
        if !added.is_empty() {
            let escaped = serde_json::to_string(&added)
                .map_err(|e| e.to_string())?
                .replace('\'', "''");
            let g_esc = group.replace('\'', "''");
            let script = format!(
                r#"
$members = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
foreach ($m in $members) {{
    Remove-LocalGroupMember -Group '{g_esc}' -Member $m -ErrorAction SilentlyContinue
}}
"#
            );
            run_powershell_checked(&script)?;
        }
        backups.remove(self.meta.id)?;
        Ok("Membros adicionados a Performance Log Users removidos.".into())
    }
}

pub struct ThirdPartyBloatTweak {
    meta: TweakMeta,
}

impl ThirdPartyBloatTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "svc.third_party_bloat",
                name: "Terceiros: Desativar serviços, tarefas e updates (AMD, Razer, MSI, ASUS, Google, Adobe, Intel DSA)",
                category: Category::ThirdParty,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa itens de atualização/telemetria de terceiros (Crash Defender, Razer Game Manager/Update, MSI Center, amd3dvcacheSvc, AsusUpdateCheck, GoogleUpdater, AdobeARMservice/AGSService, Intel DSAService/DSAUpdateService, NvDriverUpdateCheckDaily, NVIDIA App SelfUpdate, PlatformExperiencesHelper, StartCN/StartDVR, StartupApproved Razer/AMDNoiseSuppression/GoogleUpdaterTaskUser). Mantém Synapse/External Events utilizáveis manualmente.",
                details: vec![
                    "Serviços: AMD Crash Defender, Razer Game Manager 3/Update, MSI_Case/Center, amd3dvcacheSvc, AsusUpdateCheck, GoogleUpdater*, AdobeARMservice, AGSService, DSAService, DSAUpdateService".into(),
                    "Tarefas: AMDRyzenMasterSDKTask, AMD Check For Updates, AMDInstallLauncher, StartDVR, StartCN, NvDriverUpdateCheckDaily*, NVIDIA App SelfUpdate*, PlatformExperiencesHelper_*, GoogleUpdaterTaskSystem/User*, Adobe Acrobat Update Task*, AdobeGCInvoker*".into(),
                    "Drivers Ryzen Master V29/V32 Start=4, AMD DisableAutoUpdates=1, StartupApproved RazerAppEngine/AMDNoiseSuppression/GoogleUpdaterTaskUser*".into(),
                ],
            },
        }
    }
    fn service_names_powershell_list() -> &'static str {
        if crate::sys::cpu::is_dual_ccd_amd_x3d() {
            // Preserve amd3dvcacheSvc on Dual-CCD Ryzen X3D (7900X3D/7950X3D/9900X3D/9950X3D)
            // because core parking of the non-V-Cache CCD depends on it.
            "@('AMD Crash Defender Service','Razer Game Manager Service 3','Razer Update Service','MSI_Case_Service','MSI_Center_Service','AsusUpdateCheck','AdobeARMservice','AGSService','DSAService','DSAUpdateService')"
        } else {
            "@('AMD Crash Defender Service','Razer Game Manager Service 3','Razer Update Service','MSI_Case_Service','MSI_Center_Service','amd3dvcacheSvc','AsusUpdateCheck','AdobeARMservice','AGSService','DSAService','DSAUpdateService')"
        }
    }
}

impl Tweak for ThirdPartyBloatTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let names_literal = Self::service_names_powershell_list();
        let script = format!(
            r#"
$names = {names_literal}
$svcAll = @(Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | Where-Object {{ $names -contains $_.Name -or $_.Name -like 'GoogleUpdaterService*' -or $_.Name -like 'GoogleUpdaterInternalService*' }})
$svcPending = @($svcAll | Where-Object {{ $_.StartMode -ne 'Disabled' }}).Count
$tasksAll = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object {{
    $_.TaskName -in @('AMDRyzenMasterSDKTask','AMD Install Manager - Check For Updates','AMDInstallLauncher','StartDVR','StartCN') -or
    $_.TaskName -like 'GoogleUpdaterTaskSystem*' -or
    $_.TaskName -like 'GoogleUpdaterTaskUser*' -or
    $_.TaskName -like 'NvDriverUpdateCheckDaily*' -or
    $_.TaskName -like 'NVIDIA App SelfUpdate*' -or
    $_.TaskName -like 'PlatformExperiencesHelper_*' -or
    $_.TaskName -like 'Adobe Acrobat Update Task*' -or
    $_.TaskName -like 'AdobeGCInvoker*'
}})
$tasksPending = @($tasksAll | Where-Object {{ $_.State -ne 'Disabled' }}).Count
$drvPending = 0
$drvTotal = 0
foreach ($n in 'AMDRyzenMasterDriverV29','AMDRyzenMasterDriverV32') {{
    $st = (Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$n" -Name Start -ErrorAction SilentlyContinue).Start
    if ($null -ne $st) {{
        $drvTotal++
        if ($st -lt 4) {{ $drvPending++ }}
    }}
}}
$amdKey = 'HKLM:\SOFTWARE\AMD\AMDInstallManager\AutoUpdate'
$amdVal = (Get-ItemProperty -LiteralPath $amdKey -Name DisableAutoUpdates -ErrorAction SilentlyContinue).DisableAutoUpdates
$amdTotal = if ($null -ne $amdVal) {{ 1 }} else {{ 0 }}
$amdPending = if ($null -ne $amdVal -and $amdVal -ne 1) {{ 1 }} else {{ 0 }}
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$apKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$runReg = Get-Item -LiteralPath $runKey -ErrorAction SilentlyContinue
$apAtual = Get-ItemProperty -LiteralPath $apKey -ErrorAction SilentlyContinue
$runItems = @(if ($runReg) {{ $runReg.GetValueNames() | Where-Object {{ $_ -in @('RazerAppEngine','AMDNoiseSuppression') -or $_ -like 'GoogleUpdaterTaskUser*' }} }} else {{ @() }})
$runPending = @($runItems | Where-Object {{ -not ($apAtual -and $null -ne $apAtual.$_ -and ([int]@($apAtual.$_)[0] -band 1)) }}).Count
$total = $svcAll.Count + $tasksAll.Count + $runItems.Count + $drvTotal + $amdTotal
$pend = $svcPending + $tasksPending + $runPending + $drvPending + $amdPending
Write-Output "$pend/$total"
"#
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                if let Some((p, t)) = out.stdout.trim().split_once('/') {
                    let pend: usize = p.parse().unwrap_or(0);
                    let total: usize = t.parse().unwrap_or(0);
                    if total == 0 && pend == 0 {
                        TweakStatus::NotApplicable("Nenhum item de terceiros instalado".into())
                    } else if pend == 0 {
                        TweakStatus::Applied
                    } else if pend == total {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{}/{total} itens", total.saturating_sub(pend)))
                    }
                } else {
                    TweakStatus::Error(out.stdout)
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let names_literal = Self::service_names_powershell_list();
        let query_script = format!(
            "$names = {names_literal}\n{}",
            r#"
$found = @(Get-CimInstance Win32_Service -ErrorAction SilentlyContinue | Where-Object { $names -contains $_.Name -or $_.Name -like 'GoogleUpdaterService*' -or $_.Name -like 'GoogleUpdaterInternalService*' } | Where-Object { $_.StartMode -ne 'Disabled' })
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object {
    ($_.TaskName -in @('AMDRyzenMasterSDKTask','AMD Install Manager - Check For Updates','AMDInstallLauncher','StartDVR','StartCN') -or
    $_.TaskName -like 'GoogleUpdaterTaskSystem*' -or
    $_.TaskName -like 'GoogleUpdaterTaskUser*' -or
    $_.TaskName -like 'NvDriverUpdateCheckDaily*' -or
    $_.TaskName -like 'NVIDIA App SelfUpdate*' -or
    $_.TaskName -like 'PlatformExperiencesHelper_*' -or
    $_.TaskName -like 'Adobe Acrobat Update Task*' -or
    $_.TaskName -like 'AdobeGCInvoker*') -and $_.State -ne 'Disabled'
})
$drivers = @(foreach ($n in 'AMDRyzenMasterDriverV29','AMDRyzenMasterDriverV32') {
    $st = (Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$n" -Name Start -ErrorAction SilentlyContinue).Start
    if ($null -ne $st -and $st -lt 4) { [pscustomobject]@{ Name=$n; Start=$st } }
})
$amdKey = 'HKLM:\SOFTWARE\AMD\AMDInstallManager\AutoUpdate'
$amdAuto = @(Get-ItemProperty -LiteralPath $amdKey -Name DisableAutoUpdates -ErrorAction SilentlyContinue | Where-Object { $_.DisableAutoUpdates -ne 1 })
$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$apKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$runReg = Get-Item -LiteralPath $runKey -ErrorAction SilentlyContinue
$apAtual = Get-ItemProperty -LiteralPath $apKey -ErrorAction SilentlyContinue
$runItems = @(if ($runReg) { $runReg.GetValueNames() | Where-Object { $_ -in @('RazerAppEngine','AMDNoiseSuppression') -or $_ -like 'GoogleUpdaterTaskUser*' } |
    Where-Object { -not ($apAtual -and $null -ne $apAtual.$_ -and ([int]@($apAtual.$_)[0] -band 1)) } })

$snap = [ordered]@{
    servicos = @($found | ForEach-Object { [pscustomobject]@{ Name=$_.Name; StartMode=$_.StartMode; DelayedAutoStart=[bool](Get-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$($_.Name)" -Name DelayedAutostart -ErrorAction SilentlyContinue).DelayedAutostart } })
    tarefas = @($tasks | ForEach-Object { [pscustomobject]@{ TaskPath=$_.TaskPath; TaskName=$_.TaskName } })
    inicializacao = @($runItems | ForEach-Object { $b=$null; if($apAtual){$b=$apAtual.$_}; [pscustomobject]@{ Name=$_; Approved=$(if($null -ne $b){[Convert]::ToBase64String([byte[]]$b)}else{$null}) } })
    amd = @($amdAuto | ForEach-Object { [pscustomobject]@{ DisableAutoUpdates=$_.DisableAutoUpdates } })
    drivers = @($drivers)
}
$snap | ConvertTo-Json -Depth 4 -Compress
"#,
        );
        let out = run_powershell_checked(&query_script)?;
        let val: serde_json::Value =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        let count = val["servicos"].as_array().map(|a| a.len()).unwrap_or(0)
            + val["tarefas"].as_array().map(|a| a.len()).unwrap_or(0)
            + val["inicializacao"].as_array().map(|a| a.len()).unwrap_or(0)
            + val["drivers"].as_array().map(|a| a.len()).unwrap_or(0)
            + val["amd"].as_array().map(|a| a.len()).unwrap_or(0);
        if count == 0 {
            return Ok("0 item(ns) de terceiros pendentes.".into());
        }
        // Mescla em vez de save_if_absent: um backup antigo nao pode esconder itens novos.
        let (created, _) = backups.save_or_merge_lists(self.meta.id, val.clone(), |section, item| {
            match section {
                "tarefas" => format!(
                    "{}{}",
                    item["TaskPath"].as_str().unwrap_or(""),
                    item["TaskName"].as_str().unwrap_or("")
                ),
                // Valor unico: so o estado original (o primeiro salvo) importa.
                "amd" => String::new(),
                _ => item["Name"].as_str().unwrap_or("").to_string(),
            }
        })?;
        let escaped = serde_json::to_string(&val)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$snap = ConvertFrom-Json '{escaped}'
$amdKey = 'HKLM:\SOFTWARE\AMD\AMDInstallManager\AutoUpdate'
$apKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
foreach ($d in @($snap.drivers)) {{
    if (-not $d.Name) {{ continue }}
    Set-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$($d.Name)" -Name Start -Value 4 -Type DWord -ErrorAction Stop
}}
if (@($snap.amd).Count) {{
    Set-ItemProperty -LiteralPath $amdKey -Name DisableAutoUpdates -Value 1 -Type DWord -ErrorAction Stop
}}
foreach ($s in @($snap.servicos)) {{
    if (-not $s.Name) {{ continue }}
    Set-Service -Name $s.Name -StartupType Disabled -ErrorAction Stop
    Stop-Service -Name $s.Name -Force -ErrorAction SilentlyContinue
}}
foreach ($t in @($snap.tarefas)) {{
    if (-not $t.TaskName) {{ continue }}
    Stop-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction SilentlyContinue
    Disable-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction Stop | Out-Null
    Get-Process cpumetricsserver -ErrorAction SilentlyContinue | Stop-Process -Force
    if ($t.TaskName -eq 'StartCN') {{ Get-Process RadeonSoftware -ErrorAction SilentlyContinue | Stop-Process -Force }}
}}
foreach ($i in @($snap.inicializacao)) {{
    if (-not $i.Name) {{ continue }}
    if (-not (Test-Path -LiteralPath $apKey)) {{ New-Item -Path $apKey -Force | Out-Null }}
    New-ItemProperty -LiteralPath $apKey -Name $i.Name -Value ([byte[]](3,0,0,0,0,0,0,0,0,0,0,0)) -PropertyType Binary -Force | Out-Null
}}
Get-Process AMDInstallManager -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
# Sem isto, o $? falso do Get-Process silenciado (processo ausente) vira codigo 1 sem mensagem.
exit 0
"#
        );
        if let Err(e) = run_powershell_checked(&apply_script) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok(format!("{count} item(ns) de terceiros desativado(s)."))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de terceiros encontrado.".into());
        };
        let escaped = serde_json::to_string(&rec.data)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$snap = ConvertFrom-Json '{escaped}'
$map = @{{ Auto='Automatic'; Manual='Manual'; Disabled='Disabled' }}
$ausentes = 0
foreach ($r in @($snap.servicos)) {{
    if (-not $r.Name) {{ continue }}
    # Desinstalado ou trocado de versao (GoogleUpdater*): nao ha o que restaurar.
    if (-not (Get-Service -Name $r.Name -ErrorAction SilentlyContinue)) {{ $ausentes++; continue }}
    Set-Service -Name $r.Name -StartupType $map[[string]$r.StartMode] -ErrorAction Stop
    if ($r.DelayedAutoStart) {{ & sc.exe config "$($r.Name)" start= delayed-auto | Out-Null }}
    if ($r.StartMode -eq 'Auto') {{ Start-Service -Name $r.Name -ErrorAction SilentlyContinue }}
}}
foreach ($t in @($snap.tarefas)) {{
    if (-not $t.TaskName) {{ continue }}
    if (-not (Get-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction SilentlyContinue)) {{ $ausentes++; continue }}
    Enable-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction Stop | Out-Null
}}
$apKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
foreach ($i in @($snap.inicializacao)) {{
    if (-not $i.Name) {{ continue }}
    if ($i.Approved) {{ New-ItemProperty -LiteralPath $apKey -Name $i.Name -Value ([Convert]::FromBase64String($i.Approved)) -PropertyType Binary -Force | Out-Null }}
    else {{ Remove-ItemProperty -LiteralPath $apKey -Name $i.Name -ErrorAction SilentlyContinue }}
}}
foreach ($d in @($snap.drivers)) {{
    if (-not $d.Name) {{ continue }}
    Set-ItemProperty -LiteralPath "HKLM:\SYSTEM\CurrentControlSet\Services\$($d.Name)" -Name Start -Value ([int]$d.Start) -Type DWord
}}
foreach ($a in @($snap.amd)) {{
    $k = 'HKLM:\SOFTWARE\AMD\AMDInstallManager\AutoUpdate'
    if ($null -ne $a.DisableAutoUpdates) {{ Set-ItemProperty -LiteralPath $k -Name DisableAutoUpdates -Value ([int]$a.DisableAutoUpdates) -Type DWord }}
    else {{ Remove-ItemProperty -LiteralPath $k -Name DisableAutoUpdates -ErrorAction SilentlyContinue }}
}}
Write-Output $ausentes
exit 0
"#
        );
        let out = run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        let ausentes: usize = out.stdout.trim().parse().unwrap_or(0);
        if ausentes > 0 {
            return Ok(format!(
                "Itens de terceiros restaurados ({ausentes} nao existem mais no sistema e foram ignorados)."
            ));
        }
        Ok("Itens de terceiros restaurados.".into())
    }
}

const SSO_ACTIONCENTER_SUBKEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ShellServiceObjects\{F56F6FDD-AA9D-4618-A949-C1B91AF43B1A}";
const SSO_ACTIONCENTER_REG: &str =
    r"HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\ShellServiceObjects\{F56F6FDD-AA9D-4618-A949-C1B91AF43B1A}";

pub struct ActionCenterSsoTweak {
    meta: TweakMeta,
}

impl ActionCenterSsoTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.actioncenter_sso",
                name: "Explorer: Remover SSO de Segurança e Manutenção (ActionCenter)",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Exporta e remove o ShellServiceObject do ActionCenter (~1,8 MB no Explorer que só gera avisos de manutenção).",
                details: vec![format!("Chave: {SSO_ACTIONCENTER_REG}")],
            },
        }
    }
}

impl Tweak for ActionCenterSsoTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if key_exists(RegHive::Hklm, SSO_ACTIONCENTER_SUBKEY) {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Applied
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        if !key_exists(RegHive::Hklm, SSO_ACTIONCENTER_SUBKEY) {
            return Ok("Chave SSO ActionCenter já não está presente.".into());
        }
        let reg_file = backups.extra_file_path(self.meta.id, "reg");
        if let Some(parent) = reg_file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let reg_str = reg_file.to_string_lossy().to_string();
        if !reg_file.exists() {
            crate::sys::cmd::run_hidden_checked(
                "reg.exe",
                &["export", SSO_ACTIONCENTER_REG, &reg_str, "/y"],
                &[0],
            )?;
        }
        let json = serde_json::json!({ "reg_file": reg_str });
        let created = backups.save_if_absent(self.meta.id, json)?;

        if let Err(e) = crate::sys::cmd::run_hidden_checked(
            "reg.exe",
            &["delete", SSO_ACTIONCENTER_REG, "/f"],
            &[0],
        ) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("SSO ActionCenter removido do Explorer.".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup do SSO ActionCenter encontrado.".into());
        };
        let reg_str = rec.data["reg_file"]
            .as_str()
            .ok_or("Backup do SSO ActionCenter sem caminho .reg.")?;
        crate::sys::cmd::run_hidden_checked("reg.exe", &["import", reg_str], &[0])?;
        let p = std::path::Path::new(reg_str);
        if p.exists() {
            let _ = std::fs::remove_file(p);
        }
        backups.remove(self.meta.id)?;
        Ok("SSO ActionCenter restaurado via .reg.".into())
    }
}

const OPTIONAL_FEATURES: &[&str] = &[
    "Recall",
    "WorkFolders-Client",
    "SmbDirect",
    "Printing-PrintToPDFServices-Features",
    "Printing-XPSServices-Features",
    "Printing-Foundation-InternetPrinting-Client",
    "Printing-Foundation-Features",
    "SMB1Protocol",
    "MicrosoftWindowsPowerShellV2Root",
    "MSRDC-Infrastructure",
    "WCF-TCP-PortSharing45",
    "WCF-Services45",
    "Microsoft-RemoteDesktopConnection",
    "Microsoft-Windows-Camera-CCX-Deployment",
    "SearchEngine-Client-Package",
];

pub struct OptionalFeaturesTweak {
    meta: TweakMeta,
}

impl OptionalFeaturesTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.optional_features_off",
                name: "Recursos Opcionais do Windows (Recall, XPS/PDF Print, WorkFolders, SMB1, WCF, SearchEngine)",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Medium,
                requires_reboot: true,
                requires_admin: true,
                description: "Desativa recursos opcionais do Windows sem utilidade para jogos (XPS, Fax, WorkFolders, PowerShell v2, etc.), salvando os que estavam ativos para reabilitação.",
                details: OPTIONAL_FEATURES
                    .iter()
                    .map(|f| format!("OptionalFeature: {f}"))
                    .collect(),
            },
        }
    }

    fn ps_list() -> String {
        OPTIONAL_FEATURES
            .iter()
            .map(|f| format!("'{f}'"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl Tweak for OptionalFeaturesTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        let list = Self::ps_list();
        let script = format!(
            r#"
$alvo = @({list})
$all = @(Get-WindowsOptionalFeature -Online -ErrorAction Stop | Where-Object {{ $alvo -contains $_.FeatureName }})
if (-not $all.Count) {{ Write-Output 'NONE'; exit 0 }}
$off = @($all | Where-Object {{ "$($_.State)" -notmatch 'Enabled' }}).Count
Write-Output "$off/$($all.Count)"
"#
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NONE" {
                    TweakStatus::NotApplicable("Nenhum recurso alvo presente".into())
                } else if let Some((a, b)) = s.split_once('/') {
                    let off: usize = a.parse().unwrap_or(0);
                    let total: usize = b.parse().unwrap_or(0);
                    if off == total {
                        TweakStatus::Applied
                    } else if off == 0 {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{off}/{total} desativados"))
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let list = Self::ps_list();
        let query = format!(
            r#"
$alvo = @({list})
$on = @(Get-WindowsOptionalFeature -Online -ErrorAction Stop | Where-Object {{ $alvo -contains $_.FeatureName -and "$($_.State)" -match 'Enabled' }} | ForEach-Object {{ $_.FeatureName }})
if ($on.Count) {{ ConvertTo-Json -InputObject @($on) -Compress }} else {{ '[]' }}
"#
        );
        let out = run_powershell_checked(&query)?;
        let enabled: Vec<String> =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if enabled.is_empty() {
            return Ok("Todos os recursos opcionais alvo já estão desativados.".into());
        }
        let json = serde_json::to_value(&enabled).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        let escaped = serde_json::to_string(&enabled)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply = format!(
            r#"
$feats = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
foreach ($f in $feats) {{
    Disable-WindowsOptionalFeature -Online -FeatureName $f -NoRestart -ErrorAction Stop | Out-Null
}}
"#
        );
        match run_powershell_checked(&apply) {
            Ok(_) => Ok(format!("{} recurso(s) opcional(is) desativado(s).", enabled.len())),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de recursos opcionais encontrado.".into());
        };
        let names: Vec<String> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        let escaped = serde_json::to_string(&names)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$feats = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
foreach ($f in $feats) {{
    Enable-WindowsOptionalFeature -Online -FeatureName $f -NoRestart -ErrorAction Stop | Out-Null
}}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok(format!("{} recurso(s) opcional(is) reativado(s).", names.len()))
    }
}

pub struct UsbDevicePowerMgmtTweak {
    meta: TweakMeta,
}

impl UsbDevicePowerMgmtTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.usb_device_pm_off",
                name: "USB: Desativar EnhancedPowerManagementEnabled nos dispositivos",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Desativa EnhancedPowerManagementEnabled=0 em Enum\\USB\\*\\*\\Device Parameters onde presente, evitando micro-atrasos ao acordar mouses 1000 Hz+ e headsets USB.",
                details: vec![
                    r"Escaneia HKLM\SYSTEM\CurrentControlSet\Enum\USB\*\*\Device Parameters".into(),
                    "Define EnhancedPowerManagementEnabled = 0 onde a chave já existe".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut out = Vec::new();
        for dev in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\USB") {
            let dev_path = format!(r"SYSTEM\CurrentControlSet\Enum\USB\{dev}");
            for inst in list_subkeys(RegHive::Hklm, &dev_path) {
                let dp = format!(r"{dev_path}\{inst}\Device Parameters");
                if matches!(
                    read_value(RegHive::Hklm, &dp, "EnhancedPowerManagementEnabled"),
                    Ok(Some(RegValue::DWord(_)))
                ) {
                    out.push(dp);
                }
            }
        }
        out
    }
}

impl Tweak for UsbDevicePowerMgmtTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhum dispositivo USB com EnhancedPowerManagementEnabled".into());
        }
        let off = targets
            .iter()
            .filter(|sk| matches!(read_value(RegHive::Hklm, sk, "EnhancedPowerManagementEnabled"), Ok(Some(RegValue::DWord(0)))))
            .count();
        if off == targets.len() {
            TweakStatus::Applied
        } else if off == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{off}/{} dispositivos", targets.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhum dispositivo USB alvo encontrado.".into());
        }
        let mut snap = Vec::new();
        for sk in &targets {
            let cur = read_value(RegHive::Hklm, sk, "EnhancedPowerManagementEnabled")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: sk.clone(),
                name: "EnhancedPowerManagementEnabled".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &targets {
            if let Err(e) = write_value_backup_restore(
                RegHive::Hklm,
                sk,
                "EnhancedPowerManagementEnabled",
                &RegValue::DWord(0),
            ) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!("{} dispositivo(s) USB ajustado(s).", targets.len()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup USB encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("{} dispositivo(s) USB restaurado(s).", snap.len()))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let targets = Self::scan_targets();
        for sk in &targets {
            write_value_backup_restore(
                RegHive::Hklm,
                sk,
                "EnhancedPowerManagementEnabled",
                &RegValue::DWord(1),
            )?;
        }
        Ok(format!("{} dispositivo(s) USB definidos para padrão (1).", targets.len()))
    }
}

const MSI_CLASSES: &[&str] = &[
    "{4d36e968-e325-11ce-bfc1-08002be10318}",
    "{4d36e972-e325-11ce-bfc1-08002be10318}",
];

pub struct GpuNicMsiModeTweak {
    meta: TweakMeta,
}

impl GpuNicMsiModeTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.msi_mode",
                name: "GPU e Rede: Ativar MSI Mode (Message Signaled Interrupts)",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Garante MSISupported=1 em dispositivos PCI de GPU e placa de rede (reduz latência DPC sem tocar em afinidade/prioridade fixa de IRQ).",
                details: vec![
                    r"Escaneia Enum\PCI\*\* para classes Display e Net".into(),
                    "Define MessageSignaledInterruptProperties\\MSISupported = 1".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut out = Vec::new();
        for vendor in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\PCI") {
            let v_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{vendor}");
            for device in list_subkeys(RegHive::Hklm, &v_path) {
                let dev_path = format!(r"{v_path}\{device}");
                let class_guid = match read_value(RegHive::Hklm, &dev_path, "ClassGUID") {
                    Ok(Some(RegValue::String(s))) => s.to_ascii_lowercase(),
                    _ => continue,
                };
                if !MSI_CLASSES.contains(&class_guid.as_str()) {
                    continue;
                }
                let msi_path = format!(
                    r"{dev_path}\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties"
                );
                if key_exists(RegHive::Hklm, &msi_path) {
                    out.push(msi_path);
                }
            }
        }
        out
    }
}

impl Tweak for GpuNicMsiModeTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhum dispositivo GPU/Rede com chave MSI".into());
        }
        let ok = targets
            .iter()
            .filter(|sk| matches!(read_value(RegHive::Hklm, sk, "MSISupported"), Ok(Some(RegValue::DWord(1)))))
            .count();
        if ok == targets.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} dispositivos", targets.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhum dispositivo GPU/Rede compatível encontrado.".into());
        }
        let mut snap = Vec::new();
        for sk in &targets {
            let cur = read_value(RegHive::Hklm, sk, "MSISupported")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: sk.clone(),
                name: "MSISupported".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &targets {
            if let Err(e) =
                write_value_backup_restore(RegHive::Hklm, sk, "MSISupported", &RegValue::DWord(1))
            {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!("MSI Mode garantido em {} dispositivo(s) GPU/Rede.", targets.len()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de MSI Mode encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value_backup_restore(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("MSI Mode restaurado em {} dispositivo(s).", snap.len()))
    }
}

pub struct NvidiaTelemetryTweak {
    meta: TweakMeta,
}

impl NvidiaTelemetryTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.nvidia_telemetry_off",
                name: "GPU NVIDIA: Desativar telemetria do driver (preserva NVIDIA App e FPS)",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa NvTelemetryContainer (se presente), tarefas NvTmRep_*/NvTmMon_*/NvProfileUpdater* e OptInOrOutPreference=0. Mantém NVDisplay.ContainerLocalSystem e NvBackend intactos.",
                details: vec![
                    "Serviço NvTelemetryContainer -> Disabled (se instalado)".into(),
                    "Tarefas agendadas \\NvTmRep_*, \\NvTmMon_*, \\NvProfileUpdater* -> Disabled".into(),
                    r"HKLM\SOFTWARE\NVIDIA Corporation\NvControlPanel2\Client\OptInOrOutPreference = 0".into(),
                ],
            },
        }
    }
}

impl Tweak for NvidiaTelemetryTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let script = r#"
$hasNv = Test-Path 'HKLM:\SOFTWARE\NVIDIA Corporation'
$svc = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Services\NvTelemetryContainer' -Name Start -ErrorAction SilentlyContinue
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object { $_.TaskName -like 'NvTmRep_*' -or $_.TaskName -like 'NvTmMon_*' -or $_.TaskName -like 'NvProfileUpdater*' })
if (-not $hasNv -and -not $svc -and -not $tasks.Count) { Write-Output 'NA'; exit 0 }
$pend = 0; $total = 0
if ($svc) { $total++; if ($svc.Start -ne 4) { $pend++ } }
foreach ($t in $tasks) { $total++; if ($t.State -ne 'Disabled') { $pend++ } }
if ($hasNv) {
    $total++
    $opt = (Get-ItemProperty 'HKLM:\SOFTWARE\NVIDIA Corporation\NvControlPanel2\Client' -Name OptInOrOutPreference -ErrorAction SilentlyContinue).OptInOrOutPreference
    if ($opt -ne 0) { $pend++ }
}
Write-Output "$pend/$total"
"#;
        match run_powershell_checked(script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NA" {
                    TweakStatus::NotApplicable("Driver/telemetria NVIDIA não encontrados".into())
                } else if let Some((p, t)) = s.split_once('/') {
                    let pend: usize = p.parse().unwrap_or(0);
                    let total: usize = t.parse().unwrap_or(0);
                    if total == 0 {
                        TweakStatus::NotApplicable("Sem itens de telemetria NVIDIA".into())
                    } else if pend == 0 {
                        TweakStatus::Applied
                    } else if pend == total {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{}/{} ajustados", total - pend, total))
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query_script = r#"
$svcKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\NvTelemetryContainer'
$svcStart = if (Test-Path $svcKey) { (Get-ItemProperty $svcKey -Name Start -ErrorAction SilentlyContinue).Start } else { $null }
$tasks = @(Get-ScheduledTask -ErrorAction SilentlyContinue | Where-Object { ($_.TaskName -like 'NvTmRep_*' -or $_.TaskName -like 'NvTmMon_*' -or $_.TaskName -like 'NvProfileUpdater*') -and $_.State -ne 'Disabled' })
$regKey = 'HKLM:\SOFTWARE\NVIDIA Corporation\NvControlPanel2\Client'
$hasNv = Test-Path 'HKLM:\SOFTWARE\NVIDIA Corporation'
$optBefore = if (Test-Path $regKey) { (Get-ItemProperty $regKey -Name OptInOrOutPreference -ErrorAction SilentlyContinue).OptInOrOutPreference } else { $null }

$snap = [ordered]@{
    svc_start = $svcStart
    tasks = @($tasks | ForEach-Object { [pscustomobject]@{ TaskPath=$_.TaskPath; TaskName=$_.TaskName } })
    has_nv = $hasNv
    opt_before = $optBefore
}
$snap | ConvertTo-Json -Depth 3 -Compress
"#;
        let out = run_powershell_checked(query_script)?;
        let val: serde_json::Value =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, val.clone())?;

        let escaped = serde_json::to_string(&val)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$snap = ConvertFrom-Json '{escaped}'
$svcKey = 'HKLM:\SYSTEM\CurrentControlSet\Services\NvTelemetryContainer'
if ($null -ne $snap.svc_start) {{
    Set-Service -Name NvTelemetryContainer -StartupType Disabled -ErrorAction SilentlyContinue
    Stop-Service -Name NvTelemetryContainer -Force -ErrorAction SilentlyContinue
    Set-ItemProperty -LiteralPath $svcKey -Name Start -Value 4 -Type DWord -ErrorAction Stop
}}
foreach ($t in @($snap.tasks)) {{
    if (-not $t.TaskName) {{ continue }}
    try {{ Disable-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction Stop | Out-Null }} catch {{}}
}}
$regKey = 'HKLM:\SOFTWARE\NVIDIA Corporation\NvControlPanel2\Client'
if ($snap.has_nv) {{
    if (-not (Test-Path -LiteralPath $regKey)) {{ New-Item -Path $regKey -Force | Out-Null }}
    New-ItemProperty -LiteralPath $regKey -Name OptInOrOutPreference -Value 0 -PropertyType DWord -Force | Out-Null
}}
"#
        );
        if let Err(e) = run_powershell_checked(&apply_script) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("Telemetria NVIDIA desativada.".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de telemetria NVIDIA encontrado.".into());
        };
        let escaped = serde_json::to_string(&rec.data)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$snap = ConvertFrom-Json '{escaped}'
if ($null -ne $snap.svc_start) {{
    Set-ItemProperty -LiteralPath 'HKLM:\SYSTEM\CurrentControlSet\Services\NvTelemetryContainer' -Name Start -Value ([int]$snap.svc_start) -Type DWord -ErrorAction SilentlyContinue
}}
foreach ($t in @($snap.tasks)) {{
    if (-not $t.TaskName) {{ continue }}
    Enable-ScheduledTask -TaskPath $t.TaskPath -TaskName $t.TaskName -ErrorAction SilentlyContinue | Out-Null
}}
$regKey = 'HKLM:\SOFTWARE\NVIDIA Corporation\NvControlPanel2\Client'
if ($snap.has_nv -and (Test-Path -LiteralPath $regKey)) {{
    if ($null -ne $snap.opt_before) {{
        New-ItemProperty -LiteralPath $regKey -Name OptInOrOutPreference -Value ([int]$snap.opt_before) -PropertyType DWord -Force | Out-Null
    }} else {{
        Remove-ItemProperty -LiteralPath $regKey -Name OptInOrOutPreference -ErrorAction SilentlyContinue
    }}
}}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok("Telemetria NVIDIA restaurada.".into())
    }
}

pub struct NvidiaDynamicPstateTweak {
    meta: TweakMeta,
}

impl NvidiaDynamicPstateTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.nvidia_p0_state",
                name: "GPU NVIDIA: Travar P0 State (DisableDynamicPstate=1)",
                category: Category::GpuLatency,
                risk: RiskLevel::Medium,
                requires_reboot: true,
                requires_admin: true,
                description: "Impede que a GPU NVIDIA reduza clocks dinamicamente durante jogos leves/CPU-bound (reduz stutters de rampa de clock, mas aumenta consumo e temperatura em idle).",
                details: vec![
                    format!(r"HKLM\{GPU_CLASS_KEY}\00xx\DisableDynamicPstate = 1 (VEN_10DE)"),
                ],
            },
        }
    }

    fn nvidia_keys() -> Vec<String> {
        let mut res = Vec::new();
        for sub in list_subkeys(RegHive::Hklm, GPU_CLASS_KEY) {
            if sub.len() != 4 || !sub.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dev_key = format!(r"{GPU_CLASS_KEY}\{sub}");
            if let Ok(Some(RegValue::String(id))) =
                read_value(RegHive::Hklm, &dev_key, "MatchingDeviceId")
            {
                if id.to_ascii_uppercase().contains("VEN_10DE") {
                    res.push(dev_key);
                }
            }
        }
        res
    }
}

impl Tweak for NvidiaDynamicPstateTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let keys = Self::nvidia_keys();
        if keys.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma GPU NVIDIA (VEN_10DE) detectada".into());
        }
        let ok = keys
            .iter()
            .filter(|k| matches!(read_value(RegHive::Hklm, k, "DisableDynamicPstate"), Ok(Some(RegValue::DWord(1)))))
            .count();
        if ok == keys.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} GPUs NVIDIA", keys.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let keys = Self::nvidia_keys();
        if keys.is_empty() {
            return Err("Nenhuma GPU NVIDIA instalada neste PC.".into());
        }
        let mut snap = Vec::new();
        for k in &keys {
            let cur = read_value(RegHive::Hklm, k, "DisableDynamicPstate")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: k.clone(),
                name: "DisableDynamicPstate".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: false,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for k in &keys {
            if let Err(e) = write_value(
                RegHive::Hklm,
                k,
                "DisableDynamicPstate",
                &RegValue::DWord(1),
            ) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!(
            "DisableDynamicPstate=1 aplicado em {} GPU(s) NVIDIA (reinicie para valer).",
            keys.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de DisableDynamicPstate encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("DisableDynamicPstate restaurado ao padrão.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        for k in Self::nvidia_keys() {
            delete_value(RegHive::Hklm, &k, "DisableDynamicPstate")?;
        }
        Ok("DisableDynamicPstate removido (padrão do driver NVIDIA).".into())
    }
}

const TCPIP_IFACES_KEY: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces";

pub struct TcpNagleTweak {
    meta: TweakMeta,
}

impl TcpNagleTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "net.tcp_nagle_off",
                name: "Rede: Desativar algoritmo de Nagle (TcpAckFrequency=1, TCPNoDelay=1, TcpDelAckTicks=0)",
                category: Category::Network,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Envia pacotes TCP pequenos imediatamente sem aguardar agrupamento/ACK atrasado nas interfaces ativas (útil para MMOs/jogos TCP; jogos em UDP não são afetados).",
                details: vec![
                    format!(r"HKLM\{TCPIP_IFACES_KEY}\{{GUID}}\TcpAckFrequency = 1"),
                    format!(r"HKLM\{TCPIP_IFACES_KEY}\{{GUID}}\TCPNoDelay = 1"),
                    format!(r"HKLM\{TCPIP_IFACES_KEY}\{{GUID}}\TcpDelAckTicks = 0"),
                ],
            },
        }
    }

    fn has_valid_ip(subkey: &str) -> bool {
        for value_name in [
            "DhcpIPAddress",
            "IPAddress",
            "DhcpServer",
            "NameServer",
            "DhcpNameServer",
            "DhcpDefaultGateway",
            "DefaultGateway",
        ] {
            match read_value(RegHive::Hklm, subkey, value_name) {
                Ok(Some(RegValue::String(address)))
                    if !address.trim().is_empty()
                        && address.trim() != "0.0.0.0"
                        && address.trim() != "255.255.255.255" =>
                {
                    return true;
                }
                Ok(Some(RegValue::MultiString(addresses)))
                    if addresses.iter().any(|address| {
                        !address.trim().is_empty()
                            && address.trim() != "0.0.0.0"
                            && address.trim() != "255.255.255.255"
                    }) =>
                {
                    return true;
                }
                _ => {}
            }
        }
        // Windows 11 24H2/25H2 DHCP client often omits DhcpIPAddress in the registry and stores
        // lease metadata in LeaseObtainedTime + DhcpInterfaceOptions on connected interfaces.
        if let Ok(Some(RegValue::DWord(lease_timestamp))) =
            read_value(RegHive::Hklm, subkey, "LeaseObtainedTime")
        {
            if lease_timestamp > 0 {
                return true;
            }
        }
        if let Ok(Some(RegValue::Binary(options_bytes))) =
            read_value(RegHive::Hklm, subkey, "DhcpInterfaceOptions")
        {
            if !options_bytes.is_empty() {
                return true;
            }
        }
        false
    }

    fn active_interfaces() -> Vec<String> {
        list_subkeys(RegHive::Hklm, TCPIP_IFACES_KEY)
            .into_iter()
            .map(|guid| format!(r"{TCPIP_IFACES_KEY}\{guid}"))
            .filter(|sk| Self::has_valid_ip(sk))
            .collect()
    }
}

impl Tweak for TcpNagleTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let ifaces = Self::active_interfaces();
        if ifaces.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma interface TCP/IP ativa encontrada".into());
        }
        let total = ifaces.len() * 3;
        let mut ok = 0usize;
        for sk in &ifaces {
            for val in ["TcpAckFrequency", "TCPNoDelay"] {
                if matches!(read_value(RegHive::Hklm, sk, val), Ok(Some(RegValue::DWord(1)))) {
                    ok += 1;
                }
            }
            if matches!(read_value(RegHive::Hklm, sk, "TcpDelAckTicks"), Ok(Some(RegValue::DWord(0)))) {
                ok += 1;
            }
        }
        if ok == total {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{total} valores"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let ifaces = Self::active_interfaces();
        if ifaces.is_empty() {
            return Ok("Nenhuma interface TCP/IP ativa encontrada.".into());
        }
        let mut snap = Vec::new();
        for sk in &ifaces {
            for val_name in ["TcpAckFrequency", "TCPNoDelay", "TcpDelAckTicks"] {
                let cur = read_value(RegHive::Hklm, sk, val_name)?;
                snap.push(RegSnapshotEntry {
                    hive: RegHive::Hklm,
                    subkey: sk.clone(),
                    name: val_name.into(),
                    existed: cur.is_some(),
                    value: cur,
                    use_backup_restore: false,
                });
            }
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &ifaces {
            for (val_name, target_dw) in [
                ("TcpAckFrequency", 1),
                ("TCPNoDelay", 1),
                ("TcpDelAckTicks", 0),
            ] {
                if let Err(e) =
                    write_value(RegHive::Hklm, sk, val_name, &RegValue::DWord(target_dw))
                {
                    return Err(RegistryTweak::rollback_snapshot_on_error(
                        self.meta.id,
                        created,
                        &rollback_data,
                        backups,
                        e,
                    ));
                }
            }
        }
        Ok(format!(
            "Nagle desativado em {} interface(s) TCP/IP ativa(s).",
            ifaces.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de Nagle/TCP encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("Configurações TCP/Nagle restauradas.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        for sk in Self::active_interfaces() {
            delete_value(RegHive::Hklm, &sk, "TcpAckFrequency")?;
            delete_value(RegHive::Hklm, &sk, "TCPNoDelay")?;
            delete_value(RegHive::Hklm, &sk, "TcpDelAckTicks")?;
        }
        Ok("TcpAckFrequency, TCPNoDelay e TcpDelAckTicks removidos (padrão do Windows).".into())
    }
}

const CONSUMER_APPX_LIST: &[&str] = &[
    "Microsoft.Copilot",
    "MicrosoftWindows.Client.WebExperience",
    "Clipchamp.Clipchamp",
    "Microsoft.BingNews",
    "Microsoft.BingWeather",
    "Microsoft.BingSearch",
    "Microsoft.OutlookForWindows",
    "MSTeams",
    "Microsoft.YourPhone",
    "Microsoft.WindowsFeedbackHub",
    "Microsoft.GetHelp",
    "Microsoft.Getstarted",
    "Microsoft.MicrosoftSolitaireCollection",
    "Microsoft.PowerAutomateDesktop",
    "MicrosoftCorporationII.QuickAssist",
    "Microsoft.Windows.DevHome",
    "Microsoft.MicrosoftOfficeHub",
    "Microsoft.Todos",
    "Microsoft.People",
    "Microsoft.549981C3F5F10",
    "Microsoft.WindowsMaps",
    "MicrosoftWindows.CrossDevice",
    "Microsoft.WidgetsPlatformRuntime",
    "Microsoft.XboxSpeechToTextOverlay",
    "MicrosoftCorporationII.MicrosoftFamily",
    "Microsoft.BingFinance",
    "Microsoft.BingSports",
    "Microsoft.Windows.Ai.Copilot.Provider",
];

#[derive(Debug, Serialize, Deserialize)]
struct ConsumerAppxEntry {
    name: String,
    full: String,
    local: String,
}

pub struct ConsumerAppxTweak {
    meta: TweakMeta,
}

impl ConsumerAppxTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.consumer_appx",
                name: "Remover apps bloatware de consumo (Win11 24H2/25H2/26H1 Home/Pro)",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Remove Copilot/Copilot Provider, Widgets (WebExperience), Clipchamp, Bing News/Weather/Search/Finance/Sports, Outlook Novo, Teams, Phone Link, Family Safety, GetHelp, Solitaire, QuickAssist, DevHome e afins. Preserva Microsoft Store, Xbox/GamingServices, Captura de Tela, Calculadora, Paint, Fotos, Bloco de Notas e Terminal. Reversível (ou reinstalável pela Store).",
                details: CONSUMER_APPX_LIST
                    .iter()
                    .map(|n| format!("AppX consumo: {n}"))
                    .collect(),
            },
        }
    }

    fn ps_names() -> String {
        CONSUMER_APPX_LIST
            .iter()
            .map(|n| format!("'{n}'"))
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl Tweak for ConsumerAppxTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let names = Self::ps_names();
        let all_users = crate::sys::elevation::is_elevated();
        let script = if all_users {
            format!(
                r#"
$nomes = @({names})
$inst = 0
foreach ($n in $nomes) {{
    if (Get-AppxPackage -AllUsers -Name $n -ErrorAction SilentlyContinue) {{ $inst++ }}
}}
Write-Output $inst
"#
            )
        } else {
            format!(
                r#"
$nomes = @({names})
$inst = 0
foreach ($n in $nomes) {{
    if (Get-AppxPackage -Name $n -ErrorAction SilentlyContinue) {{ $inst++ }}
}}
Write-Output $inst
"#
            )
        };
        match run_powershell_checked(&script) {
            Ok(out) => {
                let remaining: usize = out.stdout.trim().parse().unwrap_or(0);
                if remaining == 0 {
                    TweakStatus::Applied
                } else {
                    TweakStatus::Partial(format!("{remaining} app(s) instalado(s)"))
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let names = Self::ps_names();
        let query = format!(
            r#"
$alvo = @(foreach ($n in @({names})) {{ Get-AppxPackage -AllUsers -Name $n -ErrorAction SilentlyContinue }})
$rows = foreach ($p in $alvo) {{
    [pscustomobject]@{{ name=$p.Name; full=$p.PackageFullName; local=$p.InstallLocation }}
}}
if ($rows) {{ ConvertTo-Json -InputObject @($rows) -Compress }} else {{ '[]' }}
"#
        );
        let out = run_powershell_checked(&query)?;
        let rows: Vec<ConsumerAppxEntry> =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok(format!("Nenhum dos {} apps bloatware de consumo está instalado.", CONSUMER_APPX_LIST.len()));
        }
        let json = serde_json::to_value(&rows).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry["full"].as_str().unwrap_or("").to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
$ok = 0
foreach ($p in $rows) {{
    try {{
        Remove-AppxPackage -Package $p.full -AllUsers -ErrorAction SilentlyContinue
        Get-AppxProvisionedPackage -Online -ErrorAction SilentlyContinue |
            Where-Object {{ $_.DisplayName -eq $p.name }} |
            ForEach-Object {{ Remove-AppxProvisionedPackage -Online -PackageName $_.PackageName -ErrorAction SilentlyContinue | Out-Null }}
        $ok++
    }} catch {{}}
}}
Write-Output $ok
"#
        );
        match run_powershell_checked(&apply_script) {
            Ok(r) => Ok(format!("{} app(s) de consumo removido(s).", r.stdout.trim())),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de apps de consumo encontrado.".into());
        };
        let rows: Vec<ConsumerAppxEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
$ok = 0
foreach ($a in $rows) {{
    if (-not $a.local) {{ continue }}
    $manifest = Join-Path $a.local 'AppxManifest.xml'
    if (Test-Path -LiteralPath $manifest) {{
        try {{
            Add-AppxPackage -Register $manifest -DisableDevelopmentMode -ErrorAction SilentlyContinue
            $ok++
        }} catch {{}}
    }}
}}
Write-Output $ok
"#
        );
        let out = run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok(format!(
            "{} app(s) re-registrado(s) (demais podem ser baixados na Microsoft Store se desejar).",
            out.stdout.trim()
        ))
    }
}

pub struct UsbHubPowerMgmtTweak {
    meta: TweakMeta,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct WmiPowerEnableEntry {
    instance_name: String,
    enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct UsbHubPowerBackup {
    #[serde(default)]
    registry_entries: Vec<RegSnapshotEntry>,
    #[serde(default)]
    wmi_entries: Vec<WmiPowerEnableEntry>,
}

fn parse_usb_hub_power_backup(value: serde_json::Value) -> Result<UsbHubPowerBackup, String> {
    if value.is_array() {
        let registry_entries: Vec<RegSnapshotEntry> =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        return Ok(UsbHubPowerBackup {
            registry_entries,
            wmi_entries: Vec::new(),
        });
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn query_usb_wmi_power_entries() -> Result<Vec<WmiPowerEnableEntry>, String> {
    let script = r#"
$items = @(Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction Stop | Where-Object { $_.InstanceName -like 'USB\*' })
$rows = foreach ($item in $items) {
    if (-not [string]::IsNullOrWhiteSpace($item.InstanceName)) {
        [pscustomobject]@{
            instance_name = [string]$item.InstanceName
            enabled       = [bool]$item.Enable
        }
    }
}
if ($rows) { ConvertTo-Json -InputObject @($rows) -Depth 3 -Compress } else { '[]' }
"#;
    let output = run_powershell_checked(script)?;
    serde_json::from_str(output.stdout.trim()).map_err(|error| error.to_string())
}

fn apply_wmi_power_enable_targets(targets: &[WmiPowerEnableEntry]) -> Result<(usize, usize), String> {
    if targets.is_empty() {
        return Ok((0, 0));
    }
    let escaped_json = serde_json::to_string(targets)
        .map_err(|error| error.to_string())?
        .replace('\'', "''");
    let script = format!(
        r#"
$targets = @((ConvertFrom-Json '{escaped_json}') | ForEach-Object {{ $_ }})
$allItems = @(Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction Stop)
$changed = 0
$failed = 0
foreach ($target in $targets) {{
    $match = $allItems | Where-Object {{ $_.InstanceName -ieq $target.instance_name }} | Select-Object -First 1
    if ($null -eq $match) {{ continue }}
    if ([bool]$match.Enable -eq [bool]$target.enabled) {{ continue }}
    try {{
        $match | Set-CimInstance -Property @{{ Enable = [bool]$target.enabled }} -ErrorAction Stop
        $changed++
    }} catch {{
        $failed++
    }}
}}
Write-Output "$changed/$failed"
"#
    );
    let output = run_powershell_checked(&script)?;
    let trimmed = output.stdout.trim();
    if let Some((changed_text, failed_text)) = trimmed.split_once('/') {
        let changed = changed_text.parse::<usize>().unwrap_or(0);
        let failed = failed_text.parse::<usize>().unwrap_or(0);
        Ok((changed, failed))
    } else {
        Ok((0, 0))
    }
}

impl UsbHubPowerMgmtTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.usb_hub_pm_off",
                name: "USB: Desativar economia de energia nos Hubs e dispositivos (WDF + WMI)",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Define IdleInWorkingState=0 em todos os Hubs Raiz e Hubs/dispositivos USB nao-raiz (Enum\\USB\\*\\*\\Device Parameters\\WDF) e desativa MSPower_DeviceEnable no WMI (equivalente a desmarcar 'O computador pode desligar o dispositivo para economizar energia' no Gerenciador de Dispositivos), evitando micro-stutters em mouses 1000–8000 Hz, teclados e DACs USB.",
                details: vec![
                    r"Escaneia HKLM\SYSTEM\CurrentControlSet\Enum\USB\*\*\Device Parameters\WDF (IdleInWorkingState = 0)".into(),
                    r"WMI root\wmi MSPower_DeviceEnable -> Enable = False em dispositivos USB\*".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut targets = Vec::new();
        for device_id in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\USB") {
            let device_base = format!(r"SYSTEM\CurrentControlSet\Enum\USB\{device_id}");
            for instance_id in list_subkeys(RegHive::Hklm, &device_base) {
                let wdf_subkey = format!(r"{device_base}\{instance_id}\Device Parameters\WDF");
                if matches!(
                    read_value(RegHive::Hklm, &wdf_subkey, "IdleInWorkingState"),
                    Ok(Some(RegValue::DWord(_)))
                ) {
                    targets.push(wdf_subkey);
                }
            }
        }
        targets
    }
}

impl Tweak for UsbHubPowerMgmtTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let wdf_targets = Self::scan_targets();
        let wdf_total = wdf_targets.len();
        let wdf_disabled = wdf_targets
            .iter()
            .filter(|subkey| {
                matches!(
                    read_value(RegHive::Hklm, subkey, "IdleInWorkingState"),
                    Ok(Some(RegValue::DWord(0)))
                )
            })
            .count();

        let wmi_entries = if crate::sys::elevation::is_elevated() {
            query_usb_wmi_power_entries().ok()
        } else {
            None
        };

        match wmi_entries {
            Some(entries) => {
                let wmi_total = entries.len();
                let wmi_disabled = entries.iter().filter(|entry| !entry.enabled).count();
                let combined_total = wdf_total + wmi_total;
                let combined_disabled = wdf_disabled + wmi_disabled;
                if combined_total == 0 {
                    TweakStatus::NotApplicable(
                        "Nenhum Hub ou dispositivo USB com gerenciamento de energia encontrado"
                            .into(),
                    )
                } else if combined_disabled == combined_total {
                    TweakStatus::Applied
                } else if combined_disabled == 0 {
                    TweakStatus::NotApplied
                } else {
                    TweakStatus::Partial(format!(
                        "WDF {wdf_disabled}/{wdf_total}, WMI {wmi_disabled}/{wmi_total}"
                    ))
                }
            }
            None => {
                if wdf_total == 0 {
                    TweakStatus::NotApplicable(
                        "Nenhum Hub USB com IdleInWorkingState encontrado".into(),
                    )
                } else if wdf_disabled == wdf_total {
                    TweakStatus::Applied
                } else if wdf_disabled == 0 {
                    TweakStatus::NotApplied
                } else {
                    TweakStatus::Partial(format!("{wdf_disabled}/{wdf_total} hubs WDF"))
                }
            }
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let wdf_targets = Self::scan_targets();
        let wmi_entries = query_usb_wmi_power_entries().unwrap_or_default();
        if wdf_targets.is_empty() && wmi_entries.is_empty() {
            return Ok("Nenhum Hub ou dispositivo USB alvo encontrado.".into());
        }

        let mut registry_snapshot = Vec::new();
        for subkey in &wdf_targets {
            let current_value = read_value(RegHive::Hklm, subkey, "IdleInWorkingState")?;
            registry_snapshot.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: subkey.clone(),
                name: "IdleInWorkingState".into(),
                existed: current_value.is_some(),
                value: current_value,
                use_backup_restore: true,
            });
        }

        backups.migrate_array_to_section(self.meta.id, "registry_entries")?;
        let incoming_backup = UsbHubPowerBackup {
            registry_entries: registry_snapshot.clone(),
            wmi_entries: wmi_entries.clone(),
        };
        let backup_json = serde_json::to_value(&incoming_backup).map_err(|error| error.to_string())?;
        let (created_backup, _) =
            backups.save_or_merge_lists(self.meta.id, backup_json, |section, item| {
                if section == "registry_entries" {
                    format!(
                        "{}|{}",
                        item["subkey"].as_str().unwrap_or("").to_ascii_lowercase(),
                        item["name"].as_str().unwrap_or("").to_ascii_lowercase()
                    )
                } else {
                    item["instance_name"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                }
            })?;

        for subkey in &wdf_targets {
            if let Err(write_error) = write_value_backup_restore(
                RegHive::Hklm,
                subkey,
                "IdleInWorkingState",
                &RegValue::DWord(0),
            ) {
                for entry in &registry_snapshot {
                    if entry.existed {
                        if let Some(original_value) = &entry.value {
                            let _ = write_value_backup_restore(
                                entry.hive,
                                &entry.subkey,
                                &entry.name,
                                original_value,
                            );
                        }
                    }
                }
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(write_error);
            }
        }

        let disable_wmi_targets: Vec<WmiPowerEnableEntry> = wmi_entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| WmiPowerEnableEntry {
                instance_name: entry.instance_name.clone(),
                enabled: false,
            })
            .collect();
        let (wmi_changed, wmi_failed) = apply_wmi_power_enable_targets(&disable_wmi_targets)?;

        if wmi_failed > 0 {
            Ok(format!(
                "Economia de energia USB ajustada: {} chave(s) WDF e {} dispositivo(s) WMI desativados ({} recusado(s) pelo driver).",
                wdf_targets.len(),
                wmi_changed,
                wmi_failed
            ))
        } else {
            Ok(format!(
                "Economia de energia USB desativada: {} chave(s) WDF e {} dispositivo(s) WMI.",
                wdf_targets.len(),
                wmi_changed
            ))
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(record) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de Hubs USB encontrado.".into());
        };
        let backup = parse_usb_hub_power_backup(record.data)?;
        for entry in &backup.registry_entries {
            if entry.existed {
                if let Some(original_value) = &entry.value {
                    write_value_backup_restore(
                        entry.hive,
                        &entry.subkey,
                        &entry.name,
                        original_value,
                    )?;
                }
            }
        }
        if !backup.wmi_entries.is_empty() {
            let _ = apply_wmi_power_enable_targets(&backup.wmi_entries)?;
        }
        backups.remove(self.meta.id)?;
        Ok(format!(
            "{} chave(s) WDF e {} dispositivo(s) WMI USB restaurados.",
            backup.registry_entries.len(),
            backup.wmi_entries.len()
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let wdf_targets = Self::scan_targets();
        for subkey in &wdf_targets {
            write_value_backup_restore(
                RegHive::Hklm,
                subkey,
                "IdleInWorkingState",
                &RegValue::DWord(1),
            )?;
        }
        let wmi_entries = query_usb_wmi_power_entries().unwrap_or_default();
        let enable_wmi_targets: Vec<WmiPowerEnableEntry> = wmi_entries
            .into_iter()
            .map(|entry| WmiPowerEnableEntry {
                instance_name: entry.instance_name,
                enabled: true,
            })
            .collect();
        let (wmi_restored, _) = apply_wmi_power_enable_targets(&enable_wmi_targets)?;
        Ok(format!(
            "{} chave(s) WDF e {} dispositivo(s) WMI USB definidos para padrao.",
            wdf_targets.len(),
            wmi_restored
        ))
    }
}

const USB_AUDIO_MSI_CLASSES: &[&str] = &[
    "{4d36e96c-e325-11ce-bfc1-08002be10318}",
    "{36fc9e60-c465-11cf-8056-444553540000}",
];

pub struct UsbAudioMsiModeTweak {
    meta: TweakMeta,
}

impl UsbAudioMsiModeTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.msi_mode_usb_audio",
                name: "USB e Áudio: Ativar MSI Mode em controladores xHCI e HD Audio",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Ativa MSISupported=1 em controladores USB xHCI e dispositivos de áudio PCI que já expõem suporte MSI, reduzindo latência DPC e conflitos de IRQ compartilhada (sem fixar afinidade de IRQ).",
                details: vec![
                    r"Escaneia Enum\PCI\*\* para classes MEDIA (Áudio) e USB (xHCI)".into(),
                    "Define MessageSignaledInterruptProperties\\MSISupported = 1".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut out = Vec::new();
        for vendor in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\PCI") {
            let v_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{vendor}");
            for device in list_subkeys(RegHive::Hklm, &v_path) {
                let dev_path = format!(r"{v_path}\{device}");
                let class_guid = match read_value(RegHive::Hklm, &dev_path, "ClassGUID") {
                    Ok(Some(RegValue::String(s))) => s.to_ascii_lowercase(),
                    _ => String::new(),
                };
                let is_hdaudbus = matches!(
                    read_value(RegHive::Hklm, &dev_path, "Service"),
                    Ok(Some(RegValue::String(s))) if s.eq_ignore_ascii_case("hdaudbus")
                );
                if !USB_AUDIO_MSI_CLASSES.contains(&class_guid.as_str()) && !is_hdaudbus {
                    continue;
                }
                let msi_path = format!(
                    r"{dev_path}\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties"
                );
                if key_exists(RegHive::Hklm, &msi_path) {
                    out.push(msi_path);
                }
            }
        }
        out
    }
}

impl Tweak for UsbAudioMsiModeTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhum controlador USB/Áudio com chave MSI".into());
        }
        let ok = targets
            .iter()
            .filter(|sk| matches!(read_value(RegHive::Hklm, sk, "MSISupported"), Ok(Some(RegValue::DWord(1)))))
            .count();
        if ok == targets.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} dispositivos", targets.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhum controlador USB/Áudio compatível encontrado.".into());
        }
        let mut snap = Vec::new();
        for sk in &targets {
            let cur = read_value(RegHive::Hklm, sk, "MSISupported")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: sk.clone(),
                name: "MSISupported".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &targets {
            if let Err(e) =
                write_value_backup_restore(RegHive::Hklm, sk, "MSISupported", &RegValue::DWord(1))
            {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!("MSI Mode garantido em {} controlador(es) USB/Áudio.", targets.len()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de MSI USB/Áudio encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value_backup_restore(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("MSI Mode USB/Áudio restaurado em {} item(ns).", snap.len()))
    }
}

const MMDEVICES_RENDER_KEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render";
const AUDIO_DISABLE_FX_PROP: &str = "{1da5d803-d492-4edd-8c23-e0c0ffee7f0e},5";

pub struct AudioEnhancementsTweak {
    meta: TweakMeta,
}

impl AudioEnhancementsTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.audio_enhancements_off",
                name: "Áudio: Desativar aprimoramentos de áudio (reduz latência do audiodg.exe)",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa APOs/aprimoramentos nativos do Windows nos dispositivos de reprodução ativos, reduzindo latência de processamento e estalos DPC no audiodg.exe. Atenção: recursos como som espacial/equalizador nativo do Windows ficam desligados.",
                details: vec![
                    format!(r"HKLM\{MMDEVICES_RENDER_KEY}\{{GUID}}\FxProperties\{AUDIO_DISABLE_FX_PROP} = 1"),
                ],
            },
        }
    }

    fn active_fx_keys() -> Vec<String> {
        let mut out = Vec::new();
        for guid in list_subkeys(RegHive::Hklm, MMDEVICES_RENDER_KEY) {
            let dev_key = format!(r"{MMDEVICES_RENDER_KEY}\{guid}");
            if matches!(
                read_value(RegHive::Hklm, &dev_key, "DeviceState"),
                Ok(Some(RegValue::DWord(1)))
            ) {
                let fx_key = format!(r"{dev_key}\FxProperties");
                if key_exists(RegHive::Hklm, &fx_key) {
                    out.push(fx_key);
                }
            }
        }
        out
    }
}

impl Tweak for AudioEnhancementsTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let keys = Self::active_fx_keys();
        if keys.is_empty() {
            return TweakStatus::NotApplicable("Nenhum dispositivo de áudio ativo com FxProperties".into());
        }
        let ok = keys
            .iter()
            .filter(|k| matches!(read_value(RegHive::Hklm, k, AUDIO_DISABLE_FX_PROP), Ok(Some(RegValue::DWord(1)))))
            .count();
        if ok == keys.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} dispositivos", keys.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let keys = Self::active_fx_keys();
        if keys.is_empty() {
            return Ok("Nenhum dispositivo de áudio ativo encontrado.".into());
        }
        let mut snap = Vec::new();
        for k in &keys {
            let cur = read_value(RegHive::Hklm, k, AUDIO_DISABLE_FX_PROP)?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: k.clone(),
                name: AUDIO_DISABLE_FX_PROP.into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for k in &keys {
            if let Err(e) = write_value_backup_restore(
                RegHive::Hklm,
                k,
                AUDIO_DISABLE_FX_PROP,
                &RegValue::DWord(1),
            ) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!(
            "Aprimoramentos de áudio desativados em {} dispositivo(s).",
            keys.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de áudio encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value_backup_restore(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("Aprimoramentos de áudio restaurados em {} dispositivo(s).", snap.len()))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let keys = Self::active_fx_keys();
        for k in &keys {
            write_value_backup_restore(
                RegHive::Hklm,
                k,
                AUDIO_DISABLE_FX_PROP,
                &RegValue::DWord(0),
            )?;
        }
        Ok(format!("Aprimoramentos de áudio reativados (0) em {} dispositivo(s).", keys.len()))
    }
}

fn deserialize_null_string_as_empty<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Option::<String>::deserialize(deserializer)?.unwrap_or_default())
}

fn deserialize_vec_skipping_nulls<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let items: Vec<Option<String>> =
        Option::<Vec<Option<String>>>::deserialize(deserializer)?.unwrap_or_default();
    Ok(items
        .into_iter()
        .flatten()
        .filter(|entry| !entry.trim().is_empty())
        .collect())
}

#[derive(Debug, Serialize, Deserialize)]
struct DnsBackupEntry {
    alias: String,
    #[serde(default, deserialize_with = "deserialize_null_string_as_empty")]
    static_ns: String,
    #[serde(default, deserialize_with = "deserialize_vec_skipping_nulls")]
    addresses: Vec<String>,
}

pub struct CloudflareDnsTweak {
    meta: TweakMeta,
}

const ACTIVE_PHYSICAL_IPV4_NICS_PS: &str = r#"
$nics = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object {
    $_.Status -eq 'Up' -and @(
        Get-NetIPAddress -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue |
        Where-Object { $_.IPAddress -notlike '169.254.*' -and $_.IPAddress -ne '127.0.0.1' }
    ).Count -gt 0
})
"#;

impl CloudflareDnsTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "net.dns_cloudflare_doh",
                name: "Rede: DNS Cloudflare (1.1.1.1 / 1.0.0.1) com DNS-over-HTTPS (DoH)",
                category: Category::Network,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Configura DNS Cloudflare (1.1.1.1 / 1.0.0.1) com DoH automático nos adaptadores físicos ativos com IPv4, acelerando resolução de nomes e conexões iniciais de launchers/jogos (ignora adaptadores sem IPv4, como interfaces desconectadas, e salva o DNS anterior/DHCP para reversão).",
                details: vec![
                    "Set-DnsClientServerAddress -> 1.1.1.1, 1.0.0.1 nos adaptadores físicos Up com IPv4 ativo".into(),
                    "Add/Set-DnsClientDohServerAddress com AutoUpgrade=$true".into(),
                ],
            },
        }
    }
}

impl Tweak for CloudflareDnsTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let script = format!(
            r#"
{ACTIVE_PHYSICAL_IPV4_NICS_PS}
if (-not $nics.Count) {{ Write-Output 'NA'; exit 0 }}
$ok = 0
foreach ($n in $nics) {{
    $dns = (Get-DnsClientServerAddress -InterfaceIndex $n.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue).ServerAddresses
    if ($dns -and $dns[0] -eq '1.1.1.1') {{ $ok++ }}
}}
Write-Output "$ok/$($nics.Count)"
"#
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NA" {
                    TweakStatus::NotApplicable("Nenhum adaptador físico conectado com IPv4 ativo".into())
                } else if let Some((a, b)) = s.split_once('/') {
                    let ok: usize = a.parse().unwrap_or(0);
                    let total: usize = b.parse().unwrap_or(0);
                    if total == 0 {
                        TweakStatus::NotApplicable("Nenhum adaptador físico ativo com IPv4".into())
                    } else if ok == total {
                        TweakStatus::Applied
                    } else if ok == 0 {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{ok}/{total} adaptadores"))
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query = format!(
            r#"
{ACTIVE_PHYSICAL_IPV4_NICS_PS}
$rows = foreach ($n in $nics) {{
    $guid = $n.InterfaceGuid
    $reg = "HKLM:\SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\$guid"
    $rawNs = (Get-ItemProperty $reg -Name NameServer -ErrorAction SilentlyContinue).NameServer
    $staticNs = if ($null -ne $rawNs) {{ [string]$rawNs }} else {{ '' }}
    $addrs = @((Get-DnsClientServerAddress -InterfaceIndex $n.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue).ServerAddresses | Where-Object {{ -not [string]::IsNullOrWhiteSpace($_) }})
    [pscustomobject]@{{ alias = [string]$n.Name; static_ns = $staticNs; addresses = @($addrs) }}
}}
if ($rows) {{ ConvertTo-Json -InputObject @($rows) -Depth 3 -Compress }} else {{ '[]' }}
"#
        );
        let out = run_powershell_checked(&query)?;
        let rows: Vec<DnsBackupEntry> =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if rows.is_empty() {
            return Ok("Nenhum adaptador fisico conectado para configurar DNS.".into());
        }
        let json = serde_json::to_value(&rows).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry["alias"].as_str().unwrap_or("").to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
foreach ($r in $rows) {{
    Set-DnsClientServerAddress -InterfaceAlias $r.alias -ServerAddresses ('1.1.1.1','1.0.0.1') -ErrorAction Stop
}}
foreach ($ip in @('1.1.1.1','1.0.0.1')) {{
    try {{
        if (Get-DnsClientDohServerAddress -ServerAddress $ip -ErrorAction SilentlyContinue) {{
            Set-DnsClientDohServerAddress -ServerAddress $ip -AllowFallbackToUdp $true -AutoUpgrade $true -ErrorAction SilentlyContinue | Out-Null
        }} else {{
            Add-DnsClientDohServerAddress -ServerAddress $ip -DohTemplate 'https://cloudflare-dns.com/dns-query' -AllowFallbackToUdp $true -AutoUpgrade $true -ErrorAction SilentlyContinue | Out-Null
        }}
    }} catch {{}}
}}
"#
        );
        if let Err(e) = run_powershell_checked(&apply_script) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok(format!(
            "DNS Cloudflare (1.1.1.1 / 1.0.0.1 + DoH) aplicado em {} adaptador(es).",
            rows.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de DNS encontrado.".into());
        };
        let rows: Vec<DnsBackupEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        let escaped = serde_json::to_string(&rows)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let script = format!(
            r#"
$rows = @((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }})
foreach ($r in $rows) {{
    if ([string]::IsNullOrWhiteSpace($r.static_ns)) {{
        Set-DnsClientServerAddress -InterfaceAlias $r.alias -ResetServerAddresses -ErrorAction SilentlyContinue
    }} else {{
        $ips = @($r.addresses | Where-Object {{ $_ }})
        if ($ips.Count) {{
            Set-DnsClientServerAddress -InterfaceAlias $r.alias -ServerAddresses $ips -ErrorAction SilentlyContinue
        }} else {{
            Set-DnsClientServerAddress -InterfaceAlias $r.alias -ResetServerAddresses -ErrorAction SilentlyContinue
        }}
    }}
}}
"#
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok("DNS original/DHCP restaurado.".into())
    }
}

const NIC_CLASS_KEY: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e972-e325-11ce-bfc1-08002be10318}";
// Microsoft KB2740020: 0x18 (24 decimal) desativa "Allow the computer to turn off this device to save power" no NDIS.
const NIC_PNP_CAPABILITIES_DISABLE_PM_MASK: u32 = 0x18;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct NicSelectiveSuspendBackupEntry {
    adapter_name: String,
    selective_suspend: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct NicPowerMgmtBackup {
    #[serde(default)]
    registry_entries: Vec<RegSnapshotEntry>,
    #[serde(default)]
    wmi_entries: Vec<WmiPowerEnableEntry>,
    #[serde(default)]
    selective_suspend_entries: Vec<NicSelectiveSuspendBackupEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct NicAllowTurnOffEntry {
    adapter_name: String,
    // MSFT_NetAdapterPowerManagementSettingData.AllowComputerToTurnOffDevice: 0=Unsupported, 1=Disabled, 2=Enabled
    allow_turn_off_state: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct NicLivePowerState {
    #[serde(default)]
    allow_turn_off_entries: Vec<NicAllowTurnOffEntry>,
    #[serde(default)]
    wmi_entries: Vec<WmiPowerEnableEntry>,
    #[serde(default)]
    selective_suspend_entries: Vec<NicSelectiveSuspendBackupEntry>,
}

fn parse_nic_power_backup(value: serde_json::Value) -> Result<NicPowerMgmtBackup, String> {
    if value.is_array() {
        let registry_entries: Vec<RegSnapshotEntry> =
            serde_json::from_value(value).map_err(|error| error.to_string())?;
        return Ok(NicPowerMgmtBackup {
            registry_entries,
            wmi_entries: Vec::new(),
            selective_suspend_entries: Vec::new(),
        });
    }
    serde_json::from_value(value).map_err(|error| error.to_string())
}

fn query_nic_live_power_state() -> Result<NicLivePowerState, String> {
    let script = r#"
$adapters = @(Get-NetAdapter -Physical -ErrorAction SilentlyContinue | Where-Object {
    $_.Status -ne 'Not Present' -and $_.PnPDeviceID -like 'PCI\*'
})
$ndisPmAll = @(Get-CimInstance -Namespace root\StandardCimv2 -ClassName MSFT_NetAdapterPowerManagementSettingData -ErrorAction SilentlyContinue)
$wmiAll = @(Get-CimInstance -Namespace root\wmi -ClassName MSPower_DeviceEnable -ErrorAction SilentlyContinue)
$seenWmi = @{}
$allowTurnOffRows = @()
$wmiRows = @()
$ssRows = @()
foreach ($adapter in $adapters) {
    $ndisMatch = $ndisPmAll | Where-Object { $_.Name -eq $adapter.Name } | Select-Object -First 1
    if ($null -ne $ndisMatch) {
        $allowVal = [uint32]$ndisMatch.AllowComputerToTurnOffDevice
        if ($allowVal -eq 1 -or $allowVal -eq 2) {
            $allowTurnOffRows += [pscustomobject]@{
                adapter_name         = [string]$adapter.Name
                allow_turn_off_state = $allowVal
            }
        }
    }
    $prefix = [string]$adapter.PnPDeviceID
    if (-not [string]::IsNullOrWhiteSpace($prefix)) {
        foreach ($item in @($wmiAll | Where-Object { $_.InstanceName -like "$prefix*" })) {
            $key = ([string]$item.InstanceName).ToLowerInvariant()
            if (-not $seenWmi.ContainsKey($key)) {
                $seenWmi[$key] = $true
                $wmiRows += [pscustomobject]@{
                    instance_name = [string]$item.InstanceName
                    enabled       = [bool]$item.Enable
                }
            }
        }
    }
    $pm = Get-NetAdapterPowerManagement -Name $adapter.Name -ErrorAction SilentlyContinue
    if ($null -ne $pm) {
        $ssState = [string]$pm.SelectiveSuspend
        if ($ssState -eq 'Enabled' -or $ssState -eq 'Disabled') {
            $ssRows += [pscustomobject]@{
                adapter_name      = [string]$adapter.Name
                selective_suspend = $ssState
            }
        }
    }
}
$result = [pscustomobject]@{
    allow_turn_off_entries    = @($allowTurnOffRows)
    wmi_entries               = @($wmiRows)
    selective_suspend_entries = @($ssRows)
}
ConvertTo-Json -InputObject $result -Depth 4 -Compress
"#;
    let output = run_powershell_checked(script)?;
    serde_json::from_str(output.stdout.trim()).map_err(|error| error.to_string())
}

fn apply_nic_selective_suspend(
    entries: &[NicSelectiveSuspendBackupEntry],
) -> Result<(usize, usize), String> {
    if entries.is_empty() {
        return Ok((0, 0));
    }
    let escaped_json = serde_json::to_string(entries)
        .map_err(|error| error.to_string())?
        .replace('\'', "''");
    let script = format!(
        r#"
$entries = @((ConvertFrom-Json '{escaped_json}') | ForEach-Object {{ $_ }})
$changed = 0
$failed = 0
foreach ($entry in $entries) {{
    if ($entry.selective_suspend -ne 'Enabled' -and $entry.selective_suspend -ne 'Disabled') {{ continue }}
    try {{
        Set-NetAdapterPowerManagement -Name $entry.adapter_name -SelectiveSuspend $entry.selective_suspend -NoRestart -ErrorAction Stop | Out-Null
        $changed++
    }} catch {{
        $failed++
    }}
}}
Write-Output "$changed/$failed"
"#
    );
    let output = run_powershell_checked(&script)?;
    let trimmed = output.stdout.trim();
    if let Some((changed_text, failed_text)) = trimmed.split_once('/') {
        let changed = changed_text.parse::<usize>().unwrap_or(0);
        let failed = failed_text.parse::<usize>().unwrap_or(0);
        Ok((changed, failed))
    } else {
        Ok((0, 0))
    }
}

pub struct NicPowerMgmtTweak {
    meta: TweakMeta,
}

impl NicPowerMgmtTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "net.nic_power_mgmt_off",
                name: "Rede: Desativar economia de energia nos adaptadores físicos (PnPCapabilities + NDIS)",
                category: Category::Network,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Aplica PnPCapabilities |= 0x18 (24, KB2740020) e valida AllowComputerToTurnOffDevice = Disabled via MSFT_NetAdapterPowerManagementSettingData (alem de tentativa best-effort em MSPower_DeviceEnable/SelectiveSuspend) nas placas de rede PCI físicas (Ethernet/Wi-Fi), evitando picos de latência e micro-quedas ao sair do modo ocioso.",
                details: vec![
                    format!(r"Escaneia HKLM\{NIC_CLASS_KEY}\00xx (ComponentId pci\*) -> PnPCapabilities |= 0x18 (24)"),
                    r"Valida root\StandardCimv2 MSFT_NetAdapterPowerManagementSettingData -> AllowComputerToTurnOffDevice = Disabled".into(),
                    "Aplica best-effort em MSPower_DeviceEnable e SelectiveSuspend (quando o driver suportar)".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut targets = Vec::new();
        for subkey_name in list_subkeys(RegHive::Hklm, NIC_CLASS_KEY) {
            if subkey_name.len() != 4 || !subkey_name.chars().all(|ch| ch.is_ascii_digit()) {
                continue;
            }
            let device_key = format!(r"{NIC_CLASS_KEY}\{subkey_name}");
            if let Ok(Some(RegValue::String(component_id))) =
                read_value(RegHive::Hklm, &device_key, "ComponentId")
            {
                if component_id.to_ascii_lowercase().starts_with("pci\\") {
                    targets.push(device_key);
                }
            }
        }
        targets
    }
}

impl Tweak for NicPowerMgmtTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let registry_targets = Self::scan_targets();
        let reg_total = registry_targets.len();
        let reg_disabled = registry_targets
            .iter()
            .filter(|subkey| {
                matches!(
                    read_value(RegHive::Hklm, subkey, "PnPCapabilities"),
                    Ok(Some(RegValue::DWord(value)))
                        if (value & NIC_PNP_CAPABILITIES_DISABLE_PM_MASK)
                            == NIC_PNP_CAPABILITIES_DISABLE_PM_MASK
                )
            })
            .count();

        let live_state = if crate::sys::elevation::is_elevated() {
            query_nic_live_power_state().ok()
        } else {
            None
        };

        match live_state {
            Some(state) if !state.allow_turn_off_entries.is_empty() => {
                let ndis_total = state.allow_turn_off_entries.len();
                let ndis_disabled = state
                    .allow_turn_off_entries
                    .iter()
                    .filter(|entry| entry.allow_turn_off_state == 1)
                    .count();

                let combined_total = reg_total + ndis_total;
                let combined_disabled = reg_disabled + ndis_disabled;
                if combined_total == 0 {
                    TweakStatus::NotApplicable(
                        "Nenhum adaptador de rede PCI físico encontrado".into(),
                    )
                } else if combined_disabled == combined_total {
                    TweakStatus::Applied
                } else if combined_disabled == 0 {
                    TweakStatus::NotApplied
                } else {
                    TweakStatus::Partial(format!(
                        "Reg {reg_disabled}/{reg_total}, NDIS {ndis_disabled}/{ndis_total}"
                    ))
                }
            }
            _ => {
                if reg_total == 0 {
                    TweakStatus::NotApplicable(
                        "Nenhum adaptador de rede PCI físico encontrado".into(),
                    )
                } else if reg_disabled == reg_total {
                    TweakStatus::Applied
                } else if reg_disabled == 0 {
                    TweakStatus::NotApplied
                } else {
                    TweakStatus::Partial(format!("{reg_disabled}/{reg_total} adaptadores"))
                }
            }
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let registry_targets = Self::scan_targets();
        let live_state = query_nic_live_power_state().unwrap_or_default();
        if registry_targets.is_empty()
            && live_state.wmi_entries.is_empty()
            && live_state.selective_suspend_entries.is_empty()
        {
            return Ok("Nenhum adaptador de rede PCI físico encontrado.".into());
        }

        let mut registry_snapshot = Vec::new();
        for subkey in &registry_targets {
            let current_value = read_value(RegHive::Hklm, subkey, "PnPCapabilities")?;
            registry_snapshot.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: subkey.clone(),
                name: "PnPCapabilities".into(),
                existed: current_value.is_some(),
                value: current_value,
                use_backup_restore: true,
            });
        }

        backups.migrate_array_to_section(self.meta.id, "registry_entries")?;
        let incoming_backup = NicPowerMgmtBackup {
            registry_entries: registry_snapshot.clone(),
            wmi_entries: live_state.wmi_entries.clone(),
            selective_suspend_entries: live_state.selective_suspend_entries.clone(),
        };
        let backup_json = serde_json::to_value(&incoming_backup).map_err(|error| error.to_string())?;
        let (created_backup, _) =
            backups.save_or_merge_lists(self.meta.id, backup_json, |section, item| match section {
                "registry_entries" => format!(
                    "{}|{}",
                    item["subkey"].as_str().unwrap_or("").to_ascii_lowercase(),
                    item["name"].as_str().unwrap_or("").to_ascii_lowercase()
                ),
                "wmi_entries" => item["instance_name"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase(),
                _ => item["adapter_name"]
                    .as_str()
                    .unwrap_or("")
                    .to_ascii_lowercase(),
            })?;

        for entry in &registry_snapshot {
            let current_dword = match &entry.value {
                Some(RegValue::DWord(value)) => *value,
                _ => 0,
            };
            if let Err(write_error) = write_value_backup_restore(
                RegHive::Hklm,
                &entry.subkey,
                "PnPCapabilities",
                &RegValue::DWord(current_dword | NIC_PNP_CAPABILITIES_DISABLE_PM_MASK),
            ) {
                for rollback_entry in &registry_snapshot {
                    if rollback_entry.existed {
                        if let Some(original_value) = &rollback_entry.value {
                            let _ = write_value_backup_restore(
                                rollback_entry.hive,
                                &rollback_entry.subkey,
                                &rollback_entry.name,
                                original_value,
                            );
                        }
                    } else {
                        let _ = delete_value_backup_restore(
                            rollback_entry.hive,
                            &rollback_entry.subkey,
                            &rollback_entry.name,
                        );
                    }
                }
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(write_error);
            }
        }

        let disable_wmi_targets: Vec<WmiPowerEnableEntry> = live_state
            .wmi_entries
            .iter()
            .filter(|entry| entry.enabled)
            .map(|entry| WmiPowerEnableEntry {
                instance_name: entry.instance_name.clone(),
                enabled: false,
            })
            .collect();
        let (wmi_changed, _) = apply_wmi_power_enable_targets(&disable_wmi_targets)?;

        let disable_ss_targets: Vec<NicSelectiveSuspendBackupEntry> = live_state
            .selective_suspend_entries
            .iter()
            .filter(|entry| entry.selective_suspend.eq_ignore_ascii_case("Enabled"))
            .map(|entry| NicSelectiveSuspendBackupEntry {
                adapter_name: entry.adapter_name.clone(),
                selective_suspend: "Disabled".into(),
            })
            .collect();
        let (ss_changed, _) = apply_nic_selective_suspend(&disable_ss_targets)?;

        Ok(format!(
            "Economia de energia de rede desativada: {} registro(s) (0x18), {} WMI e {} SelectiveSuspend.",
            registry_targets.len(),
            wmi_changed,
            ss_changed
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(record) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de economia de energia de rede encontrado.".into());
        };
        let backup = parse_nic_power_backup(record.data)?;
        for entry in &backup.registry_entries {
            if entry.existed {
                if let Some(original_value) = &entry.value {
                    write_value_backup_restore(
                        entry.hive,
                        &entry.subkey,
                        &entry.name,
                        original_value,
                    )?;
                }
            } else {
                delete_value_backup_restore(entry.hive, &entry.subkey, &entry.name)?;
            }
        }
        if !backup.wmi_entries.is_empty() {
            let _ = apply_wmi_power_enable_targets(&backup.wmi_entries)?;
        }
        if !backup.selective_suspend_entries.is_empty() {
            let _ = apply_nic_selective_suspend(&backup.selective_suspend_entries)?;
        }
        backups.remove(self.meta.id)?;
        Ok(format!(
            "Gerenciamento de energia de rede restaurado: {} registro(s), {} WMI e {} SelectiveSuspend.",
            backup.registry_entries.len(),
            backup.wmi_entries.len(),
            backup.selective_suspend_entries.len()
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let registry_targets = Self::scan_targets();
        for subkey in &registry_targets {
            if let Ok(Some(RegValue::DWord(value))) =
                read_value(RegHive::Hklm, subkey, "PnPCapabilities")
            {
                write_value_backup_restore(
                    RegHive::Hklm,
                    subkey,
                    "PnPCapabilities",
                    &RegValue::DWord(value & !NIC_PNP_CAPABILITIES_DISABLE_PM_MASK),
                )?;
            }
        }
        let live_state = query_nic_live_power_state().unwrap_or_default();
        let enable_wmi_targets: Vec<WmiPowerEnableEntry> = live_state
            .wmi_entries
            .into_iter()
            .map(|entry| WmiPowerEnableEntry {
                instance_name: entry.instance_name,
                enabled: true,
            })
            .collect();
        let (wmi_restored, _) = apply_wmi_power_enable_targets(&enable_wmi_targets)?;
        let enable_ss_targets: Vec<NicSelectiveSuspendBackupEntry> = live_state
            .selective_suspend_entries
            .into_iter()
            .map(|entry| NicSelectiveSuspendBackupEntry {
                adapter_name: entry.adapter_name,
                selective_suspend: "Enabled".into(),
            })
            .collect();
        let (ss_restored, _) = apply_nic_selective_suspend(&enable_ss_targets)?;
        Ok(format!(
            "Gerenciamento de energia de rede restaurado ao padrao: {} registro(s), {} WMI e {} SelectiveSuspend.",
            registry_targets.len(),
            wmi_restored,
            ss_restored
        ))
    }
}

const EDGE_POLICY_KEY: &str = r"SOFTWARE\Policies\Microsoft\Edge";
const HKCU_RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const EDGE_POLICY_NAMES: &[&str] = &[
    "StartupBoostEnabled",
    "BackgroundModeEnabled",
    "HubsSidebarEnabled",
    "EdgeShoppingAssistantEnabled",
];

pub struct EdgeBackgroundTweak {
    meta: TweakMeta,
}

impl EdgeBackgroundTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "bloat.edge_background_off",
                name: "Microsoft Edge: Desativar Startup Boost, modo em 2º plano e barra lateral",
                category: Category::PrivacyBloat,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Impede que o Microsoft Edge pré-carregue no boot (Startup Boost), remove MicrosoftEdgeAutoLaunch_* do Run e desativa execução em 2º plano após fechar, economizando ~150–250 MB de RAM. O navegador continua funcionando normalmente ao abrir.",
                details: vec![
                    format!(r"HKLM\{EDGE_POLICY_KEY}: StartupBoostEnabled=0, BackgroundModeEnabled=0, HubsSidebarEnabled=0, EdgeShoppingAssistantEnabled=0"),
                    format!(r"HKCU\{HKCU_RUN_KEY}\MicrosoftEdgeAutoLaunch_* -> REMOVIDO (com backup)"),
                ],
            },
        }
    }

    fn edge_autolaunch_names() -> Vec<String> {
        list_value_names(RegHive::Hkcu, HKCU_RUN_KEY)
            .into_iter()
            .filter(|n| n.starts_with("MicrosoftEdgeAutoLaunch_"))
            .collect()
    }
}

impl Tweak for EdgeBackgroundTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let mut ok = 0usize;
        for name in EDGE_POLICY_NAMES {
            if matches!(read_value(RegHive::Hklm, EDGE_POLICY_KEY, name), Ok(Some(RegValue::DWord(0)))) {
                ok += 1;
            }
        }
        let autolaunch = Self::edge_autolaunch_names();
        let total = EDGE_POLICY_NAMES.len() + usize::from(!autolaunch.is_empty());
        if autolaunch.is_empty() && ok == EDGE_POLICY_NAMES.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{total} itens"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let mut snap = Vec::new();
        for &name in EDGE_POLICY_NAMES {
            let cur = read_value(RegHive::Hklm, EDGE_POLICY_KEY, name)?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: EDGE_POLICY_KEY.into(),
                name: name.into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: false,
            });
        }
        let autolaunch = Self::edge_autolaunch_names();
        for name in &autolaunch {
            let cur = read_value(RegHive::Hkcu, HKCU_RUN_KEY, name)?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hkcu,
                subkey: HKCU_RUN_KEY.into(),
                name: name.clone(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: false,
            });
        }
        let json = serde_json::to_value(&snap).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        for (modified, &name) in EDGE_POLICY_NAMES.iter().enumerate() {
            if let Err(e) = write_value(RegHive::Hklm, EDGE_POLICY_KEY, name, &RegValue::DWord(0)) {
                if created && modified == 0 {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(e);
            }
        }
        for name in &autolaunch {
            delete_value(RegHive::Hkcu, HKCU_RUN_KEY, name)?;
        }
        Ok(format!(
            "Políticas do Edge aplicadas ({} autolaunch removido(s)).",
            autolaunch.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup do Microsoft Edge encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("Configurações do Microsoft Edge restauradas.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        for &name in EDGE_POLICY_NAMES {
            delete_value(RegHive::Hklm, EDGE_POLICY_KEY, name)?;
        }
        Ok("Políticas do Microsoft Edge removidas (padrão do Windows).".into())
    }
}

pub struct DefenderGameExclusionsTweak {
    meta: TweakMeta,
}

impl DefenderGameExclusionsTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.defender_game_exclusions",
                name: "Windows Defender: Exclusões automáticas para pastas de jogos e cache de shaders",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Adiciona exclusões oficiais (Add-MpPreference) somente para pastas de bibliotecas de jogos existentes (Steam, Epic, Riot, EA, Ubisoft, Battle.net, XboxGames) e caches de shaders NVIDIA/AMD/DirectX, reduzindo micro-stutters de I/O sem desligar o antivírus.",
                details: vec![
                    "Escaneia discos locais fixos (Steam, SteamLibrary, Epic, Riot, EA, Ubisoft, Battle.net, XboxGames)".into(),
                    "Inclui caches de shaders (NVIDIA\\DXCache, NVIDIA\\GLCache, NVIDIA\\NV_Cache, AMD\\DxCache, D3DSCache)".into(),
                ],
            },
        }
    }

    const CANDIDATE_SCRIPT: &'static str = r#"
$cands = @()
$fixed = @(Get-CimInstance Win32_LogicalDisk -Filter "DriveType=3" -ErrorAction SilentlyContinue | ForEach-Object { $_.DeviceID })
$rels = @(
    'Program Files (x86)\Steam\steamapps',
    'SteamLibrary\steamapps',
    'Program Files\Epic Games',
    'Epic Games',
    'Riot Games',
    'Program Files\EA Games',
    'EA Games',
    'Program Files (x86)\Ubisoft\Ubisoft Game Launcher\games',
    'Program Files (x86)\Battle.net',
    'Games',
    'XboxGames'
)
foreach ($d in $fixed) {
    foreach ($r in $rels) {
        $p = Join-Path "$d\" $r
        if (Test-Path -LiteralPath $p) { $cands += $p }
    }
}
foreach ($p in @(
    (Join-Path $env:LOCALAPPDATA 'NVIDIA\DXCache'),
    (Join-Path $env:LOCALAPPDATA 'NVIDIA\GLCache'),
    (Join-Path $env:LOCALAPPDATA 'AMD\DxCache'),
    (Join-Path $env:LOCALAPPDATA 'D3DSCache'),
    'C:\ProgramData\NVIDIA Corporation\NV_Cache'
)) {
    if ($p -and (Test-Path -LiteralPath $p)) { $cands += $p }
}
$cands = @($cands | ForEach-Object { $_.TrimEnd('\') } | Select-Object -Unique)
"#;
}

impl Tweak for DefenderGameExclusionsTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        let script = format!(
            r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') {{ Write-Output 'NO_DEFENDER'; exit 0 }}
{}
if (-not $cands.Count) {{ Write-Output 'NONE'; exit 0 }}
$excl = @((Get-MpPreference -ErrorAction Stop).ExclusionPath | ForEach-Object {{ "$_".TrimEnd('\').ToLowerInvariant() }})
$ok = @($cands | Where-Object {{ $excl -contains $_.ToLowerInvariant() }}).Count
Write-Output "$ok/$($cands.Count)"
"#,
            Self::CANDIDATE_SCRIPT
        );
        match run_powershell_checked(&script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NO_DEFENDER" {
                    TweakStatus::NotApplicable("Windows Defender não está ativo".into())
                } else if s == "NONE" {
                    TweakStatus::NotApplicable("Nenhuma pasta de jogos/shaders detectada".into())
                } else if let Some((a, b)) = s.split_once('/') {
                    let ok: usize = a.parse().unwrap_or(0);
                    let total: usize = b.parse().unwrap_or(0);
                    if total == 0 {
                        TweakStatus::NotApplicable("Nenhuma pasta alvo".into())
                    } else if ok == total {
                        TweakStatus::Applied
                    } else if ok == 0 {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{ok}/{total} pastas"))
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query = format!(
            r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') {{ Write-Output '[]'; exit 0 }}
{}
$excl = @((Get-MpPreference -ErrorAction Stop).ExclusionPath | ForEach-Object {{ "$_".TrimEnd('\').ToLowerInvariant() }})
$toAdd = @($cands | Where-Object {{ $excl -notcontains $_.ToLowerInvariant() }})
if ($toAdd.Count) {{ ConvertTo-Json -InputObject @($toAdd) -Compress }} else {{ '[]' }}
"#,
            Self::CANDIDATE_SCRIPT
        );
        let out = run_powershell_checked(&query)?;
        let to_add: Vec<String> =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        if to_add.is_empty() {
            return Ok("Todas as pastas de jogos/shaders já estão excluídas (ou Defender inativo).".into());
        }
        let json = serde_json::to_value(&to_add).map_err(|e| e.to_string())?;
        let (created, _) = backups.save_or_merge_array(self.meta.id, json, |entry| {
            entry.as_str().unwrap_or("").to_ascii_lowercase()
        })?;

        let escaped = serde_json::to_string(&to_add)
            .map_err(|e| e.to_string())?
            .replace('\'', "''");
        let apply_script = format!(
            r#"
$paths = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
if ($paths.Count) {{ Add-MpPreference -ExclusionPath $paths -ErrorAction Stop }}
"#
        );
        match run_powershell_checked(&apply_script) {
            Ok(_) => Ok(format!(
                "{} pasta(s) de jogos/shaders adicionada(s) às exclusões do Defender.",
                to_add.len()
            )),
            Err(e) => {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                Err(e)
            }
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de exclusões do Defender encontrado.".into());
        };
        let paths: Vec<String> =
            serde_json::from_value(rec.data).map_err(|e| format!("Backup inválido: {e}"))?;
        if !paths.is_empty() {
            let escaped = serde_json::to_string(&paths)
                .map_err(|e| e.to_string())?
                .replace('\'', "''");
            let script = format!(
                r#"
$paths = [string[]]@((ConvertFrom-Json '{escaped}') | ForEach-Object {{ $_ }} | Where-Object {{ $_ }})
if ($paths.Count) {{ Remove-MpPreference -ExclusionPath $paths -ErrorAction SilentlyContinue }}
# Defender ausente (removido na ISO): falha silenciada nao pode virar codigo 1.
exit 0
"#
            );
            run_powershell_checked(&script)?;
        }
        backups.remove(self.meta.id)?;
        Ok(format!(
            "{} exclusão(ões) do Defender removida(s).",
            paths.len()
        ))
    }
}

const USB_D3_FLAGS: &[&str] = &[
    "AllowIdleIrpInD3",
    "DeviceSelectiveSuspended",
    "SelectiveSuspendEnabled",
    "SelectiveSuspendOn",
];

pub struct UsbD3SuspendTweak {
    meta: TweakMeta,
}

impl UsbD3SuspendTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.usb_d3_suspend_off",
                name: "USB: Desativar suspensão profunda D3 (AllowIdleIrpInD3 / DeviceSelectiveSuspended)",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Zera AllowIdleIrpInD3, DeviceSelectiveSuspended, SelectiveSuspendEnabled e SelectiveSuspendOn em Enum\\USB\\*\\*\\Device Parameters onde já existem (preservando o tipo DWORD/Binary original), impedindo que mouses 1000–8000 Hz, teclados e DACs USB entrem em estado ocioso D3.",
                details: vec![
                    r"Escaneia Enum\USB\*\*\Device Parameters para AllowIdleIrpInD3, DeviceSelectiveSuspended, SelectiveSuspendEnabled e SelectiveSuspendOn".into(),
                    "Define 0 preservando o tipo original (DWORD ou Binary 1 byte)".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<(String, String, RegValue)> {
        let mut out = Vec::new();
        for dev in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\USB") {
            let dev_path = format!(r"SYSTEM\CurrentControlSet\Enum\USB\{dev}");
            for inst in list_subkeys(RegHive::Hklm, &dev_path) {
                let dp = format!(r"{dev_path}\{inst}\Device Parameters");
                for &flag in USB_D3_FLAGS {
                    match read_value(RegHive::Hklm, &dp, flag) {
                        Ok(Some(v @ RegValue::DWord(_))) => out.push((dp.clone(), flag.into(), v)),
                        Ok(Some(RegValue::Binary(b))) if b.len() == 1 => {
                            out.push((dp.clone(), flag.into(), RegValue::Binary(b)))
                        }
                        _ => {}
                    }
                }
            }
        }
        out
    }

    fn is_zero(val: &RegValue) -> bool {
        match val {
            RegValue::DWord(0) => true,
            RegValue::Binary(b) if b.len() == 1 && b[0] == 0 => true,
            _ => false,
        }
    }

    fn zero_for(val: &RegValue) -> RegValue {
        match val {
            RegValue::Binary(_) => RegValue::Binary(vec![0]),
            _ => RegValue::DWord(0),
        }
    }

    fn one_for(val: &RegValue) -> RegValue {
        match val {
            RegValue::Binary(_) => RegValue::Binary(vec![1]),
            _ => RegValue::DWord(1),
        }
    }
}

impl Tweak for UsbD3SuspendTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma chave de suspensão D3 USB encontrada".into());
        }
        let off = targets.iter().filter(|(_, _, v)| Self::is_zero(v)).count();
        if off == targets.len() {
            TweakStatus::Applied
        } else if off == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{off}/{} chaves", targets.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhuma chave de suspensão D3 USB encontrada.".into());
        }
        let mut snap = Vec::with_capacity(targets.len());
        for (sk, name, val) in &targets {
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: sk.clone(),
                name: name.clone(),
                existed: true,
                value: Some(val.clone()),
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for (sk, name, val) in &targets {
            if let Err(e) =
                write_value_backup_restore(RegHive::Hklm, sk, name, &Self::zero_for(val))
            {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!(
            "Suspensão D3 desativada em {} entrada(s) USB.",
            targets.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de suspensão D3 USB encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("{} entrada(s) D3 USB restaurada(s).", snap.len()))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let targets = Self::scan_targets();
        for (sk, name, val) in &targets {
            write_value_backup_restore(RegHive::Hklm, sk, name, &Self::one_for(val))?;
        }
        Ok(format!(
            "{} entrada(s) D3 USB definidas para padrão (1).",
            targets.len()
        ))
    }
}

pub struct AmdUlpsOffTweak {
    meta: TweakMeta,
}

impl AmdUlpsOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.amd_ulps_off",
                name: "GPU AMD: Desativar ULPS (Ultra Low Power State)",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Define EnableUlps=0 para GPUs AMD Radeon (VEN_1002), evitando quedas profundas de clock/tensão e micro-stutters de rampa. Marca automaticamente como N/A em PCs NVIDIA.",
                details: vec![
                    format!(r"HKLM\{GPU_CLASS_KEY}\00xx\EnableUlps = 0 (VEN_1002)"),
                ],
            },
        }
    }

    fn amd_keys() -> Vec<String> {
        let mut res = Vec::new();
        for sub in list_subkeys(RegHive::Hklm, GPU_CLASS_KEY) {
            if sub.len() != 4 || !sub.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let dev_key = format!(r"{GPU_CLASS_KEY}\{sub}");
            if let Ok(Some(RegValue::String(id))) =
                read_value(RegHive::Hklm, &dev_key, "MatchingDeviceId")
            {
                let has_driver = key_exists(RegHive::Hklm, &format!(r"{dev_key}\UMD"))
                    || matches!(read_value(RegHive::Hklm, &dev_key, "EnableUlps"), Ok(Some(_)));
                if id.to_ascii_uppercase().contains("VEN_1002") && has_driver {
                    res.push(dev_key);
                }
            }
        }
        res
    }
}

impl Tweak for AmdUlpsOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let keys = Self::amd_keys();
        if keys.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma GPU AMD (VEN_1002) detectada".into());
        }
        let ok = keys
            .iter()
            .filter(|k| matches!(read_value(RegHive::Hklm, k, "EnableUlps"), Ok(Some(RegValue::DWord(0)))))
            .count();
        if ok == keys.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} GPUs AMD", keys.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let keys = Self::amd_keys();
        if keys.is_empty() {
            return Err("Nenhuma GPU AMD (VEN_1002) instalada neste PC.".into());
        }
        let mut snap = Vec::new();
        for k in &keys {
            let cur = read_value(RegHive::Hklm, k, "EnableUlps")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: k.clone(),
                name: "EnableUlps".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: false,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for k in &keys {
            if let Err(e) = write_value(RegHive::Hklm, k, "EnableUlps", &RegValue::DWord(0)) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!(
            "ULPS desativado (EnableUlps=0) em {} GPU(s) AMD.",
            keys.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de EnableUlps encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("EnableUlps restaurado ao padrão.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        for k in Self::amd_keys() {
            write_value(RegHive::Hklm, &k, "EnableUlps", &RegValue::DWord(1))?;
        }
        Ok("EnableUlps definido para padrão (1).".into())
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct BcdFlagEntry {
    flag: String,
    value: String,
}

pub struct BcdCleanTimersTweak {
    meta: TweakMeta,
}

impl BcdCleanTimersTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.bcd_clean_timers",
                name: "Limpeza BCD: Remover flags legadas de timer/HPET (se presentes)",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Verifica o BCD atual ({current}) e remove flags legadas de timer/HPET de scripts antigos que degradam latência DPC e 1% low no Windows 11 24H2/25H2 (com backup para reversão). Se o BCD já estiver limpo, nenhuma alteração é feita.",
                details: vec![
                    "REMOVER flags legadas de timer/HPET no BCD (bcdedit /deletevalue {current})".into(),
                ],
            },
        }
    }

    fn scan_legacy_flags() -> Result<Vec<BcdFlagEntry>, String> {
        let out = crate::sys::cmd::run_hidden_checked("bcdedit.exe", &["/enum", "{current}"], &[0])?;
        let mut found = Vec::new();
        for line in out.stdout.lines() {
            let mut parts = line.split_whitespace();
            let Some(key) = parts.next() else {
                continue;
            };
            let low = key.to_ascii_lowercase();
            if matches!(
                low.as_str(),
                "useplatformclock" | "disabledynamictick" | "tscsyncpolicy"
            ) {
                let value = parts.collect::<Vec<_>>().join(" ");
                found.push(BcdFlagEntry {
                    flag: key.to_string(),
                    value,
                });
            }
        }
        Ok(found)
    }
}

impl Tweak for BcdCleanTimersTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        match Self::scan_legacy_flags() {
            Ok(list) if list.is_empty() => TweakStatus::Applied,
            Ok(_) => TweakStatus::NotApplied,
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let flags = Self::scan_legacy_flags()?;
        if flags.is_empty() {
            return Ok("BCD já está limpo (nenhuma flag legada de timer presente).".into());
        }
        let json = serde_json::to_value(&flags).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        for (idx, f) in flags.iter().enumerate() {
            if let Err(e) = crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/deletevalue", "{current}", &f.flag],
                &[0],
            ) {
                if created && idx == 0 {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(e);
            }
        }
        Ok(format!(
            "{} flag(s) legada(s) de timer removida(s) do BCD.",
            flags.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de flags BCD encontrado.".into());
        };
        let flags: Vec<BcdFlagEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for f in &flags {
            crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/set", "{current}", &f.flag, &f.value],
                &[0],
            )?;
        }
        backups.remove(self.meta.id)?;
        Ok(format!("{} flag(s) BCD restaurada(s).", flags.len()))
    }
}

const STORAGE_MSI_CLASSES: &[&str] = &[
    "{4d36e97b-e325-11ce-bfc1-08002be10318}",
    "{4d36e96a-e325-11ce-bfc1-08002be10318}",
];

pub struct NvmeStorageMsiTweak {
    meta: TweakMeta,
}

impl NvmeStorageMsiTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.nvme_storage_msi",
                name: "Armazenamento: Ativar MSI Mode em controladores NVMe e SATA AHCI",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Garante MSISupported=1 em controladores PCI de armazenamento NVMe (SCSIAdapter) e SATA AHCI (HDC) que expõem suporte MSI, evitando compartilhamento de IRQ legada durante carregamento de texturas/assets.",
                details: vec![
                    r"Escaneia Enum\PCI\*\* para classes SCSIAdapter (NVMe) e HDC (AHCI)".into(),
                    "Define MessageSignaledInterruptProperties\\MSISupported = 1".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut out = Vec::new();
        for vendor in list_subkeys(RegHive::Hklm, r"SYSTEM\CurrentControlSet\Enum\PCI") {
            let v_path = format!(r"SYSTEM\CurrentControlSet\Enum\PCI\{vendor}");
            for device in list_subkeys(RegHive::Hklm, &v_path) {
                let dev_path = format!(r"{v_path}\{device}");
                let class_guid = match read_value(RegHive::Hklm, &dev_path, "ClassGUID") {
                    Ok(Some(RegValue::String(s))) => s.to_ascii_lowercase(),
                    _ => continue,
                };
                if !STORAGE_MSI_CLASSES.contains(&class_guid.as_str()) {
                    continue;
                }
                let msi_path = format!(
                    r"{dev_path}\Device Parameters\Interrupt Management\MessageSignaledInterruptProperties"
                );
                if key_exists(RegHive::Hklm, &msi_path) {
                    out.push(msi_path);
                }
            }
        }
        out
    }
}

impl Tweak for NvmeStorageMsiTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhum controlador NVMe/AHCI com chave MSI".into());
        }
        let ok = targets
            .iter()
            .filter(|sk| matches!(read_value(RegHive::Hklm, sk, "MSISupported"), Ok(Some(RegValue::DWord(1)))))
            .count();
        if ok == targets.len() {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{} controladores", targets.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhum controlador NVMe/AHCI compatível encontrado.".into());
        }
        let mut snap = Vec::new();
        for sk in &targets {
            let cur = read_value(RegHive::Hklm, sk, "MSISupported")?;
            snap.push(RegSnapshotEntry {
                hive: RegHive::Hklm,
                subkey: sk.clone(),
                name: "MSISupported".into(),
                existed: cur.is_some(),
                value: cur,
                use_backup_restore: true,
            });
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &targets {
            if let Err(e) =
                write_value_backup_restore(RegHive::Hklm, sk, "MSISupported", &RegValue::DWord(1))
            {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created,
                    &rollback_data,
                    backups,
                    e,
                ));
            }
        }
        Ok(format!("MSI Mode garantido em {} controlador(es) NVMe/AHCI.", targets.len()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de MSI NVMe/AHCI encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value_backup_restore(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value_backup_restore(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!("MSI Mode NVMe/AHCI restaurado em {} item(ns).", snap.len()))
    }
}

pub struct MmAgentPrelaunchTweak {
    meta: TweakMeta,
}

impl MmAgentPrelaunchTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.mmagent_prelaunch_off",
                name: "Sistema: Desativar ApplicationPreLaunch e PageCombining (MMAgent)",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa ApplicationPreLaunch e PageCombining no MMAgent (Disable-MMAgent), impedindo o Windows de pré-abrir apps em segundo plano (que acordam a GPU dedicada e geram picos de frametime) e mantendo MemoryCompression intacta para quem tem 8–16 GB de RAM.",
                details: vec![
                    "Get-MMAgent / Disable-MMAgent -ApplicationPreLaunch -PageCombining".into(),
                    "Reversão: restaura cada flag ao estado original salvo no backup".into(),
                ],
            },
        }
    }

    fn query_flags() -> Result<(bool, bool), String> {
        let out = run_powershell_checked(
            "$m = Get-MMAgent -ErrorAction Stop; Write-Output \"$([bool]$m.ApplicationPreLaunch),$([bool]$m.PageCombining)\"",
        )?;
        let s = out.stdout.trim();
        let (a, b) = s
            .split_once(',')
            .ok_or_else(|| format!("Saída inesperada de Get-MMAgent: {s}"))?;
        Ok((
            a.eq_ignore_ascii_case("True"),
            b.eq_ignore_ascii_case("True"),
        ))
    }
}

impl Tweak for MmAgentPrelaunchTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        match Self::query_flags() {
            Ok((false, false)) => TweakStatus::Applied,
            Ok((true, true)) => TweakStatus::NotApplied,
            Ok(_) => TweakStatus::Partial("1/2 flags desativadas".into()),
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let (prelaunch, page_combining) = Self::query_flags()?;
        if !prelaunch && !page_combining {
            return Ok("ApplicationPreLaunch e PageCombining já estavam desativados.".into());
        }
        let json = serde_json::json!({
            "application_prelaunch": prelaunch,
            "page_combining": page_combining,
        });
        let created = backups.save_if_absent(self.meta.id, json)?;
        if let Err(e) = run_powershell_checked(
            "Start-Service SysMain -ErrorAction SilentlyContinue; Disable-MMAgent -ApplicationPreLaunch -PageCombining -ErrorAction Stop",
        ) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("ApplicationPreLaunch e PageCombining desativados via MMAgent.".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup encontrado para MMAgent PreLaunch.".into());
        };
        let prelaunch = rec.data["application_prelaunch"].as_bool().unwrap_or(true);
        let page_combining = rec.data["page_combining"].as_bool().unwrap_or(false);
        let pre_cmd = if prelaunch {
            "Enable-MMAgent -ApplicationPreLaunch -ErrorAction Stop"
        } else {
            "Disable-MMAgent -ApplicationPreLaunch -ErrorAction Stop"
        };
        let pc_cmd = if page_combining {
            "Enable-MMAgent -PageCombining -ErrorAction Stop"
        } else {
            "Disable-MMAgent -PageCombining -ErrorAction Stop"
        };
        run_powershell_checked(&format!(
            "Start-Service SysMain -ErrorAction SilentlyContinue; {pre_cmd}; {pc_cmd}"
        ))?;
        backups.remove(self.meta.id)?;
        Ok("Flags MMAgent restauradas ao estado original.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_powershell_checked(
            "Start-Service SysMain -ErrorAction SilentlyContinue; Enable-MMAgent -ApplicationPreLaunch -ErrorAction Stop",
        )?;
        Ok("ApplicationPreLaunch reativado (padrão do Windows).".into())
    }
}

const AUDIO_CLASS_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e96c-e325-11ce-bfc1-08002be10318}";

pub struct HdAudioIdleOffTweak {
    meta: TweakMeta,
}

impl HdAudioIdleOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.hdaudio_idle_off",
                name: "Áudio HD: Desativar suspensão D3 do codec (ConservationIdleTime/IdlePowerState)",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Impede o driver PortCls.sys de colocar o codec de áudio (Realtek, NVIDIA/AMD HD Audio) em sono D3 após poucos segundos de silêncio, eliminando estalos/pops e picos de latência DPC ao retomar o som.",
                details: vec![
                    format!(r"Escaneia HKLM\{AUDIO_CLASS_KEY}\00xx\PowerSettings"),
                    "ConservationIdleTime = [FF,FF,FF,FF], PerformanceIdleTime = [FF,FF,FF,FF], IdlePowerState = [00,00,00,00]".into(),
                ],
            },
        }
    }

    fn scan_targets() -> Vec<String> {
        let mut out = Vec::new();
        for sub in list_subkeys(RegHive::Hklm, AUDIO_CLASS_KEY) {
            if sub.len() != 4 || !sub.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let ps_key = format!(r"{AUDIO_CLASS_KEY}\{sub}\PowerSettings");
            if key_exists(RegHive::Hklm, &ps_key) {
                out.push(ps_key);
            }
        }
        out
    }

    fn desired_values() -> [(&'static str, Vec<u8>); 3] {
        [
            ("ConservationIdleTime", vec![0xFF, 0xFF, 0xFF, 0xFF]),
            ("PerformanceIdleTime", vec![0xFF, 0xFF, 0xFF, 0xFF]),
            ("IdlePowerState", vec![0x00, 0x00, 0x00, 0x00]),
        ]
    }
}

impl Tweak for HdAudioIdleOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return TweakStatus::NotApplicable("Nenhum dispositivo de áudio com PowerSettings".into());
        }
        let desired = Self::desired_values();
        let total = targets.len() * desired.len();
        let mut ok = 0usize;
        for sk in &targets {
            for (name, bytes) in &desired {
                if matches!(read_value(RegHive::Hklm, sk, name), Ok(Some(RegValue::Binary(b))) if b == *bytes) {
                    ok += 1;
                }
            }
        }
        if ok == total {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{total} chaves"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let targets = Self::scan_targets();
        if targets.is_empty() {
            return Ok("Nenhum dispositivo de áudio com PowerSettings encontrado.".into());
        }
        let desired = Self::desired_values();
        let mut snap = Vec::new();
        for sk in &targets {
            for (name, _) in &desired {
                let cur = read_value(RegHive::Hklm, sk, name)?;
                snap.push(RegSnapshotEntry {
                    hive: RegHive::Hklm,
                    subkey: sk.clone(),
                    name: (*name).into(),
                    existed: cur.is_some(),
                    value: cur,
                    use_backup_restore: false,
                });
            }
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for sk in &targets {
            for (name, bytes) in &desired {
                if let Err(e) = write_value(RegHive::Hklm, sk, name, &RegValue::Binary(bytes.clone())) {
                    return Err(RegistryTweak::rollback_snapshot_on_error(
                        self.meta.id,
                        created,
                        &rollback_data,
                        backups,
                        e,
                    ));
                }
            }
        }
        Ok(format!(
            "Suspensão D3 de áudio desativada em {} dispositivo(s).",
            targets.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de PowerSettings de áudio encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok(format!(
            "PowerSettings de áudio restaurado em {} entrada(s).",
            snap.len()
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let targets = Self::scan_targets();
        for sk in &targets {
            write_value(RegHive::Hklm, sk, "ConservationIdleTime", &RegValue::Binary(vec![0x0A, 0, 0, 0]))?;
            write_value(RegHive::Hklm, sk, "PerformanceIdleTime", &RegValue::Binary(vec![0x0A, 0, 0, 0]))?;
            write_value(RegHive::Hklm, sk, "IdlePowerState", &RegValue::Binary(vec![0x03, 0, 0, 0]))?;
        }
        Ok(format!(
            "PowerSettings de áudio restaurado ao padrão (10s / D3) em {} dispositivo(s).",
            targets.len()
        ))
    }
}

pub struct DefenderScanThrottleTweak {
    meta: TweakMeta,
}

impl DefenderScanThrottleTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.defender_scan_throttle",
                name: "Windows Defender: Limitar CPU de varredura a 20% e desativar catch-up/amostras",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Configura via Set-MpPreference ScanAvgCPULoadFactor=20 (padrão 50%), DisableCatchupFullScan=$true, DisableCatchupQuickScan=$true e SubmitSamplesConsent=2 (NeverSend), evitando picos de CPU/disco do Defender ao ligar o PC mantendo a proteção em tempo real 100% ativa.",
                details: vec![
                    "Set-MpPreference -ScanAvgCPULoadFactor 20".into(),
                    "Set-MpPreference -DisableCatchupFullScan $true -DisableCatchupQuickScan $true -SubmitSamplesConsent NeverSend".into(),
                ],
            },
        }
    }
}

impl Tweak for DefenderScanThrottleTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        let script = r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') { Write-Output 'NO_DEFENDER'; exit 0 }
$p = Get-MpPreference -ErrorAction Stop
$ok = 0
if ($p.ScanAvgCPULoadFactor -le 20 -and $p.ScanAvgCPULoadFactor -gt 0) { $ok++ }
if ($p.DisableCatchupFullScan) { $ok++ }
if ($p.DisableCatchupQuickScan) { $ok++ }
if ([int]$p.SubmitSamplesConsent -eq 2) { $ok++ }
Write-Output "$ok/4"
"#;
        match run_powershell_checked(script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s == "NO_DEFENDER" {
                    TweakStatus::NotApplicable("Windows Defender não está ativo".into())
                } else if let Some((a, b)) = s.split_once('/') {
                    let ok: usize = a.parse().unwrap_or(0);
                    let total: usize = b.parse().unwrap_or(4);
                    if ok == total {
                        TweakStatus::Applied
                    } else if ok == 0 {
                        TweakStatus::NotApplied
                    } else {
                        TweakStatus::Partial(format!("{ok}/{total} preferências"))
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query = r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') { throw 'Windows Defender não está ativo neste sistema.' }
$p = Get-MpPreference -ErrorAction Stop
[pscustomobject]@{
    cpu = [int]$p.ScanAvgCPULoadFactor
    catchup_full = [bool]$p.DisableCatchupFullScan
    catchup_quick = [bool]$p.DisableCatchupQuickScan
    samples = [int]$p.SubmitSamplesConsent
} | ConvertTo-Json -Compress
"#;
        let out = run_powershell_checked(query)?;
        let val: serde_json::Value =
            serde_json::from_str(out.stdout.trim()).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, val)?;

        let apply_script = "Set-MpPreference -ScanAvgCPULoadFactor 20 -DisableCatchupFullScan $true -DisableCatchupQuickScan $true -SubmitSamplesConsent NeverSend -ErrorAction Stop";
        if let Err(e) = run_powershell_checked(apply_script) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("Preferências de varredura do Defender otimizadas (CPU <= 20%, catch-up/amostras off).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de preferências do Defender encontrado.".into());
        };
        let cpu = rec.data["cpu"].as_i64().unwrap_or(50);
        let cf = if rec.data["catchup_full"].as_bool().unwrap_or(false) { "$true" } else { "$false" };
        let cq = if rec.data["catchup_quick"].as_bool().unwrap_or(false) { "$true" } else { "$false" };
        let samples = rec.data["samples"].as_i64().unwrap_or(1);
        let script = format!(
            "Set-MpPreference -ScanAvgCPULoadFactor {cpu} -DisableCatchupFullScan {cf} -DisableCatchupQuickScan {cq} -SubmitSamplesConsent {samples} -ErrorAction Stop"
        );
        run_powershell_checked(&script)?;
        backups.remove(self.meta.id)?;
        Ok("Preferências de varredura do Defender restauradas.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_powershell_checked(
            "Set-MpPreference -ScanAvgCPULoadFactor 50 -DisableCatchupFullScan $false -DisableCatchupQuickScan $false -SubmitSamplesConsent 1 -ErrorAction Stop",
        )?;
        Ok("Preferências do Defender restauradas ao padrão Microsoft.".into())
    }
}

const RESERVE_MANAGER_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\ReserveManager";

pub struct ReservedStorageOffTweak {
    meta: TweakMeta,
}

impl ReservedStorageOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.reserved_storage_off",
                name: "Armazenamento Reservado do Windows: Desativar (libera ~7–12 GB no SSD)",
                category: Category::SystemKernel,
                risk: RiskLevel::Low,
                requires_reboot: true,
                requires_admin: true,
                description: "Desativa o Armazenamento Reservado do Windows Update via Set-WindowsReservedStorageState -State Disabled, liberando ~7–12 GB no SSD/NVMe (100% reversível com -State Enabled). Opcional: mantenha pelo menos 15 GB livres na unidade C: para futuras atualizações.",
                details: vec![
                    "Set-WindowsReservedStorageState -State Disabled (libera ~7-12 GB; reversível via -State Enabled)".into(),
                ],
            },
        }
    }

    fn active_scenario() -> u32 {
        match read_value(RegHive::Hklm, RESERVE_MANAGER_KEY, "ActiveScenario") {
            Ok(Some(RegValue::DWord(v))) => v,
            _ => 0,
        }
    }

    fn format_reserved_storage_err(err: String) -> String {
        let lower = err.to_lowercase();
        if lower.contains("0x800f0975")
            || lower.contains("armazenamento reservado está em uso")
            || lower.contains("reserved storage is in use")
        {
            "Armazenamento Reservado está em uso pelo Windows Update/manutenção (erro 0x800f0975). Conclua ou pause as atualizações pendentes no Windows Update, reinicie o PC e tente novamente.".into()
        } else {
            err
        }
    }
}

impl Tweak for ReservedStorageOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let scenario = Self::active_scenario();
        if scenario != 0 {
            return TweakStatus::NotApplicable(format!(
                "Em uso pelo Windows Update (ActiveScenario={scenario}) — conclua/pause atualizações e reinicie o PC"
            ));
        }
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        let script = r#"
if (-not (Get-Command Get-WindowsReservedStorageState -ErrorAction SilentlyContinue)) {
    Write-Output 'UNSUPPORTED'
    exit 0
}
$st = Get-WindowsReservedStorageState -ErrorAction Stop
Write-Output "$($st.State)"
"#;
        match run_powershell_checked(script) {
            Ok(out) => {
                let s = out.stdout.trim();
                if s.eq_ignore_ascii_case("UNSUPPORTED") {
                    TweakStatus::NotApplicable("Cmdlet Reserved Storage indisponível".into())
                } else if s.eq_ignore_ascii_case("Disabled") {
                    TweakStatus::Applied
                } else if s.eq_ignore_ascii_case("Enabled") {
                    let scenario = Self::active_scenario();
                    if scenario != 0 {
                        TweakStatus::NotApplicable(format!(
                            "Em uso pelo Windows Update (ActiveScenario={scenario}) — conclua/pause atualizações e reinicie o PC"
                        ))
                    } else {
                        TweakStatus::NotApplied
                    }
                } else {
                    TweakStatus::Error(s.to_string())
                }
            }
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query = r#"
if (-not (Get-Command Get-WindowsReservedStorageState -ErrorAction SilentlyContinue)) {
    throw 'Cmdlet Get-WindowsReservedStorageState indisponível nesta edição do Windows.'
}
$st = Get-WindowsReservedStorageState -ErrorAction Stop
Write-Output "$($st.State)"
"#;
        let out = run_powershell_checked(query)?;
        let state = out.stdout.trim();
        if state.eq_ignore_ascii_case("Disabled") {
            return Ok("Armazenamento Reservado do Windows já está desativado.".into());
        }
        let scenario = Self::active_scenario();
        if scenario != 0 {
            return Err(format!(
                "Armazenamento Reservado está em uso pelo Windows Update/manutenção (ActiveScenario={scenario}, erro 0x800f0975). Conclua ou pause as atualizações pendentes no Windows Update, reinicie o PC e tente aplicar novamente."
            ));
        }
        let created = backups.save_if_absent(
            self.meta.id,
            serde_json::json!({ "was_enabled": true }),
        )?;
        if let Err(e) =
            run_powershell_checked("Set-WindowsReservedStorageState -State Disabled -ErrorAction Stop | Out-Null")
        {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(Self::format_reserved_storage_err(e));
        }
        Ok("Armazenamento Reservado do Windows desativado (~7–12 GB liberados).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de Armazenamento Reservado encontrado.".into());
        };
        if rec.data["was_enabled"].as_bool().unwrap_or(true) {
            run_powershell_checked(
                "Set-WindowsReservedStorageState -State Enabled -ErrorAction Stop | Out-Null",
            )
            .map_err(Self::format_reserved_storage_err)?;
        }
        backups.remove(self.meta.id)?;
        Ok("Armazenamento Reservado do Windows restaurado.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_powershell_checked(
            "Set-WindowsReservedStorageState -State Enabled -ErrorAction Stop | Out-Null",
        )
        .map_err(Self::format_reserved_storage_err)?;
        Ok("Armazenamento Reservado do Windows restaurado ao padrão (Enabled).".into())
    }
}

pub struct HypervisorOffTweak {
    meta: TweakMeta,
}

impl HypervisorOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.hypervisor_off",
                name: "BCD / Virtualizacao: Desativar Hipervisor e VSM (hypervisorlaunchtype + vsmlaunchtype off)",
                category: Category::SystemKernel,
                risk: RiskLevel::High,
                requires_reboot: true,
                requires_admin: true,
                description: "Define bcdedit /set {current} hypervisorlaunchtype off e vsmlaunchtype off para eliminar a camada de virtualizacao/VBS/VSM no Windows 11 24H2/25H2 (ganho real em 1% low e jogos CPU-bound). Atencao: desativa WSL2, Hyper-V, Docker Desktop e Windows Sandbox ate reverter para 'auto'.",
                details: vec![
                    "bcdedit /set {current} hypervisorlaunchtype off (reversivel para valor original ou auto)".into(),
                    "bcdedit /set {current} vsmlaunchtype off (desliga Virtual Secure Mode no Win11 24H2+)".into(),
                ],
            },
        }
    }

    fn query_bcd_launch_types() -> Result<(Option<String>, Option<String>), String> {
        let output =
            crate::sys::cmd::run_hidden_checked("bcdedit.exe", &["/enum", "{current}"], &[0])?;
        let mut hypervisor_value = None;
        let mut vsm_value = None;
        for line in output.stdout.lines() {
            let mut parts = line.split_whitespace();
            let Some(key_name) = parts.next() else {
                continue;
            };
            let rest = parts.collect::<Vec<_>>().join(" ");
            if rest.is_empty() {
                continue;
            }
            if key_name.eq_ignore_ascii_case("hypervisorlaunchtype") {
                hypervisor_value = Some(rest);
            } else if key_name.eq_ignore_ascii_case("vsmlaunchtype") {
                vsm_value = Some(rest);
            }
        }
        Ok((hypervisor_value, vsm_value))
    }
}

impl Tweak for HypervisorOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        match Self::query_bcd_launch_types() {
            Ok((hypervisor_value, vsm_value)) => {
                let hypervisor_off = hypervisor_value
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case("off"));
                let vsm_off = vsm_value
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case("off"));
                match (hypervisor_off, vsm_off) {
                    (true, true) => TweakStatus::Applied,
                    (false, false) => TweakStatus::NotApplied,
                    (true, false) => TweakStatus::Partial("1/2 (falta vsmlaunchtype off)".into()),
                    (false, true) => {
                        TweakStatus::Partial("1/2 (falta hypervisorlaunchtype off)".into())
                    }
                }
            }
            Err(error) => TweakStatus::Error(error),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let (previous_hypervisor, previous_vsm) = Self::query_bcd_launch_types()?;
        let hypervisor_already_off = previous_hypervisor
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("off"));
        let vsm_already_off = previous_vsm
            .as_deref()
            .is_some_and(|value| value.eq_ignore_ascii_case("off"));
        if hypervisor_already_off && vsm_already_off {
            return Ok(
                "Hipervisor e VSM ja estao desativados (hypervisorlaunchtype off + vsmlaunchtype off)."
                    .into(),
            );
        }
        let created = backups.save_if_absent(
            self.meta.id,
            serde_json::json!({
                "previous": previous_hypervisor,
                "previous_vsm": previous_vsm,
            }),
        )?;
        if let Err(error) = crate::sys::cmd::run_hidden_checked(
            "bcdedit.exe",
            &["/set", "{current}", "hypervisorlaunchtype", "off"],
            &[0],
        ) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(error);
        }
        if let Err(error) = crate::sys::cmd::run_hidden_checked(
            "bcdedit.exe",
            &["/set", "{current}", "vsmlaunchtype", "off"],
            &[0],
        ) {
            if !hypervisor_already_off {
                if let Some(previous) = previous_hypervisor.as_deref() {
                    let _ = crate::sys::cmd::run_hidden_checked(
                        "bcdedit.exe",
                        &["/set", "{current}", "hypervisorlaunchtype", previous],
                        &[0],
                    );
                } else {
                    let _ = crate::sys::cmd::run_hidden_checked(
                        "bcdedit.exe",
                        &["/deletevalue", "{current}", "hypervisorlaunchtype"],
                        &[0],
                    );
                }
            }
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(error);
        }
        Ok("hypervisorlaunchtype off e vsmlaunchtype off definidos (reinicie para aplicar).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de hypervisorlaunchtype encontrado.".into());
        };
        if let Some(prev) = rec.data["previous"].as_str().filter(|s| !s.is_empty()) {
            crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/set", "{current}", "hypervisorlaunchtype", prev],
                &[0],
            )?;
        } else {
            crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/deletevalue", "{current}", "hypervisorlaunchtype"],
                &[0],
            )?;
        }
        if let Some(previous_vsm) = rec.data["previous_vsm"].as_str().filter(|s| !s.is_empty()) {
            crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/set", "{current}", "vsmlaunchtype", previous_vsm],
                &[0],
            )?;
        } else {
            let _ = crate::sys::cmd::run_hidden_checked(
                "bcdedit.exe",
                &["/deletevalue", "{current}", "vsmlaunchtype"],
                &[0],
            );
        }
        backups.remove(self.meta.id)?;
        Ok("hypervisorlaunchtype e vsmlaunchtype restaurados ao valor original.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        crate::sys::cmd::run_hidden_checked(
            "bcdedit.exe",
            &["/set", "{current}", "hypervisorlaunchtype", "auto"],
            &[0],
        )?;
        let _ = crate::sys::cmd::run_hidden_checked(
            "bcdedit.exe",
            &["/deletevalue", "{current}", "vsmlaunchtype"],
            &[0],
        );
        Ok("hypervisorlaunchtype restaurado para auto e vsmlaunchtype limpo (padrao do Windows).".into())
    }
}

pub struct AmdDeepSleepAspmOffTweak {
    meta: TweakMeta,
}

impl AmdDeepSleepAspmOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.amd_deepsleep_aspm_off",
                name: "GPU AMD: Desativar DeepSleep de Shader Clock e ASPM do driver (PP_SclkDeepSleepDisable=1, EnableAspm=0)",
                category: Category::GpuLatency,
                risk: RiskLevel::Medium,
                requires_reboot: true,
                requires_admin: true,
                description: "Define PP_SclkDeepSleepDisable=1 e EnableAspm=0 na chave do driver AMD Radeon (VEN_1002), corrigindo quedas abruptas de clock em cenas leves e micro-engasgos (aumenta levemente consumo em idle). Marca automaticamente como N/A em PCs NVIDIA.",
                details: vec![
                    format!(r"HKLM\{GPU_CLASS_KEY}\00xx\PP_SclkDeepSleepDisable = 1 (VEN_1002)"),
                    format!(r"HKLM\{GPU_CLASS_KEY}\00xx\EnableAspm = 0 (VEN_1002)"),
                ],
            },
        }
    }
}

impl Tweak for AmdDeepSleepAspmOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let keys = AmdUlpsOffTweak::amd_keys();
        if keys.is_empty() {
            return TweakStatus::NotApplicable("Nenhuma GPU AMD (VEN_1002) detectada".into());
        }
        let total = keys.len() * 2;
        let mut ok = 0usize;
        for k in &keys {
            if matches!(
                read_value(RegHive::Hklm, k, "PP_SclkDeepSleepDisable"),
                Ok(Some(RegValue::DWord(1)))
            ) {
                ok += 1;
            }
            if matches!(
                read_value(RegHive::Hklm, k, "EnableAspm"),
                Ok(Some(RegValue::DWord(0)))
            ) {
                ok += 1;
            }
        }
        if ok == total {
            TweakStatus::Applied
        } else if ok == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!("{ok}/{total} ajustes"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let keys = AmdUlpsOffTweak::amd_keys();
        if keys.is_empty() {
            return Err("Nenhuma GPU AMD (VEN_1002) instalada neste PC.".into());
        }
        let mut snap = Vec::new();
        for k in &keys {
            for name in ["PP_SclkDeepSleepDisable", "EnableAspm"] {
                let cur = read_value(RegHive::Hklm, k, name)?;
                snap.push(RegSnapshotEntry {
                    hive: RegHive::Hklm,
                    subkey: k.clone(),
                    name: name.into(),
                    existed: cur.is_some(),
                    value: cur,
                    use_backup_restore: false,
                });
            }
        }
        let (created, rollback_data) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snap, backups)?;

        for k in &keys {
            for (name, val) in [("PP_SclkDeepSleepDisable", 1u32), ("EnableAspm", 0u32)] {
                if let Err(e) = write_value(RegHive::Hklm, k, name, &RegValue::DWord(val)) {
                    return Err(RegistryTweak::rollback_snapshot_on_error(
                        self.meta.id,
                        created,
                        &rollback_data,
                        backups,
                        e,
                    ));
                }
            }
        }
        Ok(format!(
            "PP_SclkDeepSleepDisable=1 e EnableAspm=0 aplicados em {} GPU(s) AMD.",
            keys.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de DeepSleep/ASPM AMD encontrado.".into());
        };
        let snap: Vec<RegSnapshotEntry> =
            serde_json::from_value(rec.data).map_err(|e| e.to_string())?;
        for e in &snap {
            if e.existed {
                if let Some(v) = &e.value {
                    write_value(e.hive, &e.subkey, &e.name, v)?;
                }
            } else {
                delete_value(e.hive, &e.subkey, &e.name)?;
            }
        }
        backups.remove(self.meta.id)?;
        Ok("DeepSleep e ASPM AMD restaurados ao padrão.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        for k in AmdUlpsOffTweak::amd_keys() {
            delete_value(RegHive::Hklm, &k, "PP_SclkDeepSleepDisable")?;
            delete_value(RegHive::Hklm, &k, "EnableAspm")?;
        }
        Ok("PP_SclkDeepSleepDisable e EnableAspm removidos (padrão AMD).".into())
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct WinGuid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const BEST_PERF_OVERLAY_GUID: WinGuid = WinGuid {
    data1: 0xded5_74b5,
    data2: 0x45a0,
    data3: 0x4f42,
    data4: [0x87, 0x37, 0x46, 0x34, 0x5c, 0x09, 0xc2, 0x38],
};

const BALANCED_OVERLAY_GUID: WinGuid = WinGuid {
    data1: 0,
    data2: 0,
    data3: 0,
    data4: [0; 8],
};

impl WinGuid {
    fn to_uuid_string(self) -> String {
        format!(
            "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            self.data1,
            self.data2,
            self.data3,
            self.data4[0],
            self.data4[1],
            self.data4[2],
            self.data4[3],
            self.data4[4],
            self.data4[5],
            self.data4[6],
            self.data4[7]
        )
    }

    fn parse(s: &str) -> Option<Self> {
        let clean = s.trim().trim_start_matches('{').trim_end_matches('}');
        let hex: String = clean.chars().filter(|c| *c != '-').collect();
        if hex.len() != 32 {
            return None;
        }
        let data1 = u32::from_str_radix(&hex[0..8], 16).ok()?;
        let data2 = u16::from_str_radix(&hex[8..12], 16).ok()?;
        let data3 = u16::from_str_radix(&hex[12..16], 16).ok()?;
        let mut data4 = [0u8; 8];
        for (i, slot) in data4.iter_mut().enumerate() {
            let start = 16 + i * 2;
            *slot = u8::from_str_radix(&hex[start..start + 2], 16).ok()?;
        }
        Some(Self {
            data1,
            data2,
            data3,
            data4,
        })
    }
}

type PfnPowerGetActualOverlayScheme = unsafe extern "system" fn(*mut WinGuid) -> u32;
type PfnPowerSetActiveOverlayScheme = unsafe extern "system" fn(*const WinGuid) -> u32;

fn query_actual_overlay_scheme() -> Result<Option<WinGuid>, String> {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let dll: Vec<u16> = "powrprof.dll\0".encode_utf16().collect();
    let hmod = unsafe { LoadLibraryW(dll.as_ptr()) };
    if hmod.is_null() {
        return Ok(None);
    }

    let get_proc = unsafe { GetProcAddress(hmod, c"PowerGetActualOverlayScheme".as_ptr().cast::<u8>()) };
    let set_proc = unsafe { GetProcAddress(hmod, c"PowerSetActiveOverlayScheme".as_ptr().cast::<u8>()) };
    let (Some(get_fn), Some(_)) = (get_proc, set_proc) else {
        unsafe {
            FreeLibrary(hmod);
        }
        return Ok(None);
    };

    let func: PfnPowerGetActualOverlayScheme = unsafe { std::mem::transmute(get_fn) };
    let mut guid = BALANCED_OVERLAY_GUID;
    let rc = unsafe { func(&mut guid as *mut WinGuid) };
    unsafe {
        FreeLibrary(hmod);
    }
    if rc != 0 {
        return Err(format!(
            "PowerGetActualOverlayScheme falhou (código Win32 {rc})"
        ));
    }
    Ok(Some(guid))
}

fn set_active_overlay_scheme(guid: &WinGuid) -> Result<(), String> {
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let dll: Vec<u16> = "powrprof.dll\0".encode_utf16().collect();
    let hmod = unsafe { LoadLibraryW(dll.as_ptr()) };
    if hmod.is_null() {
        return Err("Não foi possível carregar powrprof.dll.".into());
    }

    let set_proc = unsafe { GetProcAddress(hmod, c"PowerSetActiveOverlayScheme".as_ptr().cast::<u8>()) };
    let Some(set_fn) = set_proc else {
        unsafe {
            FreeLibrary(hmod);
        }
        return Err("API PowerSetActiveOverlayScheme indisponível nesta versão do Windows.".into());
    };

    let func: PfnPowerSetActiveOverlayScheme = unsafe { std::mem::transmute(set_fn) };
    let rc = unsafe { func(guid as *const WinGuid) };
    unsafe {
        FreeLibrary(hmod);
    }
    if rc != 0 {
        return Err(format!(
            "PowerSetActiveOverlayScheme falhou (código Win32 {rc})"
        ));
    }
    Ok(())
}

pub struct PowerOverlayBestPerfTweak {
    meta: TweakMeta,
}

impl PowerOverlayBestPerfTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.overlay_best_perf",
                name: "Energia Win11: Modo de Energia em 'Melhor desempenho' na tomada",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: false,
                description: "Define o Modo de Energia moderno do Windows 11 para 'Melhor desempenho' (ded574b5-45a0-4f42-8737-46345c09c238) via API nativa powrprof.dll (PowerSetActiveOverlayScheme), sem precisar alterar permissões do registro.",
                details: vec![
                    "powrprof.dll::PowerSetActiveOverlayScheme(ded574b5-45a0-4f42-8737-46345c09c238)".into(),
                ],
            },
        }
    }
}

impl Tweak for PowerOverlayBestPerfTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        match query_actual_overlay_scheme() {
            Ok(None) => {
                TweakStatus::NotApplicable("API Power Overlay indisponivel nesta versao do Windows".into())
            }
            Ok(Some(g)) if g == BEST_PERF_OVERLAY_GUID => {
                let balanced_active = crate::tweaks::power::PowerPlanTweak::get_active_scheme_line()
                    .map(|(guid, _)| guid.eq_ignore_ascii_case("381b4222-f694-41f0-9685-ff5bb260df2e"))
                    .unwrap_or(true);
                if balanced_active {
                    TweakStatus::Applied
                } else {
                    TweakStatus::Partial(
                        "Gravado, mas inativo fora do plano Equilibrado".into(),
                    )
                }
            }
            Ok(Some(_)) => TweakStatus::NotApplied,
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let prev = query_actual_overlay_scheme()?
            .ok_or("API Power Overlay indisponível nesta versão do Windows.")?;
        if prev == BEST_PERF_OVERLAY_GUID {
            return Ok("Modo de Energia já está em 'Melhor desempenho'.".into());
        }
        let created = backups.save_if_absent(
            self.meta.id,
            serde_json::json!({ "previous_guid": prev.to_uuid_string() }),
        )?;
        if let Err(e) = set_active_overlay_scheme(&BEST_PERF_OVERLAY_GUID) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("Modo de Energia definido para 'Melhor desempenho' via powrprof.dll.".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup do Modo de Energia encontrado.".into());
        };
        let prev = rec.data["previous_guid"]
            .as_str()
            .and_then(WinGuid::parse)
            .unwrap_or(BALANCED_OVERLAY_GUID);
        set_active_overlay_scheme(&prev)?;
        backups.remove(self.meta.id)?;
        Ok(format!(
            "Modo de Energia restaurado para {} via powrprof.dll.",
            prev.to_uuid_string()
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        set_active_overlay_scheme(&BALANCED_OVERLAY_GUID)?;
        Ok("Modo de Energia restaurado ao padrão (Equilibrado).".into())
    }
}

const STEAM_HKCU_SUBKEY: &str = r"Software\Valve\Steam";
const STEAM_CEF_HWACCEL_VALUES: &[&str] = &[
    "GPUAccelWebViewsV3",
    "GPUAccelWebViewsV2",
    "GPUAccelWebViews",
    "H264HWAccel",
];

pub struct SteamCefHwAccelOffTweak {
    meta: TweakMeta,
}

impl SteamCefHwAccelOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "user.steam_cef_hwaccel_off",
                name: "Steam: Desativar aceleracao de GPU no navegador interno (steamwebhelper CEF)",
                category: Category::UserHkcu,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: false,
                description: "Grava GPUAccelWebViewsV3/V2/GPUAccelWebViews=0 e H264HWAccel=0 em HKCU\\Software\\Valve\\Steam. Evita que janelas web/chat da Steam disputem filas da GPU e planos MPO com o jogo em tela cheia. Requer reiniciar a Steam para entrar em vigor (marca N/A se a Steam nao estiver instalada).",
                details: vec![
                    format!(r"HKCU\{STEAM_HKCU_SUBKEY}\GPUAccelWebViewsV3 = 0"),
                    format!(r"HKCU\{STEAM_HKCU_SUBKEY}\GPUAccelWebViewsV2 = 0"),
                    format!(r"HKCU\{STEAM_HKCU_SUBKEY}\GPUAccelWebViews = 0"),
                    format!(r"HKCU\{STEAM_HKCU_SUBKEY}\H264HWAccel = 0"),
                ],
            },
        }
    }
}

impl Tweak for SteamCefHwAccelOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !key_exists(RegHive::Hkcu, STEAM_HKCU_SUBKEY) {
            return TweakStatus::NotApplicable("Steam nao instalada neste perfil de usuario".into());
        }
        let matched_count = STEAM_CEF_HWACCEL_VALUES
            .iter()
            .filter(|value_name| {
                matches!(
                    read_value(RegHive::Hkcu, STEAM_HKCU_SUBKEY, value_name),
                    Ok(Some(RegValue::DWord(0)))
                )
            })
            .count();
        if matched_count == STEAM_CEF_HWACCEL_VALUES.len() {
            TweakStatus::Applied
        } else if matched_count == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!(
                "{matched_count}/{} flags Steam CEF",
                STEAM_CEF_HWACCEL_VALUES.len()
            ))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        if !key_exists(RegHive::Hkcu, STEAM_HKCU_SUBKEY) {
            return Err("Steam nao encontrada em HKCU\\Software\\Valve\\Steam.".into());
        }
        let mut snapshot = Vec::with_capacity(STEAM_CEF_HWACCEL_VALUES.len());
        for &value_name in STEAM_CEF_HWACCEL_VALUES {
            let current_value = read_value(RegHive::Hkcu, STEAM_HKCU_SUBKEY, value_name)?;
            snapshot.push(RegSnapshotEntry {
                hive: RegHive::Hkcu,
                subkey: STEAM_HKCU_SUBKEY.to_string(),
                name: value_name.to_string(),
                existed: current_value.is_some(),
                value: current_value,
                use_backup_restore: false,
            });
        }
        let (created_backup, rollback_snapshot) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snapshot, backups)?;

        for &value_name in STEAM_CEF_HWACCEL_VALUES {
            if let Err(write_error) = write_value(
                RegHive::Hkcu,
                STEAM_HKCU_SUBKEY,
                value_name,
                &RegValue::DWord(0),
            ) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created_backup,
                    &rollback_snapshot,
                    backups,
                    write_error,
                ));
            }
        }
        Ok("Aceleracao GPU do Steam CEF desativada (feche e reabra a Steam para valer).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        RegistryTweak::revert_backup_id(self.meta.id, backups)
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        if !key_exists(RegHive::Hkcu, STEAM_HKCU_SUBKEY) {
            return Ok("Steam nao instalada neste perfil.".into());
        }
        for &value_name in STEAM_CEF_HWACCEL_VALUES {
            write_value(
                RegHive::Hkcu,
                STEAM_HKCU_SUBKEY,
                value_name,
                &RegValue::DWord(1),
            )?;
        }
        Ok("Aceleracao GPU do Steam CEF restaurada para o padrao (1).".into())
    }
}

pub struct SteamOverlayUipiCleanTweak {
    meta: TweakMeta,
}

impl SteamOverlayUipiCleanTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "gpu.steam_overlay_uipi_clean",
                name: "Overlay Steam / Jogos: Remover RUNASADMIN indevido de jogos e launchers (UIPI)",
                category: Category::GpuLatency,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Varre HKCU, HKLM e HKLM\\WOW6432Node (AppCompatFlags\\Layers) e remove a flag RUNASADMIN de executaveis de jogos e launchers (preservando HIGHDPIAWARE e DISABLEDXMAXIMIZEDWINDOWEDMODE). Sem isso, o isolamento UIPI do Windows impede a Steam sem Admin de injetar GameOverlayRenderer64.dll no jogo — especialmente quando UAC esta em 'Nunca notificar'. Nunca altera apps fora de pastas de jogos.",
                details: vec![
                    r"Escaneia HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers".into(),
                    r"Escaneia HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers".into(),
                    r"Escaneia HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers".into(),
                    "Remove apenas RUNASADMIN de jogos/launchers e salva snapshot completo para reversao".into(),
                ],
            },
        }
    }
}

impl Tweak for SteamOverlayUipiCleanTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let entries = crate::tools::list_game_runasadmin_entries();
        if entries.is_empty() {
            TweakStatus::Applied
        } else {
            TweakStatus::NotApplied
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let entries = crate::tools::list_game_runasadmin_entries();
        if entries.is_empty() {
            return Ok(
                "Nenhum jogo ou launcher com RUNASADMIN encontrado em HKCU, HKLM ou HKLM\\WOW6432Node."
                    .into(),
            );
        }

        let snapshot: Vec<RegSnapshotEntry> = entries
            .iter()
            .map(|entry| RegSnapshotEntry {
                hive: entry.hive,
                subkey: entry.subkey.to_string(),
                name: entry.executable_path.clone(),
                existed: true,
                value: Some(RegValue::String(entry.raw_flags.clone())),
                use_backup_restore: false,
            })
            .collect();
        let (created_backup, rollback_snapshot) =
            RegistryTweak::save_or_merge_snapshot(self.meta.id, snapshot, backups)?;

        for entry in &entries {
            if let Err(remove_error) = crate::tools::remove_runasadmin_for_entry(entry) {
                return Err(RegistryTweak::rollback_snapshot_on_error(
                    self.meta.id,
                    created_backup,
                    &rollback_snapshot,
                    backups,
                    remove_error,
                ));
            }
        }

        Ok("RUNASADMIN removido de {} executavel(is) de jogo/launcher (HKCU/HKLM/WOW6432Node)."
            .replace("{}", &entries.len().to_string()))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        RegistryTweak::revert_backup_id(self.meta.id, backups)
    }
}

const DEFENDER_ADMX_REALTIME_POLICY_KEY: &str =
    r"SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection";
const DEFENDER_ADMX_SPYNET_POLICY_KEY: &str =
    r"SOFTWARE\Policies\Microsoft\Windows Defender\Spynet";

const DEFENDER_ADMX_POLICY_TARGETS: &[(&str, &str, u32)] = &[
    (DEFENDER_ADMX_REALTIME_POLICY_KEY, "DisableRealtimeMonitoring", 1),
    (DEFENDER_ADMX_REALTIME_POLICY_KEY, "DisableBehaviorMonitoring", 1),
    (DEFENDER_ADMX_REALTIME_POLICY_KEY, "DisableOnAccessProtection", 1),
    (DEFENDER_ADMX_REALTIME_POLICY_KEY, "DisableIOAVProtection", 1),
    (DEFENDER_ADMX_REALTIME_POLICY_KEY, "DisableScanOnRealtimeEnable", 1),
    (DEFENDER_ADMX_SPYNET_POLICY_KEY, "SpynetReporting", 0),
];

fn default_maps_reporting() -> u8 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DefenderRealtimeBackup {
    #[serde(default)]
    disable_realtime_monitoring: bool,
    #[serde(default)]
    disable_behavior_monitoring: bool,
    #[serde(default)]
    disable_ioav_protection: bool,
    #[serde(default)]
    disable_script_scanning: bool,
    #[serde(default)]
    disable_archive_scanning: bool,
    #[serde(default)]
    disable_block_at_first_seen: bool,
    #[serde(default)]
    disable_removable_drive_scanning: bool,
    #[serde(default)]
    disable_scanning_network_files: bool,
    #[serde(default)]
    disable_intrusion_prevention_system: Option<bool>,
    #[serde(default = "default_maps_reporting")]
    maps_reporting: u8,
    #[serde(default)]
    policy_entries: Vec<RegSnapshotEntry>,
}

fn snapshot_defender_admx_policies() -> Result<Vec<RegSnapshotEntry>, String> {
    let mut entries = Vec::with_capacity(DEFENDER_ADMX_POLICY_TARGETS.len());
    for &(subkey, name, _) in DEFENDER_ADMX_POLICY_TARGETS {
        let existing = read_value(RegHive::Hklm, subkey, name)?;
        entries.push(RegSnapshotEntry {
            hive: RegHive::Hklm,
            subkey: subkey.to_string(),
            name: name.to_string(),
            existed: existing.is_some(),
            value: existing,
            use_backup_restore: false,
        });
    }
    Ok(entries)
}

fn are_defender_admx_policies_applied() -> bool {
    DEFENDER_ADMX_POLICY_TARGETS.iter().all(|&(subkey, name, target)| {
        matches!(
            read_value(RegHive::Hklm, subkey, name),
            Ok(Some(RegValue::DWord(current))) if current == target
        )
    })
}

fn clear_defender_admx_policies() -> Result<(), String> {
    for &(subkey, name, _) in DEFENDER_ADMX_POLICY_TARGETS {
        delete_value(RegHive::Hklm, subkey, name)?;
    }
    Ok(())
}

fn restore_defender_admx_policies(entries: &[RegSnapshotEntry]) -> Result<(), String> {
    if entries.is_empty() {
        return clear_defender_admx_policies();
    }
    for entry in entries {
        if entry.existed {
            if let Some(value) = &entry.value {
                write_value(entry.hive, &entry.subkey, &entry.name, value)?;
            }
        } else {
            delete_value(entry.hive, &entry.subkey, &entry.name)?;
        }
    }
    Ok(())
}

fn parse_defender_realtime_status(raw_output: &str, policy_persisted: bool) -> TweakStatus {
    let trimmed = raw_output.trim();
    if trimmed == "NO_DEFENDER" {
        return TweakStatus::NotApplicable("Windows Defender não está ativo".into());
    }
    let Some((disabled_str, total_str)) = trimmed.split_once('/') else {
        return TweakStatus::Error(format!("Resposta inesperada do Defender: {trimmed}"));
    };
    let disabled_count: usize = match disabled_str.parse() {
        Ok(value) => value,
        Err(_) => {
            return TweakStatus::Error(format!("Resposta inesperada do Defender: {trimmed}"))
        }
    };
    let total_count: usize = match total_str.parse() {
        Ok(value) if value > 0 => value,
        _ => return TweakStatus::Error(format!("Resposta inesperada do Defender: {trimmed}")),
    };

    let effective_disabled = disabled_count + usize::from(policy_persisted);
    let effective_total = total_count + 1;

    if effective_disabled >= effective_total {
        TweakStatus::Applied
    } else if effective_disabled == 0 {
        TweakStatus::NotApplied
    } else if disabled_count >= total_count && !policy_persisted {
        TweakStatus::Partial("Motores off (falta política ADMX persistente)".into())
    } else {
        TweakStatus::Partial(format!(
            "{effective_disabled}/{effective_total} motores/políticas desativados"
        ))
    }
}

fn format_defender_guard_error(guard_code: &str) -> Option<&'static str> {
    match guard_code {
        "GUARD_BOTH" => Some(
            "Proteção em tempo real e Proteção contra adulterações estão ATIVAS. Desligue ambas em Segurança do Windows > Proteção contra vírus e ameaças > Gerenciar configurações e tente novamente (o 01LowOS nunca burla essas travas nem dispara falsos-positivos de antivírus).",
        ),
        "GUARD_TAMPER" => Some(
            "Proteção contra adulterações (Tamper Protection) está ATIVA. Desligue manualmente em Segurança do Windows > Proteção contra vírus e ameaças > Gerenciar configurações e tente novamente.",
        ),
        "GUARD_REALTIME" => Some(
            "Proteção em tempo real está ATIVA (o Defender bloqueia comandos Set-MpPreference enquanto ela estiver ligada). Desligue manualmente 'Proteção em tempo real' na Segurança do Windows > Gerenciar configurações e tente novamente.",
        ),
        _ => None,
    }
}

pub struct DefenderRealtimeOffTweak {
    meta: TweakMeta,
}

impl DefenderRealtimeOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "sys.defender_realtime_off",
                name: "Windows Defender: Desativar Motores de Varredura e Nuvem (Opt-in / Risco Alto)",
                category: Category::SystemKernel,
                risk: RiskLevel::High,
                requires_reboot: false,
                requires_admin: true,
                description: "Desativa os motores oficiais do Microsoft Defender via Set-MpPreference e grava as políticas oficiais ADMX (HKLM\\SOFTWARE\\Policies\\Microsoft\\Windows Defender\\Real-Time Protection e Spynet) para impedir que o Windows religue a Proteção em tempo real e o monitoramento comportamental após alguns minutos ou reinício. ATENÇÃO: deixa o PC sem antivírus ativo e requer desativar manualmente 'Proteção em tempo real' e 'Proteção contra adulterações' em Segurança do Windows > Gerenciar configurações antes de aplicar (o 01LowOS verifica ambas as travas e nunca burla Tamper Protection nem PPL). Alternativa segura: 'sys.defender_game_exclusions' + 'sys.defender_scan_throttle'.",
                details: vec![
                    "Pré-requisito oficial: desativar 'Proteção em tempo real' e 'Proteção contra adulterações' na Segurança do Windows".into(),
                    "Verifica Get-MpComputerStatus (IsTamperProtected e RealTimeProtectionEnabled) antes de aplicar".into(),
                    r"Políticas ADMX: HKLM\SOFTWARE\Policies\Microsoft\Windows Defender\Real-Time Protection (DisableRealtimeMonitoring, DisableBehaviorMonitoring, DisableOnAccessProtection, DisableIOAVProtection, DisableScanOnRealtimeEnable = 1) e Spynet\SpynetReporting = 0".into(),
                    "Set-MpPreference: DisableBehaviorMonitoring, DisableIOAVProtection, DisableScriptScanning, DisableArchiveScanning, DisableBlockAtFirstSeen, DisableScanningNetworkFiles, DisableRemovableDriveScanning = $true e MAPSReporting = Disabled".into(),
                    "Reversão / Padrão Win: remove/restaura políticas ADMX primeiro e reativa todos os motores oficiais via Set-MpPreference".into(),
                ],
            },
        }
    }
}

impl Tweak for DefenderRealtimeOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::elevation::is_elevated() {
            return TweakStatus::NotApplicable("Requer Admin para verificar".into());
        }
        let script = r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') { Write-Output 'NO_DEFENDER'; exit 0 }
$pref = Get-MpPreference -ErrorAction Stop
$status = Get-MpComputerStatus -ErrorAction SilentlyContinue
$disabled = 0
$total = 8
$realtimeOff = [bool]$pref.DisableRealtimeMonitoring -or ($null -ne $status -and -not [bool]$status.RealTimeProtectionEnabled)
if ($realtimeOff) { $disabled++ }
if ([bool]$pref.DisableBehaviorMonitoring) { $disabled++ }
if ([bool]$pref.DisableIOAVProtection) { $disabled++ }
if ([bool]$pref.DisableScriptScanning) { $disabled++ }
if ([bool]$pref.DisableArchiveScanning) { $disabled++ }
if ([bool]$pref.DisableBlockAtFirstSeen) { $disabled++ }
if ([bool]$pref.DisableScanningNetworkFiles) { $disabled++ }
if ([int]$pref.MAPSReporting -eq 0) { $disabled++ }
if ($null -ne $pref.DisableIntrusionPreventionSystem) {
    $total++
    if ([bool]$pref.DisableIntrusionPreventionSystem) { $disabled++ }
}
Write-Output "$disabled/$total"
"#;
        match run_powershell_checked(script) {
            Ok(output) => {
                parse_defender_realtime_status(&output.stdout, are_defender_admx_policies_applied())
            }
            Err(error) => TweakStatus::Error(error),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let query = r#"
$wd = Get-Service WinDefend -ErrorAction SilentlyContinue
if (-not $wd -or $wd.Status -ne 'Running') { throw 'Windows Defender não está ativo neste sistema.' }
$status = Get-MpComputerStatus -ErrorAction Stop
$tamperOn = [bool]$status.IsTamperProtected
$realtimeOn = [bool]$status.RealTimeProtectionEnabled
if ($tamperOn -and $realtimeOn) { Write-Output 'GUARD_BOTH'; exit 0 }
if ($tamperOn) { Write-Output 'GUARD_TAMPER'; exit 0 }
if ($realtimeOn) { Write-Output 'GUARD_REALTIME'; exit 0 }
$pref = Get-MpPreference -ErrorAction Stop
$ipsVal = if ($null -ne $pref.DisableIntrusionPreventionSystem) { [bool]$pref.DisableIntrusionPreventionSystem } else { $null }
[pscustomobject]@{
    disable_realtime_monitoring         = [bool]$pref.DisableRealtimeMonitoring
    disable_behavior_monitoring         = [bool]$pref.DisableBehaviorMonitoring
    disable_ioav_protection             = [bool]$pref.DisableIOAVProtection
    disable_script_scanning             = [bool]$pref.DisableScriptScanning
    disable_archive_scanning            = [bool]$pref.DisableArchiveScanning
    disable_block_at_first_seen         = [bool]$pref.DisableBlockAtFirstSeen
    disable_removable_drive_scanning    = [bool]$pref.DisableRemovableDriveScanning
    disable_scanning_network_files      = [bool]$pref.DisableScanningNetworkFiles
    disable_intrusion_prevention_system = $ipsVal
    maps_reporting                      = [int]$pref.MAPSReporting
} | ConvertTo-Json -Compress
"#;
        let query_output = run_powershell_checked(query)?;
        let trimmed = query_output.stdout.trim();
        if let Some(guard_error) = format_defender_guard_error(trimmed) {
            return Err(guard_error.into());
        }
        let mut current_backup: DefenderRealtimeBackup =
            serde_json::from_str(trimmed).map_err(|error| error.to_string())?;
        let policy_snapshot = snapshot_defender_admx_policies()?;
        current_backup.policy_entries = policy_snapshot.clone();
        let backup_json =
            serde_json::to_value(&current_backup).map_err(|error| error.to_string())?;
        let (created_backup, _) =
            backups.save_or_merge_lists(self.meta.id, backup_json, |section, item| {
                format!(
                    "{section}|{}|{}|{}",
                    item["hive"].as_str().unwrap_or(""),
                    item["subkey"].as_str().unwrap_or("").to_ascii_lowercase(),
                    item["name"].as_str().unwrap_or("").to_ascii_lowercase(),
                )
            })?;

        // Grava as politicas oficiais ADMX (gpedit.msc) para impedir que o Windows 11
        // reative automaticamente Real-Time Protection e Behavior Monitoring apos alguns minutos.
        for &(subkey, name, target_value) in DEFENDER_ADMX_POLICY_TARGETS {
            if let Err(write_error) =
                write_value(RegHive::Hklm, subkey, name, &RegValue::DWord(target_value))
            {
                let _ = restore_defender_admx_policies(&policy_snapshot);
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(write_error);
            }
        }

        // A Protecao em tempo real ja foi desativada manualmente pelo usuario na UI oficial
        // da Seguranca do Windows; aplicamos somente os motores e protecoes em nuvem restantes.
        let apply_script = r#"
Set-MpPreference `
    -DisableBehaviorMonitoring $true `
    -DisableIOAVProtection $true `
    -DisableScriptScanning $true `
    -DisableArchiveScanning $true `
    -DisableBlockAtFirstSeen $true `
    -DisableRemovableDriveScanning $true `
    -DisableScanningNetworkFiles $true `
    -MAPSReporting Disabled `
    -ErrorAction Stop
$pref = Get-MpPreference -ErrorAction Stop
if ($null -ne $pref.DisableIntrusionPreventionSystem) {
    try { Set-MpPreference -DisableIntrusionPreventionSystem $true -ErrorAction Stop } catch {}
}
$verifyPref = Get-MpPreference -ErrorAction Stop
$verifyStatus = Get-MpComputerStatus -ErrorAction SilentlyContinue
$realtimeStillOn = ($null -ne $verifyStatus -and [bool]$verifyStatus.RealTimeProtectionEnabled) -and (-not [bool]$verifyPref.DisableRealtimeMonitoring)
if ($realtimeStillOn -or -not [bool]$verifyPref.DisableBehaviorMonitoring -or -not [bool]$verifyPref.DisableIOAVProtection) {
    throw 'O Windows manteve parte dos motores do Defender ativos (verifique se Proteção em tempo real e Proteção contra adulterações estão desligadas em Segurança do Windows).'
}
"#;
        if let Err(apply_error) = run_powershell_checked(apply_script) {
            let _ = restore_defender_admx_policies(&policy_snapshot);
            if created_backup {
                let _ = backups.remove(self.meta.id);
            }
            return Err(apply_error);
        }
        Ok("Motores, nuvem e políticas ADMX do Windows Defender desativados de forma persistente (reversível pelo backup).".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(record) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup do Windows Defender encontrado.".into());
        };
        let backup: DefenderRealtimeBackup =
            serde_json::from_value(record.data).map_err(|error| error.to_string())?;
        // Remove/restaura primeiro as politicas ADMX para que Set-MpPreference volte a ter efeito.
        restore_defender_admx_policies(&backup.policy_entries)?;
        let ps_bool = |flag: bool| if flag { "$true" } else { "$false" };
        let ips_line = match backup.disable_intrusion_prevention_system {
            Some(flag) => format!(
                "\ntry {{ Set-MpPreference -DisableIntrusionPreventionSystem {} -ErrorAction Stop }} catch {{}}",
                ps_bool(flag)
            ),
            None => String::new(),
        };
        // Reativa tambem DisableRealtimeMonitoring = $false porque o pre-requisito exigiu desligar
        // a Protecao em tempo real manualmente antes da captura do backup.
        let revert_script = format!(
            "Set-MpPreference -DisableRealtimeMonitoring $false -DisableBehaviorMonitoring {} -DisableIOAVProtection {} -DisableScriptScanning {} -DisableArchiveScanning {} -DisableBlockAtFirstSeen {} -DisableRemovableDriveScanning {} -DisableScanningNetworkFiles {} -MAPSReporting {} -ErrorAction Stop{ips_line}",
            ps_bool(backup.disable_behavior_monitoring),
            ps_bool(backup.disable_ioav_protection),
            ps_bool(backup.disable_script_scanning),
            ps_bool(backup.disable_archive_scanning),
            ps_bool(backup.disable_block_at_first_seen),
            ps_bool(backup.disable_removable_drive_scanning),
            ps_bool(backup.disable_scanning_network_files),
            backup.maps_reporting,
        );
        run_powershell_checked(&revert_script)?;
        backups.remove(self.meta.id)?;
        Ok("Políticas ADMX e motores do Windows Defender restaurados (reative também a 'Proteção contra adulterações' em Segurança do Windows se desejar).".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        clear_defender_admx_policies()?;
        let reset_script = r#"
Set-MpPreference `
    -DisableRealtimeMonitoring $false `
    -DisableBehaviorMonitoring $false `
    -DisableIOAVProtection $false `
    -DisableScriptScanning $false `
    -DisableArchiveScanning $false `
    -DisableBlockAtFirstSeen $false `
    -DisableScanningNetworkFiles $false `
    -MAPSReporting Advanced `
    -ErrorAction Stop
$pref = Get-MpPreference -ErrorAction SilentlyContinue
if ($null -ne $pref -and $null -ne $pref.DisableIntrusionPreventionSystem) {
    try { Set-MpPreference -DisableIntrusionPreventionSystem $false -ErrorAction Stop } catch {}
}
"#;
        run_powershell_checked(reset_script)?;
        Ok("Políticas ADMX limpas e motores/nuvem do Windows Defender reativados (padrão do Windows).".into())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BALANCED_OVERLAY_GUID, BEST_PERF_OVERLAY_GUID, ReservedStorageOffTweak, WinGuid,
    };

    #[test]
    fn format_reserved_storage_err_maps_0x800f0975_and_preserves_other_errors() {
        let pt = ReservedStorageOffTweak::format_reserved_storage_err(
            "PowerShell falhou (código 1): Set-WindowsReservedStorageState : Código do erro = 0x800f0975".into(),
        );
        assert!(pt.contains("0x800f0975"));
        assert!(pt.contains("Windows Update"));

        let other = ReservedStorageOffTweak::format_reserved_storage_err("Outro erro qualquer".into());
        assert_eq!(other, "Outro erro qualquer");
    }

    #[test]
    fn win_guid_roundtrip_works_for_overlay_guids() {
        assert_eq!(
            BEST_PERF_OVERLAY_GUID.to_uuid_string(),
            "ded574b5-45a0-4f42-8737-46345c09c238"
        );
        assert_eq!(
            WinGuid::parse("{DED574B5-45A0-4F42-8737-46345C09C238}"),
            Some(BEST_PERF_OVERLAY_GUID)
        );
        assert_eq!(
            BALANCED_OVERLAY_GUID.to_uuid_string(),
            "00000000-0000-0000-0000-000000000000"
        );
        assert_eq!(
            WinGuid::parse("00000000-0000-0000-0000-000000000000"),
            Some(BALANCED_OVERLAY_GUID)
        );
    }

    #[test]
    fn dns_backup_entry_accepts_null_static_ns_and_null_addresses() {
        let parsed: Vec<super::DnsBackupEntry> = serde_json::from_str(
            r#"[{"alias":"Ethernet","static_ns":null,"addresses":[null,"192.168.1.1"]},{"alias":"Wi-Fi","static_ns":"","addresses":null}]"#,
        )
        .expect("deserializacao DHCP DNS");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].alias, "Ethernet");
        assert_eq!(parsed[0].static_ns, "");
        assert_eq!(parsed[0].addresses, vec!["192.168.1.1"]);
        assert_eq!(parsed[1].addresses, Vec::<String>::new());
    }

    #[test]
    fn legacy_array_backups_parse_into_usb_and_nic_power_structs() {
        let legacy_json = serde_json::json!([
            {
                "hive": "Hklm",
                "subkey": "SYSTEM\\CurrentControlSet\\Enum\\USB\\ROOT_HUB30\\1\\Device Parameters\\WDF",
                "name": "IdleInWorkingState",
                "existed": true,
                "value": { "DWord": 1 },
                "use_backup_restore": true
            }
        ]);

        let usb_backup = super::parse_usb_hub_power_backup(legacy_json.clone())
            .expect("backup legado de hub USB");
        assert_eq!(usb_backup.registry_entries.len(), 1);
        assert!(usb_backup.wmi_entries.is_empty());

        let nic_backup = super::parse_nic_power_backup(legacy_json)
            .expect("backup legado de placa de rede");
        assert_eq!(nic_backup.registry_entries.len(), 1);
        assert!(nic_backup.wmi_entries.is_empty());
        assert!(nic_backup.selective_suspend_entries.is_empty());
    }

    #[test]
    fn structured_usb_and_nic_power_backups_roundtrip() {
        let usb_json = serde_json::json!({
            "registry_entries": [],
            "wmi_entries": [
                { "instance_name": "USB\\VID_1532&PID_00C1\\1_0", "enabled": true }
            ]
        });
        let usb_backup = super::parse_usb_hub_power_backup(usb_json)
            .expect("backup estruturado USB");
        assert_eq!(usb_backup.wmi_entries.len(), 1);
        assert!(usb_backup.wmi_entries[0].enabled);

        let nic_json = serde_json::json!({
            "registry_entries": [],
            "wmi_entries": [
                { "instance_name": "PCI\\VEN_8086&DEV_125C\\1_0", "enabled": true }
            ],
            "selective_suspend_entries": [
                { "adapter_name": "Ethernet", "selective_suspend": "Enabled" }
            ]
        });
        let nic_backup = super::parse_nic_power_backup(nic_json)
            .expect("backup estruturado NIC");
        assert_eq!(nic_backup.wmi_entries.len(), 1);
        assert_eq!(nic_backup.selective_suspend_entries.len(), 1);
        assert_eq!(
            nic_backup.selective_suspend_entries[0].selective_suspend,
            "Enabled"
        );
    }

    #[test]
    fn defender_realtime_status_parser_distinguishes_all_states() {
        assert_eq!(
            super::parse_defender_realtime_status("8/8", true),
            crate::tweaks::TweakStatus::Applied
        );
        assert_eq!(
            super::parse_defender_realtime_status("9/9", true),
            crate::tweaks::TweakStatus::Applied
        );
        assert!(matches!(
            super::parse_defender_realtime_status("8/8", false),
            crate::tweaks::TweakStatus::Partial(_)
        ));
        assert_eq!(
            super::parse_defender_realtime_status("0/8", false),
            crate::tweaks::TweakStatus::NotApplied
        );
        assert!(matches!(
            super::parse_defender_realtime_status("3/8", false),
            crate::tweaks::TweakStatus::Partial(_)
        ));
        assert!(matches!(
            super::parse_defender_realtime_status("NO_DEFENDER", false),
            crate::tweaks::TweakStatus::NotApplicable(_)
        ));

        let parsed_backup: super::DefenderRealtimeBackup = serde_json::from_str(
            r#"{"disable_realtime_monitoring":false,"disable_behavior_monitoring":false,"disable_ioav_protection":false,"disable_intrusion_prevention_system":null,"maps_reporting":2}"#,
        )
        .expect("deserializacao backup Defender legado sem policy_entries");
        assert_eq!(parsed_backup.maps_reporting, 2);
        assert_eq!(parsed_backup.disable_intrusion_prevention_system, None);
        assert!(parsed_backup.policy_entries.is_empty());

        assert!(super::format_defender_guard_error("GUARD_BOTH")
            .unwrap()
            .contains("tempo real"));
        assert!(super::format_defender_guard_error("GUARD_TAMPER")
            .unwrap()
            .contains("Tamper Protection"));
        assert!(super::format_defender_guard_error("GUARD_REALTIME")
            .unwrap()
            .contains("Proteção em tempo real"));
        assert!(super::format_defender_guard_error("{\"ok\":true}").is_none());

        let temp_dir = std::env::temp_dir().join(format!(
            "01lowos_defender_backup_merge_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let store = crate::sys::backup::BackupStore::with_dir(temp_dir.clone());
        store
            .save_if_absent(
                "sys.defender_realtime_off",
                serde_json::json!({
                    "disable_realtime_monitoring": false,
                    "disable_behavior_monitoring": false,
                    "maps_reporting": 2
                }),
            )
            .expect("salvar backup legado");
        let incoming = serde_json::json!({
            "disable_realtime_monitoring": true,
            "disable_behavior_monitoring": true,
            "maps_reporting": 0,
            "policy_entries": [{
                "hive": "Hklm",
                "subkey": super::DEFENDER_ADMX_REALTIME_POLICY_KEY,
                "name": "DisableRealtimeMonitoring",
                "existed": false,
                "value": null,
                "use_backup_restore": false
            }]
        });
        let (created_now, added) = store
            .save_or_merge_lists("sys.defender_realtime_off", incoming, |section, item| {
                format!(
                    "{section}|{}|{}|{}",
                    item["hive"].as_str().unwrap_or(""),
                    item["subkey"].as_str().unwrap_or("").to_ascii_lowercase(),
                    item["name"].as_str().unwrap_or("").to_ascii_lowercase(),
                )
            })
            .expect("mesclar policy_entries");
        assert!(!created_now);
        assert_eq!(added, 1);
        let merged_record = store
            .load("sys.defender_realtime_off")
            .expect("ler backup")
            .expect("registro existe");
        let merged: super::DefenderRealtimeBackup =
            serde_json::from_value(merged_record.data).expect("parse backup mesclado");
        assert_eq!(merged.maps_reporting, 2);
        assert!(!merged.disable_behavior_monitoring);
        assert_eq!(merged.policy_entries.len(), 1);
        assert!(!merged.policy_entries[0].existed);
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
