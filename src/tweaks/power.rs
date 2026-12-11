use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::sys::backup::BackupStore;
use crate::sys::cmd::{run_hidden_checked, run_powershell_checked};
use crate::sys::registry::{read_value, RegHive, RegValue};
use crate::tweaks::{Category, RiskLevel, Tweak, TweakMeta, TweakStatus};

const BALANCED_GUID: &str = "381b4222-f694-41f0-9685-ff5bb260df2e";
const HIGH_PERF_GUID: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const PLAN_DISPLAY_NAME: &str = "01LowOS - perfil corrigido";

const SUB_CPU: &str = "54533251-82be-4824-96c1-47b60b740d00";
const SUB_DISK: &str = "0012ee47-9041-4b5d-9b77-535fba8b1442";
const SUB_USB: &str = "2a737441-1930-4402-8d77-b2bebba308a3";
const SUB_SLEEP: &str = "238c9fa8-0aad-41ed-83f4-97be242c8f20";
const SUB_PCIE: &str = "501a4d13-42af-4429-9fd1-a8218c268e20";
const SUB_BUTTON: &str = "4f971e89-eebd-4455-a8de-9e59040e7347";
const SUB_VIDEO: &str = "7516b95f-f776-4464-8c53-06167f40cc99";
const SUB_WIRELESS: &str = "19cbb8fa-5279-450e-9fac-8a3d5fedd0c1";

#[derive(Clone, Copy)]
struct PowerSettingDef {
    name: &'static str,
    subgroup: &'static str,
    setting: &'static str,
    value: u32,
}

const POWER_SETTINGS: &[PowerSettingDef] = &[
    PowerSettingDef { name: "CPMINCORES", subgroup: SUB_CPU, setting: "0cc5b647-c1df-4637-891a-dec35c318583", value: 100 },
    PowerSettingDef { name: "CPMAXCORES", subgroup: SUB_CPU, setting: "ea062031-0e34-4ff1-9b6d-eb1059334028", value: 100 },
    PowerSettingDef { name: "PERFEPP", subgroup: SUB_CPU, setting: "36687f9e-e3a5-4dbf-b1dc-15eb381c6863", value: 0 },
    PowerSettingDef { name: "IDLEDISABLE", subgroup: SUB_CPU, setting: "5d76a2ca-e8c0-402f-a133-2158492d58ad", value: 0 },
    PowerSettingDef { name: "PROCTHROTTLEMIN", subgroup: SUB_CPU, setting: "893dee8e-2bef-41e0-89c6-b55d0929964c", value: 100 },
    PowerSettingDef { name: "PROCTHROTTLEMAX", subgroup: SUB_CPU, setting: "bc5038f7-23e0-4960-96da-33abaf5935ec", value: 100 },
    PowerSettingDef { name: "PERFBOOSTMODE", subgroup: SUB_CPU, setting: "be337238-0d82-4146-a960-4f3749d470c7", value: 2 },
    PowerSettingDef { name: "ASPM", subgroup: SUB_PCIE, setting: "ee12f906-d277-404b-b6da-e5fa1a576df5", value: 0 },
    PowerSettingDef { name: "USBSELECTIVE", subgroup: SUB_USB, setting: "48e6b7a6-50f5-4782-a5d4-53bb8f07e226", value: 0 },
    PowerSettingDef { name: "USB3LPM", subgroup: SUB_USB, setting: "d4e98f31-5ffe-4ce1-be31-1b38b384c009", value: 0 },
    PowerSettingDef { name: "NVMEIDLETIMEOUT", subgroup: SUB_DISK, setting: "d639518a-e56d-4345-8af2-b9f32fb26109", value: 0 },
    PowerSettingDef { name: "NVMELATENCYTOLERANCE", subgroup: SUB_DISK, setting: "fc95af4d-40e7-4b6d-835a-56d131dbc80e", value: 0 },
    PowerSettingDef { name: "DISKIDLE", subgroup: SUB_DISK, setting: "6738e2c4-e8a5-4a42-b16a-e040e769756e", value: 0 },
    PowerSettingDef { name: "STANDBYIDLE", subgroup: SUB_SLEEP, setting: "29f6c1db-86da-48c5-9fdb-f2b67b1f44da", value: 0 },
    PowerSettingDef { name: "HIBERNATEIDLE", subgroup: SUB_SLEEP, setting: "9d7815a6-7ee4-497e-8888-515a05f02364", value: 0 },
    PowerSettingDef { name: "HYBRIDSLEEP", subgroup: SUB_SLEEP, setting: "94ac6d29-73ce-41a6-809f-6363ba21b47e", value: 0 },
    PowerSettingDef { name: "RTCWAKE", subgroup: SUB_SLEEP, setting: "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d", value: 0 },
    PowerSettingDef { name: "UNATTENDSLEEP", subgroup: SUB_SLEEP, setting: "7bc4a2f9-d8fc-4469-b07b-33eb785aaca0", value: 0 },
    PowerSettingDef { name: "SBUTTONACTION", subgroup: SUB_BUTTON, setting: "96996bc0-ad50-47ec-923b-6f41874dd9eb", value: 0 },
    PowerSettingDef { name: "VIDEOIDLE", subgroup: SUB_VIDEO, setting: "3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e", value: 0 },
];

