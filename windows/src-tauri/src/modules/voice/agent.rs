// Voice assistant, background mode: when what was said matches no registered action, the text goes to the
// user's own Claude Code as one `claude -p` run with no window and no saved session. It may use the user's
// allowed tools (their settings' permissions) plus opening apps; anything else needs an approval no one can
// give, so Claude Code denies it. The answer comes back as a `voice-agent` event {ok, text}.

use std::os::windows::process::CommandExt;
use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};

use crate::core::host::{ModuleCtx, ModuleHost};
use crate::core::platform;
use crate::modules::claude::{cfg as claude_cfg, local_claude};

const SYSTEM: &str = "Você está rodando em segundo plano, disparado por um comando de voz no Windows do usuário. \
Ninguém está olhando o terminal: não faça perguntas, faça o que foi pedido. A frase veio de uma transcrição e pode \
ter erros: interprete pelo sentido. Para abrir apps, sites ou arquivos use Start-Process. Se algo que você precisa \
for negado por permissão, pare e diga isso. Termine com uma frase curta, em português, dizendo o que fez.";

/// Tools allowed on top of the user's own settings: opening an app, a site or a file.
const OPEN_APPS: &[&str] = &["PowerShell(Start-Process:*)", "Bash(start:*)", "Bash(cmd /c start:*)"];

#[tauri::command]
pub fn voice_agent(app: AppHandle, text: String) -> Result<(), String> {
    let host = app.state::<ModuleHost>();
    host.require("voice")?;
    let ctx: Arc<ModuleCtx> = host.ctx("voice").ok_or("O módulo Voz está desligado nas Configurações.")?;
    let text: String = text.trim().chars().take(2000).collect();
    if text.is_empty() {
        return Err("Nada foi dito.".into());
    }
    let exe = super::notes::claude_exe().ok_or("O Claude Code não está instalado.")?;
    ctx.spawn(move |stop| {
        let mut cmd = std::process::Command::new(exe);
        local_claude::fresh_env(&mut cmd);
        if let Some(dir) = claude_cfg::claude_config_dir() {
            cmd.env("CLAUDE_CONFIG_DIR", dir);
        }
        cmd.args(["-p", "--output-format", "json", "--no-session-persistence", "--append-system-prompt", SYSTEM, "--allowedTools"])
            .args(OPEN_APPS)
            .current_dir(platform::home_dir())
            .env("COUCOU_INTERNAL", "1") // our hook stays quiet: no session card, no approval on the island
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let (ok, answer) = match super::notes::run_print(cmd, text, &stop) {
            Ok(out) => parse(&out),
            Err(e) => (false, e),
        };
        let _ = app.emit("voice-agent", serde_json::json!({ "ok": ok, "text": answer }));
    });
    Ok(())
}

/// Pure: `claude -p --output-format json` → (ok, the answer shortened for the island).
fn parse(stdout: &[u8]) -> (bool, String) {
    let Ok(v) = serde_json::from_slice::<Value>(stdout) else { return (false, "O Claude Code não respondeu.".into()) };
    let result = v.get("result").and_then(Value::as_str).unwrap_or_default().trim();
    let ok = v.get("is_error").and_then(Value::as_bool) != Some(true);
    let text = if result.is_empty() { if ok { "Feito." } else { "O Claude Code recusou." } } else { result };
    (ok, text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(240).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_read_and_flattened() {
        assert_eq!(parse(br#"{"is_error":false,"result":"Abri o\n\nSpotify."}"#), (true, "Abri o Spotify.".into()));
        assert_eq!(parse(br#"{"is_error":true,"result":""}"#), (false, "O Claude Code recusou.".into()));
        assert_eq!(parse(b"oops").0, false);
        assert_eq!(parse(br#"{"result":""}"#), (true, "Feito.".into()));
    }
}
