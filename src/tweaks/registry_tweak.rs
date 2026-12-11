use serde::{Deserialize, Serialize};

use crate::sys::backup::BackupStore;
use crate::sys::registry::{
    delete_value, delete_value_backup_restore, read_value, write_value, write_value_backup_restore,
    RegHive, RegValue,
};
use crate::tweaks::{Tweak, TweakMeta, TweakStatus};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegTarget {
    Set(RegValue),
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegOp {
    pub hive: RegHive,
    pub subkey: String,
    pub name: String,
    pub target: RegTarget,
    pub optional: bool,
    pub use_backup_restore: bool,
}

impl RegOp {
    pub fn set(hive: RegHive, subkey: &str, name: &str, value: RegValue) -> Self {
        Self {
            hive,
            subkey: subkey.to_string(),
            name: name.to_string(),
            target: RegTarget::Set(value),
            optional: false,
            use_backup_restore: false,
        }
    }

    pub fn set_opt(hive: RegHive, subkey: &str, name: &str, value: RegValue) -> Self {
        Self {
            hive,
            subkey: subkey.to_string(),
            name: name.to_string(),
            target: RegTarget::Set(value),
            optional: true,
            use_backup_restore: false,
        }
    }

    pub fn set_br(hive: RegHive, subkey: &str, name: &str, value: RegValue) -> Self {
        Self {
            hive,
            subkey: subkey.to_string(),
            name: name.to_string(),
            target: RegTarget::Set(value),
            optional: false,
            use_backup_restore: true,
        }
    }

    pub fn delete(hive: RegHive, subkey: &str, name: &str) -> Self {
        Self {
            hive,
            subkey: subkey.to_string(),
            name: name.to_string(),
            target: RegTarget::Delete,
            optional: false,
            use_backup_restore: false,
        }
    }

    pub fn delete_opt(hive: RegHive, subkey: &str, name: &str) -> Self {
        Self {
            hive,
            subkey: subkey.to_string(),
            name: name.to_string(),
            target: RegTarget::Delete,
            optional: true,
            use_backup_restore: false,
        }
    }

    pub fn display_detail(&self) -> String {
        let val_name = if self.name.is_empty() {
            "(Padrão)"
        } else {
            &self.name
        };
        match &self.target {
            RegTarget::Set(v) => format!(
                "{}\\{} [{}] = {}{}",
                self.hive.display_prefix(),
                self.subkey,
                val_name,
                v.summary(),
                if self.use_backup_restore {
                    " (BACKUP_RESTORE)"
                } else {
                    ""
                }
            ),
            RegTarget::Delete => format!(
                "REMOVER {}\\{} [{}]",
                self.hive.display_prefix(),
                self.subkey,
                val_name
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegSnapshotEntry {
    pub hive: RegHive,
    pub subkey: String,
    pub name: String,
    pub existed: bool,
    pub value: Option<RegValue>,
    pub use_backup_restore: bool,
}

pub struct RegistryTweak {
    meta: TweakMeta,
    ops: Vec<RegOp>,
    default_ops: Vec<RegOp>,
}

impl RegistryTweak {
    pub fn new(mut meta: TweakMeta, ops: Vec<RegOp>) -> Self {
        if meta.details.is_empty() {
            meta.details = ops.iter().map(RegOp::display_detail).collect();
        }
        Self {
            meta,
            ops,
            default_ops: Vec::new(),
        }
    }

    pub fn with_defaults(mut meta: TweakMeta, ops: Vec<RegOp>, default_ops: Vec<RegOp>) -> Self {
        if meta.details.is_empty() {
            meta.details = ops.iter().map(RegOp::display_detail).collect();
        }
        Self {
            meta,
            ops,
            default_ops,
        }
    }

    fn capture_snapshot(ops: &[RegOp]) -> Result<Vec<RegSnapshotEntry>, String> {
        let mut snap = Vec::with_capacity(ops.len());
        for op in ops {
            let current = read_value(op.hive, &op.subkey, &op.name)?;
            snap.push(RegSnapshotEntry {
                hive: op.hive,
                subkey: op.subkey.clone(),
                name: op.name.clone(),
                existed: current.is_some(),
                value: current,
                use_backup_restore: op.use_backup_restore,
            });
        }
        Ok(snap)
    }

    pub fn restore_snapshot(snapshot: &[RegSnapshotEntry]) -> Result<(), String> {
        let mut errors = Vec::new();
        for entry in snapshot {
            if let Ok(cur) = read_value(entry.hive, &entry.subkey, &entry.name) {
                let unchanged = if entry.existed {
                    cur.as_ref() == entry.value.as_ref()
                } else {
                    cur.is_none()
                };
                if unchanged {
                    continue;
                }
            }
            let res = if entry.existed {
                if let Some(val) = &entry.value {
                    if entry.use_backup_restore {
                        write_value(entry.hive, &entry.subkey, &entry.name, val).or_else(|_| {
                            write_value_backup_restore(entry.hive, &entry.subkey, &entry.name, val)
                        })
                    } else {
                        write_value(entry.hive, &entry.subkey, &entry.name, val)
                    }
                } else {
                    Ok(())
                }
            } else if entry.use_backup_restore {
                delete_value(entry.hive, &entry.subkey, &entry.name).or_else(|_| {
                    delete_value_backup_restore(entry.hive, &entry.subkey, &entry.name)
                })
            } else {
                delete_value(entry.hive, &entry.subkey, &entry.name)
            };
            if let Err(e) = res {
                errors.push(e);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }

    fn apply_one_op(op: &RegOp) -> Result<(), String> {
        match &op.target {
            RegTarget::Set(val) => {
                if op.use_backup_restore {
                    write_value_backup_restore(op.hive, &op.subkey, &op.name, val)
                        .or_else(|_| write_value(op.hive, &op.subkey, &op.name, val))?;
                } else if op.optional {
                    write_value(op.hive, &op.subkey, &op.name, val)
                        .or_else(|_| write_value_backup_restore(op.hive, &op.subkey, &op.name, val))?;
                } else {
                    write_value(op.hive, &op.subkey, &op.name, val)?;
                }
                let actual = read_value(op.hive, &op.subkey, &op.name)?;
                if actual.as_ref() != Some(val) {
                    return Err(format!(
                        "Verificacao pos-gravacao falhou em {}\\{}\\{}",
                        op.hive.display_prefix(),
                        op.subkey,
                        op.name
                    ));
                }
            }
            RegTarget::Delete => {
                if op.use_backup_restore {
                    delete_value_backup_restore(op.hive, &op.subkey, &op.name)
                        .or_else(|_| delete_value(op.hive, &op.subkey, &op.name))?;
                } else if op.optional {
                    delete_value(op.hive, &op.subkey, &op.name)
                        .or_else(|_| delete_value_backup_restore(op.hive, &op.subkey, &op.name))?;
                } else {
                    delete_value(op.hive, &op.subkey, &op.name)?;
                }
                let actual = read_value(op.hive, &op.subkey, &op.name)?;
                if actual.is_some() {
                    return Err(format!(
                        "Valor residual apos remocao em {}\\{}\\{}",
                        op.hive.display_prefix(),
                        op.subkey,
                        op.name
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn save_or_merge_snapshot(
        tweak_id: &str,
        snapshot: Vec<RegSnapshotEntry>,
        backups: &BackupStore,
    ) -> Result<(bool, Vec<RegSnapshotEntry>), String> {
        let snapshot_json = serde_json::to_value(&snapshot)
            .map_err(|error| format!("Falha ao serializar snapshot: {error}"))?;
        let (created_backup, _) = backups.save_or_merge_array(tweak_id, snapshot_json, |entry| {
            format!(
                "{}\\{}\\{}",
                entry["hive"].as_str().unwrap_or(""),
                entry["subkey"].as_str().unwrap_or("").to_ascii_lowercase(),
                entry["name"].as_str().unwrap_or("").to_ascii_lowercase()
            )
        })?;
        let rollback_snapshot = if created_backup {
            snapshot
        } else {
            backups
                .load(tweak_id)?
                .and_then(|record| serde_json::from_value::<Vec<RegSnapshotEntry>>(record.data).ok())
                .unwrap_or(snapshot)
        };
        Ok((created_backup, rollback_snapshot))
    }

    pub fn rollback_snapshot_on_error(
        tweak_id: &str,
        created_backup: bool,
        rollback_snapshot: &[RegSnapshotEntry],
        backups: &BackupStore,
        primary_error: String,
    ) -> String {
        let rollback_result = Self::restore_snapshot(rollback_snapshot);
        if created_backup && rollback_result.is_ok() {
            let _ = backups.remove(tweak_id);
        }
        match rollback_result {
            Ok(()) => format!("{primary_error} (reversao automatica concluida)"),
            Err(rollback_error) => {
                format!("{primary_error}; falha tambem no rollback: {rollback_error}")
            }
        }
    }

    pub fn revert_backup_id(id: &str, backups: &BackupStore) -> Result<String, String> {
        let Some(rec) = backups.load(id)? else {
            return Err("Nenhum backup encontrado para esta melhoria.".into());
        };
        let snapshot: Vec<RegSnapshotEntry> = serde_json::from_value(rec.data)
            .map_err(|e| format!("Backup inválido para {id}: {e}"))?;
        Self::restore_snapshot(&snapshot)?;
        backups.remove(id)?;
        Ok(format!(
            "Restauradas {} entradas ao estado original.",
            snapshot.len()
        ))
    }
}

impl Tweak for RegistryTweak {
    fn meta(&self) -> &TweakMeta {
        &self.meta
    }

    fn check(&self) -> TweakStatus {
        let total = self.ops.len();
        if total == 0 {
            return TweakStatus::NotApplicable("Sem operacoes".into());
        }

        let mut mandatory_matched = 0usize;
        let mut mandatory_total = 0usize;
        let mut optional_matched = 0usize;
        let mut optional_total = 0usize;

        for operation in &self.ops {
            match read_value(operation.hive, &operation.subkey, &operation.name) {
                Ok(current_value) => {
                    let is_matched = match &operation.target {
                        RegTarget::Set(expected_value) => {
                            current_value.as_ref() == Some(expected_value)
                        }
                        RegTarget::Delete => current_value.is_none(),
                    };
                    if operation.optional {
                        optional_total += 1;
                        if is_matched {
                            optional_matched += 1;
                        }
                    } else {
                        mandatory_total += 1;
                        if is_matched {
                            mandatory_matched += 1;
                        }
                    }
                }
                Err(read_error) => return TweakStatus::Error(read_error),
            }
        }

        let total_matched = mandatory_matched + optional_matched;
        if total_matched == total {
            TweakStatus::Applied
        } else if total_matched == 0 {
            TweakStatus::NotApplied
        } else if mandatory_total > 0
            && mandatory_matched == mandatory_total
            && optional_matched < optional_total
        {
            let blocked_optional_count = optional_total - optional_matched;
            TweakStatus::Partial(format!(
                "{total_matched}/{total} chaves ({blocked_optional_count} bloqueada(s), ex.: UCPD)"
            ))
        } else {
            TweakStatus::Partial(format!("{total_matched}/{total} chaves"))
        }
    }

    fn apply(&self, backups: &BackupStore) -> Result<String, String> {
        let snapshot = Self::capture_snapshot(&self.ops)?;
        let (created_backup, rollback_data) =
            Self::save_or_merge_snapshot(self.meta.id, snapshot, backups)?;

        let mut warnings = Vec::new();
        let mut applied_count = 0usize;
        for op in &self.ops {
            match Self::apply_one_op(op) {
                Ok(()) => applied_count += 1,
                Err(e) if op.optional => {
                    warnings.push(format!("Opcional ignorado ({}): {e}", op.name));
                }
                Err(e) => {
                    return Err(Self::rollback_snapshot_on_error(
                        self.meta.id,
                        created_backup,
                        &rollback_data,
                        backups,
                        e,
                    ));
                }
            }
        }

        if warnings.is_empty() {
            Ok(format!(
                "Aplicadas {applied_count}/{} entradas de registro.",
                self.ops.len()
            ))
        } else {
            Ok(format!(
                "Aplicadas {applied_count}/{} entradas. Avisos: {}",
                self.ops.len(),
                warnings.join(" | ")
            ))
        }
    }

    fn revert(&self, backups: &BackupStore) -> Result<String, String> {
        Self::revert_backup_id(self.meta.id, backups)
    }

    fn apply_equals_default(&self) -> Option<bool> {
        if self.default_ops.is_empty() {
            None
        } else {
            Some(self.ops == self.default_ops)
        }
    }

    fn can_reset_default(&self) -> bool {
        !self.default_ops.is_empty()
    }

    fn reset_to_default(&self) -> Result<String, String> {
        if self.default_ops.is_empty() {
            return Err("Sem padrão do Windows definido para esta melhoria.".into());
        }
        let mut count = 0usize;
        for op in &self.default_ops {
            match Self::apply_one_op(op) {
                Ok(()) => count += 1,
                Err(e) if op.optional => {
                    let _ = e;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(format!(
            "Padrão do Windows restaurado ({count} operação(ões))."
        ))
    }
}