const EXTRA_POWER_SETTINGS: &[PowerSettingDef] = &[
    PowerSettingDef { name: "PERFINCPOL", subgroup: SUB_CPU, setting: "465e1f50-b610-473a-ab58-00d1077dc418", value: 2 },
    PowerSettingDef { name: "PROCAUTONOMOUS", subgroup: SUB_CPU, setting: "8baa4a8a-14c6-4451-8e8b-14bdbd197537", value: 1 },
    PowerSettingDef { name: "CPMINCORES1", subgroup: SUB_CPU, setting: "0cc5b647-c1df-4637-891a-dec35c318584", value: 100 },
    PowerSettingDef { name: "CPMAXCORES1", subgroup: SUB_CPU, setting: "ea062031-0e34-4ff1-9b6d-eb1059334029", value: 100 },
    PowerSettingDef { name: "PERFEPP1", subgroup: SUB_CPU, setting: "36687f9e-e3a5-4dbf-b1dc-15eb381c6864", value: 0 },
    PowerSettingDef { name: "PROCTHROTTLEMIN1", subgroup: SUB_CPU, setting: "893dee8e-2bef-41e0-89c6-b55d0929964d", value: 100 },
    PowerSettingDef { name: "PROCTHROTTLEMAX1", subgroup: SUB_CPU, setting: "bc5038f7-23e0-4960-96da-33abaf5935ed", value: 100 },
    PowerSettingDef { name: "PERFINCPOL1", subgroup: SUB_CPU, setting: "465e1f50-b610-473a-ab58-00d1077dc419", value: 2 },
    PowerSettingDef { name: "NVMEIDLETIMEOUT2", subgroup: SUB_DISK, setting: "d3d55efd-c1ff-424e-9dc3-441be7833010", value: 0 },
    PowerSettingDef { name: "NVMELATENCYTOLERANCE2", subgroup: SUB_DISK, setting: "dbc9e238-6de9-49e3-92cd-8c2b4946b472", value: 0 },
    PowerSettingDef { name: "NVMENOPPME", subgroup: SUB_DISK, setting: "fc7372b6-ab2d-43ee-8797-15e9841f2cca", value: 0 },
    PowerSettingDef { name: "AHCI_HIPM_DIPM", subgroup: SUB_DISK, setting: "0b2d69d7-a2a1-449c-9680-f91c70521c60", value: 0 },
    PowerSettingDef { name: "AHCI_ADAPTIVE", subgroup: SUB_DISK, setting: "dab60367-53fe-4fbc-825e-521d069d2456", value: 0 },
    PowerSettingDef { name: "WIRELESS_POWER", subgroup: SUB_WIRELESS, setting: "12bbebe6-58d6-4636-95bb-3217ef867c1a", value: 0 },
];

const BALANCED_IO_PRIMARY_SETTINGS: &[PowerSettingDef] = &[
    PowerSettingDef { name: "ASPM", subgroup: SUB_PCIE, setting: "ee12f906-d277-404b-b6da-e5fa1a576df5", value: 0 },
    PowerSettingDef { name: "USBSELECTIVE", subgroup: SUB_USB, setting: "48e6b7a6-50f5-4782-a5d4-53bb8f07e226", value: 0 },
    PowerSettingDef { name: "USB3LPM", subgroup: SUB_USB, setting: "d4e98f31-5ffe-4ce1-be31-1b38b384c009", value: 0 },
    PowerSettingDef { name: "NVMEIDLETIMEOUT", subgroup: SUB_DISK, setting: "d639518a-e56d-4345-8af2-b9f32fb26109", value: 0 },
    PowerSettingDef { name: "NVMELATENCYTOLERANCE", subgroup: SUB_DISK, setting: "fc95af4d-40e7-4b6d-835a-56d131dbc80e", value: 0 },
    PowerSettingDef { name: "DISKIDLE", subgroup: SUB_DISK, setting: "6738e2c4-e8a5-4a42-b16a-e040e769756e", value: 0 },
    PowerSettingDef { name: "STANDBYIDLE", subgroup: SUB_SLEEP, setting: "29f6c1db-86da-48c5-9fdb-f2b67b1f44da", value: 0 },
    PowerSettingDef { name: "HIBERNATEIDLE", subgroup: SUB_SLEEP, setting: "9d7815a6-7ee4-497e-8888-515a05f02364", value: 0 },
    PowerSettingDef { name: "HYBRIDSLEEP", subgroup: SUB_SLEEP, setting: "94ac6d29-73ce-41a6-809f-6363ba21b47e", value: 0 },
    PowerSettingDef { name: "RTCWAKE", subgroup: SUB_SLEEP, setting: "bd3b718a-0680-4d9d-8ab2-e1d2b4ac806d", value: 0 },
    PowerSettingDef { name: "VIDEOIDLE", subgroup: SUB_VIDEO, setting: "3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e", value: 0 },
];

const BALANCED_IO_EXTRA_SETTINGS: &[PowerSettingDef] = &[
    PowerSettingDef { name: "NVMEIDLETIMEOUT2", subgroup: SUB_DISK, setting: "d3d55efd-c1ff-424e-9dc3-441be7833010", value: 0 },
    PowerSettingDef { name: "NVMELATENCYTOLERANCE2", subgroup: SUB_DISK, setting: "dbc9e238-6de9-49e3-92cd-8c2b4946b472", value: 0 },
    PowerSettingDef { name: "NVMENOPPME", subgroup: SUB_DISK, setting: "fc7372b6-ab2d-43ee-8797-15e9841f2cca", value: 0 },
    PowerSettingDef { name: "AHCI_HIPM_DIPM", subgroup: SUB_DISK, setting: "0b2d69d7-a2a1-449c-9680-f91c70521c60", value: 0 },
    PowerSettingDef { name: "AHCI_ADAPTIVE", subgroup: SUB_DISK, setting: "dab60367-53fe-4fbc-825e-521d069d2456", value: 0 },
    PowerSettingDef { name: "WIRELESS_POWER", subgroup: SUB_WIRELESS, setting: "12bbebe6-58d6-4636-95bb-3217ef867c1a", value: 0 },
];

