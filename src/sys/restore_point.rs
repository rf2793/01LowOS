//! Ponto de restauração do Windows antes de aplicar melhorias.
//!
//! É uma rede de segurança EXTRA, best-effort: a rede principal continua
//! sendo o backup interno por melhoria (`BackupStore`), que restaura
//! exatamente os valores que cada ajuste tocou. Falha aqui nunca bloqueia
//! uma aplicação — só é registrada em log/banner por quem chama.

use super::cmd::run_powershell;
use super::elevation::is_elevated;

/// Tenta criar um ponto de restauração do sistema.
///
/// Só tenta se o processo estiver elevado: `Checkpoint-Computer` exige
/// Administrador e, sem elevação, a tentativa só geraria um erro confuso.
/// Retorna `Ok` com a mensagem do PowerShell em caso de sucesso e `Err`
/// com o motivo (inclui "sem elevação") caso contrário.
pub fn try_create_restore_point() -> Result<String, String> {
    if !is_elevated() {
        return Err("Ponto de restauração não criado: requer execução como Administrador.".into());
    }

    // MODIFY_SETTINGS: tipo adequado para mudanças de configuração/registro.
    // O Windows limita a criação a um ponto a cada 24h por padrão; nesse caso
    // o Checkpoint-Computer falha e o chamador apenas registra o aviso.
    let out = run_powershell(
        "Checkpoint-Computer -Description \"01LowOS - antes de aplicar melhorias\" \
         -RestorePointType \"MODIFY_SETTINGS\"",
    )?;
    if out.success() {
        Ok("Ponto de restauração do Windows criado.".into())
    } else {
        let detail = out.combined();
        if detail.is_empty() {
            Err(format!(
                "Checkpoint-Computer terminou com código {}.",
                out.code
            ))
        } else {
            Err(format!("Checkpoint-Computer falhou: {detail}"))
        }
    }
}
