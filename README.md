# 01LowOS — Otimizador Modular para Windows 11 em Rust

Aplicativo desktop nativo em Rust (`egui`/`eframe`), gratuito e open-source (GPL-3.0), para gerenciar, aplicar, verificar e reverter **individualmente** **120 otimizacoes** de latencia, GPU, rede, energia, privacidade e servicos no Windows 11 (`24H2` / `25H2` / `26H1`), com painel Visao Geral, rail de categorias, snapshot, mesclagem de backup e rollback atomico por ajuste.

- **Download do executável (Releases):** https://github.com/rf2793/01LowOS/releases
- **Reportar problemas:** https://github.com/rf2793/01LowOS/issues
- **Apoiar o projeto:** https://github.com/sponsors/rf2793 | **PIX:** `be040dc9-6c7c-48b6-af4a-6a0444a5eb45`

## Destaques

1. **Visao Geral & Melhorias Individuais (120 ajustes granulares)**:
   - Tela inicial **Visao Geral** com progresso geral, KPIs clicaveis, atalho 1-clique para o **Preset Jogos Seguro**, grid de **Saude Gamer ao vivo**, alertas de runtime e cards clicaveis por categoria.
   - Tela **Otimizacoes** em layout mestre-detalhe com rail vertical de categorias + barra contextual de acoes em lote + cards com faixa lateral de status, incluindo **Plano Equilibrado Win11 com I/O Maximo** (`power.balanced_io_max` + `power.overlay_best_perf`, sem conflito com Power Mode Overlay nem com Ryzen X3D Dual-CCD), **GPU NVIDIA NVAPI DRS** (`gpu.nvidia_power_shader_cache` no Preset Seguro + `gpu.nvidia_profile_latency` e `gpu.nvidia_texture_filter_perf` opcionais), **perfil MMCSS real** (`SystemResponsiveness=10`, `Scheduling Category=High`, `Priority=6`, `NetworkThrottlingIndex=0xFFFFFFFF`), **bloqueio WinRT** do `GameBarPresenceWriter` (`ActivationType=0`), **protecao de Overlay Steam / UIPI** (`gpu.steam_overlay_uipi_clean`, remove `RUNASADMIN` indevido de jogos/launchers em `HKCU`, `HKLM` e `HKLM\WOW6432Node`), **Windows Defender Motores de Varredura e Nuvem** opt-in (`sys.defender_realtime_off`, Risco Alto com confirmacao explicita e passo guiado para Protecao em Tempo Real e Tamper Protection), **Modo Jogo Cooperativo opt-in** (`sys.cooperative_game_mode`, Soft CPU Sets + EcoQoS + BelowNormal apenas em processos web de fundo sem tocar em jogos/anti-cheats/audio/Discord/GameOverlayUI), **RSS dinamico nos ultimos nucleos** (`net.rss_cpu2`), `RawMouseThrottleDuration=20` para mouses 1000 Hz+ (`user.raw_mouse_throttle_bg`), aceleracao GPU do Steam CEF opt-in (`user.steam_cef_hwaccel_off`), `SysMain` SSD-only (`svc.sysmain_off`) e `Ndu`/`DusmSvc`/`StorSvc` preservando `Themes`.
   - Checagem inicial paralela (pool de 6 workers), protecao automatica para CPUs AMD Ryzen X3D Dual-CCD (`amd3dvcacheSvc` e core parking preservados), verificacao honesta de chaves bloqueadas pelo `UCPD.sys`, deteccao de interfaces TCP/IP modernas no Win11 24H2 e audio HDMI/DP ocioso para GPUs AMD/NVIDIA/Intel.
   - Cada melhoria grava snapshot do estado original em `C:\ProgramData\01LowOS\Backups\tweaks\<id>.json` (ou `%LOCALAPPDATA%\01LowOS\Backups\tweaks\` sem elevacao) com mesclagem em reaplicacoes e reversao automatica em falha parcial.
   - Barra de progresso ao vivo, **Preset Jogos Seguro (1-clique)**, **Selecionar todas**, presets salvaveis, confirmacao extra para itens de seguranca, ponto de restauracao serializado antes do lote, tooltips explicativos, botao **Detalhes** e reversao unitaria/total (**Reverter** / **Padrao Win**).
2. **Gerenciador de Aplicativos**:
   - Catálogo embutido (`assets\Aplicativos_01LowOS.json`), detecção automática e verificação por assinatura Authenticode ou SHA-256 antes da instalação silenciosa.
3. **Orquestrador de Build de ISO**:
   - Inspeciona pré-requisitos locais e acompanha fases de build de ISO customizada apenas sob ação explícita.
4. **Ferramentas Extras & Backups**:
   - Diagnostico de saude gamer com cache de 2s: **Resizable BAR / SAM real** lido diretamente do `RESOURCEMAP` do PnP (sem o bug de 256 MB do WMI), **Timer Resolution do kernel** (`NtQueryTimerResolution`), **Overlay Steam (UIPI)** (detecta `RUNASADMIN` em `HKCU`/`HKLM`/`HKLM\WOW6432Node` e `steam.exe` elevado), estado do **Modo Jogo Cooperativo**, HAGS, VBS/HVCI, Modo de Jogo, TRIM SSD, OneDrive, ExitLag, Conta MS e alertas ao vivo para **NVIDIA App Overlay** (Filtros de Jogo), **MSI Afterburner** (sensor GPU Power), **Discord**, conflito UIPI/Steam e conflito de plano de energia.
   - Limpador nativo de **Standby List** (estilo ISLC), gerenciador de **CFG por jogo DX12** (com trava anti-Vanguard `VAN9002`), **Compatibilidade por jogo** (FSO `DISABLEDXMAXIMIZEDWINDOWEDMODE` + remocao 1-clique de `RUNASADMIN` nos 3 hives), limpador de **Cache de Shaders** e **Temporarios / Cache Windows Update**, **ReTrim NVMe/SSD sob demanda** (`Optimize-Volume -ReTrim`), log persistente (`01LowOS.log`), reversao unitaria/total, **Exportar Relatorio (.txt)** e auto-teste (`--self-test` / `Executar_AutoTeste_Admin.cmd`).

## Uso via Linha de Comando (CLI)

```powershell
01LowOS.exe                      # Abre a interface gráfica
01LowOS.exe --list               # Lista todas as melhorias disponíveis
01LowOS.exe --status             # Verifica o estado atual no sistema (somente leitura)
01LowOS.exe --apply <id>         # Aplica uma melhoria específica com backup
01LowOS.exe --revert <id>        # Reverte uma melhoria específica pelo backup
01LowOS.exe --reset-default <id> # Restaura para o padrão do Windows sem backup
01LowOS.exe --revert-removed     # Reverte pelo backup ajustes removidos do catálogo
01LowOS.exe --self-test          # Testa aplicar+reverter melhorias pendentes
01LowOS.exe --self-test-all           # Inclui AppX e Optional Features no auto-teste
01LowOS.exe --cooperative-game-mode   # Executa o agente cooperativo de isolamento (Soft CPU Sets + EcoQoS)
```

## Como Recompilar do Fonte

Requer Rust (`stable-x86_64-pc-windows-gnu` com MinGW-w64 `windres` no `PATH`, ou `msvc`):

```powershell
cargo clippy --all-targets -- -D warnings
cargo test
cargo build --release
```

O executável final será gerado em `target\release\01LowOS.exe` sem dependência de DLLs externas.

## Licença

Distribuído sob a licença **GNU General Public License v3.0 (GPL-3.0)**. Veja o arquivo `LICENSE` para mais detalhes.