pub fn extract_guid(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    if bytes.len() < 36 {
        return None;
    }
    for i in 0..=bytes.len() - 36 {
        let slice = &bytes[i..i + 36];
        let valid = slice.iter().enumerate().all(|(idx, &b)| match idx {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
        if valid {
            return Some(String::from_utf8_lossy(slice).to_ascii_lowercase());
        }
    }
    None
}

fn generate_guid() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0x1234_5678_9abc_def0);
    let pid = std::process::id() as u128;
    let mut v = nanos ^ (pid << 64) ^ 0x4F1B_BC23_9A47_D109_u128;
    v = v.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
    let b = v.to_be_bytes();
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-4{:01x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3],
        b[4], b[5],
        b[6] & 0x0f, b[7],
        (b[8] & 0x3f) | 0x80, b[9],
        b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

#[derive(Debug, Serialize, Deserialize)]
struct PowerPlanBackup {
    original_plan: String,
    new_plan: String,
    created_plan: bool,
    pow_file: String,
}

pub struct PowerPlanTweak {
    meta: TweakMeta,
}

impl PowerPlanTweak {
    pub fn new() -> Self {
        let mut details: Vec<String> = POWER_SETTINGS
            .iter()
            .map(|s| format!("{} = {}", s.name, s.value))
            .collect();
        for s in EXTRA_POWER_SETTINGS {
            details.push(format!("{} = {} (opcional/se suportado)", s.name, s.value));
        }
        details.insert(0, format!("Plano clonado: '{PLAN_DISPLAY_NAME}'"));
        Self {
            meta: TweakMeta {
                id: "power.plan_01lowos",
                name: "Plano de Energia Customizado 01LowOS (opcional, desativa Power Mode Overlay)",
                category: Category::Power,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: true,
                description: "Clona o plano Alto Desempenho com parametros fixos de CPU e I/O. Opcional (fora do Preset Seguro): no Windows 11, planos customizados desativam o Power Mode Overlay ('Melhor desempenho') do plano Equilibrado. Em CPUs Ryzen X3D Dual-CCD (7900X3D/7950X3D/9900X3D/9950X3D), preserva automaticamente o core parking (CPMINCORES=0) para nao prejudicar o 3D V-Cache.",
                details,
            },
        }
    }

    fn effective_primary_settings() -> Vec<PowerSettingDef> {
        let dual_ccd_x3d = crate::sys::cpu::is_dual_ccd_amd_x3d();
        POWER_SETTINGS
            .iter()
            .copied()
            .map(|mut definition| {
                if dual_ccd_x3d {
                    if definition.name == "CPMINCORES" {
                        definition.value = 0;
                    } else if definition.name == "PROCTHROTTLEMIN" {
                        definition.value = 5;
                    }
                }
                definition
            })
            .collect()
    }

    fn find_existing_plan_guid() -> Option<String> {
        let out = run_hidden_checked("powercfg.exe", &["/list"], &[0]).ok()?;
        let target_low = PLAN_DISPLAY_NAME.to_ascii_lowercase();
        for line in out.stdout.lines() {
            if line.to_ascii_lowercase().contains(&target_low) {
                if let Some(guid) = extract_guid(line) {
                    return Some(guid);
                }
            }
        }
        None
    }

    pub fn get_active_scheme_line() -> Result<(String, String), String> {
        let out = run_hidden_checked("powercfg.exe", &["/getactivescheme"], &[0])?;
        let text = out.stdout.trim().to_string();
        let guid = extract_guid(&text)
            .ok_or_else(|| format!("Não foi possível identificar o GUID do plano ativo: {text}"))?;
        Ok((guid, text))
    }

    fn read_ac_index(scheme_guid: &str, subgroup: &str, setting: &str) -> Option<u32> {
        let subkey = format!(
            r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes\{scheme_guid}\{subgroup}\{setting}"
        );
        match read_value(RegHive::Hklm, &subkey, "ACSettingIndex") {
            Ok(Some(RegValue::DWord(v))) => Some(v),
            _ => None,
        }
    }
}

impl Tweak for PowerPlanTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let (guid, line) = match Self::get_active_scheme_line() {
            Ok(v) => v,
            Err(e) => return TweakStatus::Error(e),
        };
        if !line
            .to_ascii_lowercase()
            .contains(&PLAN_DISPLAY_NAME.to_ascii_lowercase())
        {
            return TweakStatus::NotApplied;
        }
        let primary_settings = Self::effective_primary_settings();
        let ok_count = primary_settings
            .iter()
            .filter(|s| Self::read_ac_index(&guid, s.subgroup, s.setting) == Some(s.value))
            .count();
        if ok_count == primary_settings.len() {
            TweakStatus::Applied
        } else {
            TweakStatus::Partial(format!("{ok_count}/{} parametros", primary_settings.len()))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let (old_active, line) = Self::get_active_scheme_line()?;
        let active_is_ours = line
            .to_ascii_lowercase()
            .contains(&PLAN_DISPLAY_NAME.to_ascii_lowercase());
        let existing_inactive = if active_is_ours {
            None
        } else {
            Self::find_existing_plan_guid()
        };

        let new_plan = if active_is_ours {
            old_active.clone()
        } else if let Some(ref existing) = existing_inactive {
            existing.clone()
        } else {
            generate_guid()
        };
        let revert_target = if active_is_ours {
            BALANCED_GUID.to_string()
        } else {
            old_active.clone()
        };

        let pow_path = backups.extra_file_path(self.meta.id, "pow");
        if !backups.exists(self.meta.id) {
            if let Some(parent) = pow_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Falha ao criar pasta de backup: {e}"))?;
            }
            let pow_str = pow_path.to_string_lossy().to_string();
            run_hidden_checked("powercfg.exe", &["/export", &pow_str, &revert_target], &[0])?;
        }

        let mut created_plan = false;
        if !active_is_ours && existing_inactive.is_none() {
            let list_out = run_hidden_checked("powercfg.exe", &["/list"], &[0])?;
            let base_plan = if list_out
                .stdout
                .to_ascii_lowercase()
                .contains(HIGH_PERF_GUID)
            {
                HIGH_PERF_GUID
            } else {
                &old_active
            };
            run_hidden_checked(
                "powercfg.exe",
                &["/duplicatescheme", base_plan, &new_plan],
                &[0],
            )?;
            created_plan = true;
            run_hidden_checked(
                "powercfg.exe",
                &["/changename", &new_plan, PLAN_DISPLAY_NAME],
                &[0],
            )?;
        }

        let backup_payload = serde_json::to_value(&PowerPlanBackup {
            original_plan: revert_target.clone(),
            new_plan: new_plan.clone(),
            created_plan,
            pow_file: pow_path.to_string_lossy().to_string(),
        })
        .map_err(|e| format!("Falha ao serializar backup do plano: {e}"))?;
        let created_backup = backups.save_if_absent(self.meta.id, backup_payload)?;

        let primary_settings = Self::effective_primary_settings();
        for s in &primary_settings {
            let val_str = s.value.to_string();
            if let Err(e) = run_hidden_checked(
                "powercfg.exe",
                &["/setacvalueindex", &new_plan, s.subgroup, s.setting, &val_str],
                &[0],
            ) {
                if created_plan {
                    let _ = run_hidden_checked("powercfg.exe", &["/delete", &new_plan], &[0]);
                }
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(e);
            }
            if Self::read_ac_index(&new_plan, s.subgroup, s.setting) != Some(s.value) {
                if created_plan {
                    let _ = run_hidden_checked("powercfg.exe", &["/delete", &new_plan], &[0]);
                }
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(format!("Falha na verificação de {}", s.name));
            }
        }

        let mut extra_ok = 0usize;
        for s in EXTRA_POWER_SETTINGS {
            let val_str = s.value.to_string();
            if run_hidden_checked(
                "powercfg.exe",
                &["/setacvalueindex", &new_plan, s.subgroup, s.setting, &val_str],
                &[0],
            )
            .is_ok()
            {
                extra_ok += 1;
            }
        }

        run_hidden_checked("powercfg.exe", &["/setactive", &new_plan], &[0])?;
        let (verify_guid, _) = Self::get_active_scheme_line()?;
        if verify_guid != new_plan {
            return Err("O novo plano de energia não ficou ativo.".into());
        }

        Ok(format!(
            "Plano '{PLAN_DISPLAY_NAME}' ({new_plan}) ativo com {} ajustes principais + {extra_ok}/{} extras.",
            primary_settings.len(),
            EXTRA_POWER_SETTINGS.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup encontrado para o plano de energia.".into());
        };
        let bk: PowerPlanBackup = serde_json::from_value(rec.data)
            .map_err(|e| format!("Backup do plano inválido: {e}"))?;

        let target = if run_hidden_checked("powercfg.exe", &["/list"], &[0])
            .map(|o| o.stdout.to_ascii_lowercase().contains(&bk.original_plan))
            .unwrap_or(false)
        {
            bk.original_plan.clone()
        } else {
            BALANCED_GUID.to_string()
        };

        run_hidden_checked("powercfg.exe", &["/setactive", &target], &[0])?;
        if bk.created_plan && bk.new_plan != target {
            let _ = run_hidden_checked("powercfg.exe", &["/delete", &bk.new_plan], &[0]);
        }
        let pow = std::path::Path::new(&bk.pow_file);
        if pow.exists() {
            let _ = std::fs::remove_file(pow);
        }
        backups.remove(self.meta.id)?;
        Ok(format!("Plano original restaurado ({target})."))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_hidden_checked("powercfg.exe", &["/setactive", BALANCED_GUID], &[0])?;
        Ok(format!("Plano Equilibrado padrão ativado ({BALANCED_GUID})."))
    }
}

