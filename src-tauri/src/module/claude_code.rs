use std::{env, fs, path::PathBuf, process::Stdio, time::Duration};

use serde::Deserialize;
use serde_json::{json, Value};
use tokio::{io::AsyncWriteExt, process::Command, time::timeout};

const LOGIN_REQUIRED: &str =
    "ターミナルで claude auth login を実行し、有料の Claude アカウントでログインしてください。";
const DEFAULT_SYSTEM_PROMPT: &str = "You are a helpful assistant.";

fn executable() -> Result<PathBuf, String> {
    which::which("claude")
        .ok()
        .or_else(|| {
            // The native installer also works before its directory is added to PATH.
            let home = PathBuf::from(env::var_os("HOME")?);
            which::which(home.join(".local/bin/claude")).ok()
        })
        .ok_or_else(|| {
            "Claude Code が見つかりません。公式の手順でインストールしてください。".into()
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AuthStatus {
    logged_in: bool,
    auth_method: Option<String>,
    subscription_type: Option<String>,
    api_provider: Option<String>,
    api_key_source: Option<String>,
}

async fn check_auth(command: &mut Command) -> Result<(), String> {
    if env::var_os("ANTHROPIC_BASE_URL").is_some_and(|url| {
        !url.is_empty() && url != "https://api.anthropic.com" && url != "https://api.anthropic.com/"
    }) || env::var_os("ANTHROPIC_CUSTOM_HEADERS").is_some_and(|headers| !headers.is_empty())
    {
        return Err(
            "Claude Code のサブスクリプション接続では、カスタムの接続先や認証ヘッダーを解除してください。"
                .into(),
        );
    }
    let output = timeout(
        Duration::from_secs(10),
        command
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| "Claude Code のログイン状態の確認がタイムアウトしました。")?
    .map_err(|e| format!("Claude Code を起動できませんでした。{e}"))?;
    let status: AuthStatus = serde_json::from_slice(&output.stdout).map_err(|_| {
        "Claude Code のログイン状態を取得できませんでした。最新版に更新してください。"
    })?;
    validate_auth(&status)?;
    if !output.status.success() {
        return Err(LOGIN_REQUIRED.into());
    }
    Ok(())
}

fn validate_auth(status: &AuthStatus) -> Result<(), String> {
    if !status.logged_in {
        return Err(LOGIN_REQUIRED.into());
    }
    if status.api_key_source.as_deref() == Some("ANTHROPIC_API_KEY") {
        return Err(
            "ANTHROPIC_API_KEY が優先されています。環境変数を解除して Lycoris を再起動してください。"
                .into(),
        );
    }
    if status.auth_method.as_deref() != Some("claude.ai")
        || status.api_provider.as_deref() != Some("firstParty")
        || !matches!(
            status.subscription_type.as_deref(),
            Some("pro" | "max" | "ultra" | "team" | "enterprise")
        )
    {
        return Err(LOGIN_REQUIRED.into());
    }
    Ok(())
}

#[tauri::command]
pub async fn check_claude_code_auth_command() -> Result<(), String> {
    let work_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    check_auth(Command::new(executable()?).current_dir(work_dir.path())).await
}

pub async fn complete_text(request: Value) -> Result<String, String> {
    let executable = executable()?;
    let work_dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    check_auth(Command::new(&executable).current_dir(work_dir.path())).await?;

    let model = request["model"]
        .as_str()
        .ok_or("モデル名を入力してください。")?;
    let input = stdin_message(&request)? + "\n";
    let schema = request.pointer("/output_config/format/schema");
    let mut command = Command::new(executable);
    command.current_dir(work_dir.path()).args([
        "--print",
        "--safe-mode",
        "--setting-sources",
        "",
        "--tools",
        "",
        "--strict-mcp-config",
        "--mcp-config",
        r#"{"mcpServers":{}}"#,
        "--no-chrome",
        "--disable-slash-commands",
        "--no-session-persistence",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
    ]);
    command.arg(format!("--model={model}"));
    set_system_prompt(&mut command, &request, work_dir.path())?;
    if let Some(schema) = schema {
        command.arg(format!("--json-schema={schema}"));
    }

    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Claude Code を起動できませんでした。{e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or("Claude Code に入力を渡せませんでした。")?;
    let (written, output) = timeout(Duration::from_secs(300), async move {
        tokio::join!(
            async move { stdin.write_all(input.as_bytes()).await },
            child.wait_with_output()
        )
    })
    .await
    .map_err(|_| "Claude Code の応答がタイムアウトしました。")?;
    let output = output.map_err(|e| format!("Claude Code の応答を読み込めませんでした。{e}"))?;
    let result = read_result(&output.stdout, output.status.success(), schema.is_some())?;
    written.map_err(|e| format!("Claude Code に入力を送れませんでした。{e}"))?;
    Ok(result)
}

fn set_system_prompt(
    command: &mut Command,
    request: &Value,
    work_dir: &std::path::Path,
) -> Result<(), String> {
    let system = request["system"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .unwrap_or(DEFAULT_SYSTEM_PROMPT);
    let path = work_dir.join("system.txt");
    fs::write(&path, system)
        .map_err(|e| format!("Claude Code 用の指示ファイルを作成できませんでした。{e}"))?;
    // Replace the Claude Code agent prompt while preserving the application's instructions.
    command.arg("--system-prompt-file").arg(path);
    Ok(())
}

fn stdin_message(request: &Value) -> Result<String, String> {
    let messages = request["messages"].as_array().ok_or("Missing messages")?;
    let mut blocks = Vec::new();
    // The CLI accepts user input with image blocks. Represent prior turns as
    // context in that input so they don't each trigger a model call.
    for (index, message) in messages.iter().enumerate() {
        let role = message["role"].as_str().ok_or("Missing message role")?;
        if messages.len() > 1 {
            let label = if index + 1 == messages.len() {
                "Current user message:"
            } else {
                match role {
                    "assistant" => "Earlier assistant message:",
                    _ => "Earlier user message:",
                }
            };
            blocks.push(json!({ "type": "text", "text": label }));
        }
        if let Some(content) = message["content"].as_array() {
            blocks.extend(content.iter().cloned());
        } else if let Some(text) = message["content"].as_str() {
            if !text.is_empty() {
                blocks.push(json!({ "type": "text", "text": text }));
            }
        } else {
            return Err("Claude Code に渡すメッセージの形式が正しくありません。".into());
        }
    }
    if blocks.is_empty() {
        return Err("Claude Code に渡すメッセージがありません。".into());
    }
    Ok(json!({
        "type": "user",
        "message": { "role": "user", "content": blocks },
        "parent_tool_use_id": null,
        "client_composed": true,
    })
    .to_string())
}

fn read_result(stdout: &[u8], success: bool, structured: bool) -> Result<String, String> {
    let result = stdout
        .rsplit(|&byte| byte == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .find(|event| event["type"] == "result")
        .ok_or("Claude Code から結果を取得できませんでした。最新版かどうか確認してください。")?;
    if !success || result["subtype"] != "success" || result["is_error"] != false {
        return Err(match result["api_error_status"].as_u64() {
            Some(401) => LOGIN_REQUIRED.into(),
            Some(429) => {
                "Claude Code の利用上限に達しました。時間をおいて再試行してください。".into()
            }
            Some(status) => format!("Claude Code のリクエストに失敗しました（HTTP {status}）。"),
            None => {
                "Claude Code のリクエストに失敗しました。接続状態とモデル名を確認してください。"
                    .into()
            }
        });
    }
    if structured {
        return result
            .get("structured_output")
            .filter(|value| !value.is_null())
            .map(Value::to_string)
            .ok_or_else(|| "Claude Code から指定した形式の応答を取得できませんでした。".into());
    }
    result["result"]
        .as_str()
        .filter(|text| !text.trim().is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "モデルからテキストの応答がありませんでした。".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_default_prompt_and_preserves_application_instructions() {
        let dir = tempfile::tempdir().unwrap();
        let mut command = Command::new("claude");
        let system = "日本語で簡潔に回答してください。";
        set_system_prompt(&mut command, &json!({"system": system}), dir.path()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("system.txt")).unwrap(),
            system
        );
        let args: Vec<_> = command.as_std().get_args().collect();
        assert_eq!(args[0], "--system-prompt-file");
        assert_eq!(args[1], dir.path().join("system.txt"));
    }

    #[test]
    fn supplies_nonempty_default_for_missing_or_blank_system_prompt() {
        for request in [json!({}), json!({"system": "  \n"})] {
            let dir = tempfile::tempdir().unwrap();
            let mut command = Command::new("claude");
            set_system_prompt(&mut command, &request, dir.path()).unwrap();
            assert_eq!(
                fs::read_to_string(dir.path().join("system.txt")).unwrap(),
                DEFAULT_SYSTEM_PROMPT
            );
        }
    }

    #[test]
    fn accepts_pro_login_and_rejects_other_credentials() {
        let mut status: AuthStatus = serde_json::from_value(json!({
            "loggedIn": true, "authMethod": "claude.ai", "subscriptionType": "pro",
            "apiProvider": "firstParty"
        }))
        .unwrap();
        assert!(validate_auth(&status).is_ok());
        status.api_key_source = Some("ANTHROPIC_API_KEY".into());
        assert!(validate_auth(&status).is_err());
        status.api_key_source = None;
        status.auth_method = Some("oauth_token".into());
        assert!(validate_auth(&status).is_err());
        status.auth_method = Some("claude.ai".into());
        status.subscription_type = Some("free".into());
        assert!(validate_auth(&status).is_err());
    }

    #[test]
    fn includes_history_and_images_in_one_cli_message() {
        let image = json!({"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA=="}});
        let request = json!({
            "messages": [
                {"role": "assistant", "content": "Earlier answer"},
                {"role": "user", "content": [{"type": "text", "text": "New question"}, image]}
            ]
        });
        let input: Value = serde_json::from_str(&stdin_message(&request).unwrap()).unwrap();
        assert_eq!(input["type"], "user");
        assert_eq!(input["client_composed"], true);
        let blocks = input["message"]["content"].as_array().unwrap();
        assert_eq!(blocks[1]["text"], "Earlier answer");
        assert_eq!(blocks[3]["text"], "New question");
        assert_eq!(blocks[4], image);
    }

    #[test]
    fn returns_structured_result_and_rejects_missing_output() {
        let output = br#"{"type":"system","subtype":"init"}
{"type":"result","subtype":"success","is_error":false,"result":"text","structured_output":{"result":"answer"}}
"#;
        assert_eq!(
            read_result(output, true, true).unwrap(),
            r#"{"result":"answer"}"#
        );
        assert_eq!(read_result(output, true, false).unwrap(), "text");
        assert!(read_result(output, false, true).is_err());
        let missing = br#"{"type":"result","subtype":"success","is_error":false,"result":"text"}"#;
        assert!(read_result(missing, true, true).is_err());
    }
}