pub struct DeviceWakeTweak {
    meta: TweakMeta,
}

impl DeviceWakeTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.device_wake_off",
                name: "Desativar Wake-up de dispositivos (mantém Mouse/Teclado)",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Remove permissão de acordar o PC de dispositivos de rede/áudio/outros via powercfg, mantendo mouse e teclado intactos.",
                details: vec![
                    "Consulta powercfg /devicequery wake_armed".into(),
                    "Preserva dispositivos das classes Mouse e Keyboard".into(),
                    "Executa powercfg /devicedisablewake nos demais".into(),
                ],
            },
        }
    }

    fn strip_powercfg_numeric_suffix(device_name: &str) -> &str {
        let trimmed = device_name.trim();
        if let Some(open_paren) = trimmed.rfind(" (") {
            let suffix = &trimmed[open_paren + 2..];
            if let Some(digits) = suffix.strip_suffix(')') {
                if !digits.is_empty() && digits.chars().all(|character| character.is_ascii_digit())
                {
                    return trimmed[..open_paren].trim();
                }
            }
        }
        trimmed
    }

    fn is_mouse_or_keyboard_wake_name(device_name: &str, kept_friendly_names: &[String]) -> bool {
        let base_name = Self::strip_powercfg_numeric_suffix(device_name);
        if kept_friendly_names
            .iter()
            .any(|kept| kept.eq_ignore_ascii_case(base_name) || kept.eq_ignore_ascii_case(device_name.trim()))
        {
            return true;
        }
        let lowercase_base = base_name.to_ascii_lowercase();
        lowercase_base.contains("mouse")
            || lowercase_base.contains("teclado")
            || lowercase_base.contains("keyboard")
    }

    fn query_non_hid_wake_devices() -> Result<Vec<String>, String> {
        let script = r#"
$keep = @(Get-PnpDevice -PresentOnly -Class Mouse,Keyboard -ErrorAction SilentlyContinue | ForEach-Object { $_.FriendlyName } | Where-Object { $_ })
$armed = @(& powercfg.exe /devicequery wake_armed | ForEach-Object { $_.Trim() } | Where-Object {
    $_ -and $_ -ne 'NONE' -and $_ -ne 'NENHUM'
})
[pscustomobject]@{ keep = @($keep); armed = @($armed) } | ConvertTo-Json -Depth 3 -Compress
"#;
        let out = run_powershell_checked(script)?;
        let raw_output = out.stdout.trim();
        if raw_output.is_empty() {
            return Ok(Vec::new());
        }
        #[derive(Deserialize)]
        struct WakeQueryPayload {
            #[serde(default)]
            keep: Vec<String>,
            #[serde(default)]
            armed: Vec<String>,
        }
        let payload: WakeQueryPayload = serde_json::from_str(raw_output)
            .map_err(|error| format!("Falha ao interpretar wake_armed: {error}"))?;
        Ok(payload
            .armed
            .into_iter()
            .filter(|device_name| !Self::is_mouse_or_keyboard_wake_name(device_name, &payload.keep))
            .collect())
    }
}

impl Tweak for DeviceWakeTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        match Self::query_non_hid_wake_devices() {
            Ok(list) if list.is_empty() => TweakStatus::Applied,
            Ok(_) => TweakStatus::NotApplied,
            Err(e) => TweakStatus::Error(e),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let devices = Self::query_non_hid_wake_devices()?;
        if devices.is_empty() {
            return Ok("Nenhum dispositivo extra com wake armado.".into());
        }
        let json = serde_json::to_value(&devices)
            .map_err(|e| format!("Falha ao serializar wake: {e}"))?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        let mut errs = Vec::new();
        for d in &devices {
            if let Err(e) = run_hidden_checked("powercfg.exe", &["/devicedisablewake", d], &[0]) {
                errs.push(e);
            }
        }
        if errs.is_empty() {
            Ok(format!(
                "Wake desativado em {} dispositivo(s): {}",
                devices.len(),
                devices.join(", ")
            ))
        } else {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            Err(errs.join("; "))
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de dispositivos wake encontrado.".into());
        };
        let devices: Vec<String> = serde_json::from_value(rec.data)
            .map_err(|e| format!("Backup de wake inválido: {e}"))?;
        let mut errs = Vec::new();
        for d in &devices {
            if let Err(e) = run_hidden_checked("powercfg.exe", &["/deviceenablewake", d], &[0]) {
                errs.push(e);
            }
        }
        if errs.is_empty() {
            backups.remove(self.meta.id)?;
            Ok(format!(
                "Wake restaurado em {} dispositivo(s).",
                devices.len()
            ))
        } else {
            Err(errs.join("; "))
        }
    }
}

pub struct HiberfilOffTweak {
    meta: TweakMeta,
}

impl HiberfilOffTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.hiberfil_off",
                name: "Hibernação: Remover hiberfil.sys via powercfg /h off (libera 12–24 GB no SSD)",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Executa powercfg /h off para remover definitivamente o arquivo C:\\hiberfil.sys (economizando 12–24 GB no SSD/NVMe) e garantir boot frio limpo. Atenção: o modo Hibernar fica indisponível até reverter (powercfg /h on).",
                details: vec![
                    r"powercfg.exe /h off (remove %SystemDrive%\hiberfil.sys)".into(),
                    "Reversão: powercfg.exe /h on".into(),
                ],
            },
        }
    }

    fn hiberfil_path() -> PathBuf {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_string());
        PathBuf::from(format!(r"{drive}\hiberfil.sys"))
    }

    fn is_hibernate_enabled_reg() -> bool {
        let h = read_value(
            RegHive::Hklm,
            r"SYSTEM\CurrentControlSet\Control\Power",
            "HibernateEnabled",
        );
        if let Ok(Some(RegValue::DWord(v))) = h {
            return v != 0;
        }
        matches!(
            read_value(
                RegHive::Hklm,
                r"SYSTEM\CurrentControlSet\Control\Power",
                "HibernateEnabledDefault",
            ),
            Ok(Some(RegValue::DWord(1)))
        )
    }
}

impl Tweak for HiberfilOffTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let exists = Self::hiberfil_path().exists();
        let enabled = Self::is_hibernate_enabled_reg();
        if !exists && !enabled {
            TweakStatus::Applied
        } else if !enabled && exists {
            TweakStatus::Partial(
                "Hibernação desativada, mas hiberfil.sys ainda existe no disco (reaplique ou reinicie)".into(),
            )
        } else {
            TweakStatus::NotApplied
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let was_enabled = Self::is_hibernate_enabled_reg() || Self::hiberfil_path().exists();
        let json = serde_json::json!({ "was_enabled": was_enabled });
        let created = backups.save_if_absent(self.meta.id, json)?;
        if let Err(e) = run_hidden_checked("powercfg.exe", &["/h", "off"], &[0]) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }

        // Quando HibernateEnabled ja estava 0 no registro mas C:\hiberfil.sys ficou orfao no disco,
        // `powercfg /h off` sozinho sai com 0 sem apagar o arquivo. Alternar `on -> off` faz o kernel
        // reassumir e remover o arquivo com seguranca.
        if Self::hiberfil_path().exists() {
            let enabled_temp = run_hidden_checked("powercfg.exe", &["/h", "on"], &[0]).is_ok();
            let second_off = run_hidden_checked("powercfg.exe", &["/h", "off"], &[0]);
            if enabled_temp {
                if let Err(e) = second_off {
                    if created {
                        let _ = backups.remove(self.meta.id);
                    }
                    return Err(e);
                }
            }
        }

        if Self::hiberfil_path().exists() {
            Ok(
                "Hibernação desativada; hiberfil.sys está em uso e será removido no próximo reinício."
                    .into(),
            )
        } else {
            Ok("Hibernação desativada e hiberfil.sys removido (powercfg /h off).".into())
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de hibernação encontrado.".into());
        };
        let was_enabled = rec.data["was_enabled"]
            .as_bool()
            .or_else(|| rec.data["existed"].as_bool())
            .unwrap_or(true);
        if was_enabled {
            run_hidden_checked("powercfg.exe", &["/h", "on"], &[0])?;
        }
        backups.remove(self.meta.id)?;
        Ok("Hibernação restaurada ao estado original.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        run_hidden_checked("powercfg.exe", &["/h", "on"], &[0])?;
        Ok("Hibernação reativada (powercfg /h on).".into())
    }
}

const SCHEDPOLICY_GUID: &str = "93b8b6dc-0698-4d1c-9ee4-0644e900c85d";
const SHORTSCHEDPOLICY_GUID: &str = "bae08b81-2d5e-4688-ad6a-13243356654b";

#[derive(Debug, Serialize, Deserialize)]
struct HybridCpuBackup {
    scheme: String,
    sched_policy: Option<u32>,
    short_sched_policy: Option<u32>,
}

pub struct HybridCpuPcoreTweak {
    meta: TweakMeta,
}

impl HybridCpuPcoreTweak {
    pub fn new() -> Self {
        Self {
            meta: TweakMeta {
                id: "power.cpu_hybrid_pcore",
                name: "CPU Híbrida Intel (P+E Cores): Preferir P-Cores no agendador (SCHEDPOLICY=2)",
                category: Category::Power,
                risk: RiskLevel::Medium,
                requires_reboot: false,
                requires_admin: true,
                description: "Em CPUs híbridas (Intel 12ª–14ª/Core Ultra com P-cores e E-cores), define SCHEDPOLICY=2 e SHORTSCHEDPOLICY=2 (Preferir processadores com desempenho) no plano ativo, evitando que threads de jogos caiam em E-cores. Marca como N/A em CPUs homogêneas (AMD Ryzen).",
                details: vec![
                    format!("powercfg /setacvalueindex SCHEME_CURRENT SUB_CPU {SCHEDPOLICY_GUID} 2 (SCHEDPOLICY)"),
                    format!("powercfg /setacvalueindex SCHEME_CURRENT SUB_CPU {SHORTSCHEDPOLICY_GUID} 2 (SHORTSCHEDPOLICY)"),
                ],
            },
        }
    }
}

impl Tweak for HybridCpuPcoreTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        if !crate::sys::cpu::is_heterogeneous_cpu() {
            return TweakStatus::NotApplicable(
                "CPU homogênea (apenas para CPUs híbridas P+E cores)".into(),
            );
        }
        let (guid, _) = match PowerPlanTweak::get_active_scheme_line() {
            Ok(v) => v,
            Err(e) => return TweakStatus::Error(e),
        };
        let a = PowerPlanTweak::read_ac_index(&guid, SUB_CPU, SCHEDPOLICY_GUID) == Some(2);
        let b = PowerPlanTweak::read_ac_index(&guid, SUB_CPU, SHORTSCHEDPOLICY_GUID) == Some(2);
        match (a, b) {
            (true, true) => TweakStatus::Applied,
            (false, false) => TweakStatus::NotApplied,
            _ => TweakStatus::Partial("1/2 políticas P-core".into()),
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        if !crate::sys::cpu::is_heterogeneous_cpu() {
            return Err("CPU homogênea: ajuste exclusivo para CPUs híbridas P+E cores.".into());
        }
        let (guid, _) = PowerPlanTweak::get_active_scheme_line()?;
        let bk = HybridCpuBackup {
            scheme: guid.clone(),
            sched_policy: PowerPlanTweak::read_ac_index(&guid, SUB_CPU, SCHEDPOLICY_GUID),
            short_sched_policy: PowerPlanTweak::read_ac_index(&guid, SUB_CPU, SHORTSCHEDPOLICY_GUID),
        };
        let json = serde_json::to_value(&bk).map_err(|e| e.to_string())?;
        let created = backups.save_if_absent(self.meta.id, json)?;

        for setting in [SCHEDPOLICY_GUID, SHORTSCHEDPOLICY_GUID] {
            if let Err(e) = run_hidden_checked(
                "powercfg.exe",
                &["/setacvalueindex", &guid, SUB_CPU, setting, "2"],
                &[0],
            ) {
                if created {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(e);
            }
        }
        if let Err(e) = run_hidden_checked("powercfg.exe", &["/setactive", &guid], &[0]) {
            if created {
                let _ = backups.remove(self.meta.id);
            }
            return Err(e);
        }
        Ok("SCHEDPOLICY=2 e SHORTSCHEDPOLICY=2 aplicados para preferir P-Cores.".into())
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup de política híbrida encontrado.".into());
        };
        let bk: HybridCpuBackup =
            serde_json::from_value(rec.data).map_err(|e| format!("Backup inválido: {e}"))?;
        let s1 = bk.sched_policy.unwrap_or(5).to_string();
        let s2 = bk.short_sched_policy.unwrap_or(5).to_string();
        run_hidden_checked(
            "powercfg.exe",
            &["/setacvalueindex", &bk.scheme, SUB_CPU, SCHEDPOLICY_GUID, &s1],
            &[0],
        )?;
        run_hidden_checked(
            "powercfg.exe",
            &["/setacvalueindex", &bk.scheme, SUB_CPU, SHORTSCHEDPOLICY_GUID, &s2],
            &[0],
        )?;
        run_hidden_checked("powercfg.exe", &["/setactive", &bk.scheme], &[0])?;
        backups.remove(self.meta.id)?;
        Ok("Política híbrida de CPU restaurada ao valor original.".into())
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let (guid, _) = PowerPlanTweak::get_active_scheme_line()?;
        for setting in [SCHEDPOLICY_GUID, SHORTSCHEDPOLICY_GUID] {
            run_hidden_checked(
                "powercfg.exe",
                &["/setacvalueindex", &guid, SUB_CPU, setting, "5"],
                &[0],
            )?;
        }
        run_hidden_checked("powercfg.exe", &["/setactive", &guid], &[0])?;
        Ok("Política híbrida restaurada para Automático (5).".into())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BalancedIoSettingSnapshot {
    subgroup: String,
    setting: String,
    previous_ac_value: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BalancedIoBackup {
    previous_active_scheme: String,
    settings: Vec<BalancedIoSettingSnapshot>,
}

pub struct BalancedIoPowerTweak {
    meta: TweakMeta,
}

impl BalancedIoPowerTweak {
    pub fn new() -> Self {
        let mut details: Vec<String> = vec![format!(
            "Mantem plano Equilibrado nativo ({BALANCED_GUID}) ativo para compatibilidade total com Power Mode 'Melhor desempenho', Ryzen CPPC/X3D e Intel Thread Director"
        )];
        for setting_definition in BALANCED_IO_PRIMARY_SETTINGS {
            details.push(format!(
                "{} = {} (AC no plano Equilibrado)",
                setting_definition.name, setting_definition.value
            ));
        }
        for setting_definition in BALANCED_IO_EXTRA_SETTINGS {
            details.push(format!(
                "{} = {} (opcional/se suportado)",
                setting_definition.name, setting_definition.value
            ));
        }
        Self {
            meta: TweakMeta {
                id: "power.balanced_io_max",
                name: "Plano Equilibrado Win11: Desativar economia PCIe ASPM, USB LPM, NVMe/AHCI Idle e Suspensao",
                category: Category::Power,
                risk: RiskLevel::Low,
                requires_reboot: false,
                requires_admin: true,
                description: "Ativa o plano Equilibrado nativo do Windows 11 (necessario para o Power Mode Overlay 'Melhor desempenho', CPPC de Ryzen X3D e Intel Thread Director funcionarem) e desliga todas as armadilhas de latencia de barramento/armazenamento: PCIe ASPM=0, USB Selective Suspend=0, USB3 LPM=0, NVMe Idle/Latency/NOPPME=0, AHCI HIPM/DIPM=0, Wi-Fi Max Perf e suspensao automatica.",
                details,
            },
        }
    }
}

impl Tweak for BalancedIoPowerTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let (active_guid, _) = match PowerPlanTweak::get_active_scheme_line() {
            Ok(scheme_info) => scheme_info,
            Err(error) => return TweakStatus::Error(error),
        };
        if !active_guid.eq_ignore_ascii_case(BALANCED_GUID) {
            return TweakStatus::NotApplied;
        }
        let matched_count = BALANCED_IO_PRIMARY_SETTINGS
            .iter()
            .filter(|definition| {
                PowerPlanTweak::read_ac_index(
                    BALANCED_GUID,
                    definition.subgroup,
                    definition.setting,
                ) == Some(definition.value)
            })
            .count();
        if matched_count == BALANCED_IO_PRIMARY_SETTINGS.len() {
            TweakStatus::Applied
        } else if matched_count == 0 {
            TweakStatus::NotApplied
        } else {
            TweakStatus::Partial(format!(
                "{matched_count}/{} parametros I/O",
                BALANCED_IO_PRIMARY_SETTINGS.len()
            ))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let (previous_active_scheme, _) = PowerPlanTweak::get_active_scheme_line()?;
        let mut setting_snapshots = Vec::with_capacity(
            BALANCED_IO_PRIMARY_SETTINGS.len() + BALANCED_IO_EXTRA_SETTINGS.len(),
        );
        for definition in BALANCED_IO_PRIMARY_SETTINGS
            .iter()
            .chain(BALANCED_IO_EXTRA_SETTINGS.iter())
        {
            setting_snapshots.push(BalancedIoSettingSnapshot {
                subgroup: definition.subgroup.to_string(),
                setting: definition.setting.to_string(),
                previous_ac_value: PowerPlanTweak::read_ac_index(
                    BALANCED_GUID,
                    definition.subgroup,
                    definition.setting,
                ),
            });
        }

        let backup_payload = serde_json::to_value(&BalancedIoBackup {
            previous_active_scheme,
            settings: setting_snapshots.clone(),
        })
        .map_err(|error| format!("Falha ao serializar backup do plano Equilibrado: {error}"))?;
        let created_backup = backups.save_if_absent(self.meta.id, backup_payload)?;

        for definition in BALANCED_IO_PRIMARY_SETTINGS {
            let value_text = definition.value.to_string();
            if let Err(apply_error) = run_hidden_checked(
                "powercfg.exe",
                &[
                    "/setacvalueindex",
                    BALANCED_GUID,
                    definition.subgroup,
                    definition.setting,
                    &value_text,
                ],
                &[0],
            ) {
                for saved in &setting_snapshots {
                    if let Some(previous_value) = saved.previous_ac_value {
                        let previous_text = previous_value.to_string();
                        let _ = run_hidden_checked(
                            "powercfg.exe",
                            &[
                                "/setacvalueindex",
                                BALANCED_GUID,
                                &saved.subgroup,
                                &saved.setting,
                                &previous_text,
                            ],
                            &[0],
                        );
                    }
                }
                if created_backup {
                    let _ = backups.remove(self.meta.id);
                }
                return Err(apply_error);
            }
        }

        let mut extra_applied_count = 0usize;
        for definition in BALANCED_IO_EXTRA_SETTINGS {
            let value_text = definition.value.to_string();
            if run_hidden_checked(
                "powercfg.exe",
                &[
                    "/setacvalueindex",
                    BALANCED_GUID,
                    definition.subgroup,
                    definition.setting,
                    &value_text,
                ],
                &[0],
            )
            .is_ok()
            {
                extra_applied_count += 1;
            }
        }

        run_hidden_checked("powercfg.exe", &["/setactive", BALANCED_GUID], &[0])?;
        Ok(format!(
            "Plano Equilibrado ({BALANCED_GUID}) ativo com {} ajustes I/O principais + {extra_applied_count}/{} extras.",
            BALANCED_IO_PRIMARY_SETTINGS.len(),
            BALANCED_IO_EXTRA_SETTINGS.len()
        ))
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        let Some(record) = backups.load(self.meta.id)? else {
            return Err("Nenhum backup encontrado para power.balanced_io_max.".into());
        };
        let parsed_backup: BalancedIoBackup = serde_json::from_value(record.data)
            .map_err(|error| format!("Backup invalido: {error}"))?;
        for saved in &parsed_backup.settings {
            if let Some(previous_value) = saved.previous_ac_value {
                let previous_text = previous_value.to_string();
                let _ = run_hidden_checked(
                    "powercfg.exe",
                    &[
                        "/setacvalueindex",
                        BALANCED_GUID,
                        &saved.subgroup,
                        &saved.setting,
                        &previous_text,
                    ],
                    &[0],
                );
            }
        }
        let target_scheme = if run_hidden_checked("powercfg.exe", &["/list"], &[0])
            .map(|output| {
                output
                    .stdout
                    .to_ascii_lowercase()
                    .contains(&parsed_backup.previous_active_scheme.to_ascii_lowercase())
            })
            .unwrap_or(false)
        {
            parsed_backup.previous_active_scheme
        } else {
            BALANCED_GUID.to_string()
        };
        run_hidden_checked("powercfg.exe", &["/setactive", &target_scheme], &[0])?;
        backups.remove(self.meta.id)?;
        Ok(format!(
            "Parametros I/O do plano Equilibrado restaurados (plano ativo: {target_scheme})."
        ))
    }

    fn can_reset_default(&self) -> bool {
        true
    }

    fn reset_to_default(&self) -> Result<String, String> {
        let defaults: &[(&str, &str, &str)] = &[
            (SUB_PCIE, "ee12f906-d277-404b-b6da-e5fa1a576df5", "2"),
            (SUB_USB, "48e6b7a6-50f5-4782-a5d4-53bb8f07e226", "1"),
            (SUB_USB, "d4e98f31-5ffe-4ce1-be31-1b38b384c009", "2"),
            (SUB_DISK, "d639518a-e56d-4345-8af2-b9f32fb26109", "200"),
            (SUB_DISK, "fc95af4d-40e7-4b6d-835a-56d131dbc80e", "0"),
            (SUB_DISK, "6738e2c4-e8a5-4a42-b16a-e040e769756e", "1200"),
            (SUB_SLEEP, "29f6c1db-86da-48c5-9fdb-f2b67b1f44da", "1800"),
            (SUB_VIDEO, "3c0bc021-c8a8-4e07-a973-6b14cbcb2b7e", "600"),
        ];
        for &(subgroup, setting, default_value) in defaults {
            let _ = run_hidden_checked(
                "powercfg.exe",
                &[
                    "/setacvalueindex",
                    BALANCED_GUID,
                    subgroup,
                    setting,
                    default_value,
                ],
                &[0],
            );
        }
        run_hidden_checked("powercfg.exe", &["/setactive", BALANCED_GUID], &[0])?;
        Ok("Plano Equilibrado restaurado aos tempos padrao do Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::DeviceWakeTweak;

    #[test]
    fn device_wake_filter_preserves_numbered_mouse_and_keyboard_entries() {
        let kept = vec![
            "Mouse compativel com HID".to_string(),
            "Dispositivo de teclado HID".to_string(),
        ];
        assert!(DeviceWakeTweak::is_mouse_or_keyboard_wake_name(
            "Mouse compativel com HID (001)",
            &kept
        ));
        assert!(DeviceWakeTweak::is_mouse_or_keyboard_wake_name(
            "Dispositivo de teclado HID (007)",
            &kept
        ));
        assert!(DeviceWakeTweak::is_mouse_or_keyboard_wake_name(
            "HID Keyboard Device (002)",
            &[]
        ));
        assert!(!DeviceWakeTweak::is_mouse_or_keyboard_wake_name(
            "Intel(R) Ethernet Controller I226-V",
            &kept
        ));
    }
}
