use std::{
    thread,
    time::{Duration, Instant},
};

use super::{
    chat_provider::ChatProvider,
    sqlite::{self, Sqlite, WhisperContent},
};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::runtime::Runtime;

/// これだけの文字数（記号・空白を除く）がたまったら、待たずに返答する。
const CHAT_MIN_CHARS: usize = 12;
/// 短い発言しかない場合でも、最初の発言からこの時間が経てば返答する。
const CHAT_MAX_WAIT: Duration = Duration::from_secs(6);
/// ワークスペースは全文を書き直すため出力トークンが大きい。ある程度たまってからまとめて更新する。
const WORKSPACE_MIN_CHARS: usize = 200;
const WORKSPACE_MAX_WAIT: Duration = Duration::from_secs(45);
/// 一度のリクエストにまとめる発言量の上限。
const MAX_BATCH_COUNT: u32 = 50;
const MAX_BATCH_CHARS: usize = 1500;
const CHAT_HISTORY_COUNT: u32 = 7;
const WORKSPACE_HISTORY_COUNT: u32 = 3;
const POLL_INTERVAL: Duration = Duration::from_millis(1000);

/// Whisper が無音・雑音区間で出しがちな定型文（記号と空白を除き小文字化した形）。
const HALLUCINATIONS: &[&str] = &[
    "ご視聴ありがとうございました",
    "ご視聴ありがとうございます",
    "最後までご視聴ありがとうございました",
    "チャンネル登録お願いします",
    "チャンネル登録をお願いします",
    "チャンネル登録よろしくお願いします",
    "チャンネル登録よろしくお願いいたします",
    "高評価よろしくお願いします",
    "字幕作成者",
    "thankyouforwatching",
    "thanksforwatching",
    "pleasesubscribe",
];

/// 単独では意味を持たない相づち・フィラー。長音記号を除いた形で照合する。
const FILLERS: &[&str] = &[
    "えっと", "えと", "ええ", "え", "あのね", "あの", "あ", "うんうん", "うん", "う", "んん", "ん", "まあ",
    "ま", "その", "はい", "お", "へえ", "ふうん", "ふん", "uh", "um", "hmm", "hm", "ah", "oh",
];

fn normalize(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace() && !c.is_ascii_punctuation() && !is_cjk_punctuation(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_cjk_punctuation(c: char) -> bool {
    matches!(c, '\u{3000}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301F}'
        | '\u{30FB}' | '\u{2026}' | '\u{2025}' | '\u{FF01}'..='\u{FF0F}'
        | '\u{FF1A}'..='\u{FF20}' | '\u{FF3B}'..='\u{FF40}' | '\u{FF5B}'..='\u{FF65}'
        | '♪')
}

fn is_filler_only(normalized: &str) -> bool {
    let mut rest: String = normalized.chars().filter(|c| *c != 'ー').collect();
    while !rest.is_empty() {
        match FILLERS.iter().find(|f| rest.starts_with(**f)) {
            Some(f) => rest.drain(..f.len()),
            None => return false,
        };
    }
    true
}

/// LLM に渡す価値がない発言（空・記号のみ・同じ文字の繰り返し・定型ハルシネーション・相づちのみ）。
fn is_noise(text: &str) -> bool {
    let n = normalize(text);
    let mut chars = n.chars();
    let Some(first) = chars.next() else {
        return true;
    };
    if n.chars().count() < 2 || chars.all(|c| c == first) {
        return true;
    }
    HALLUCINATIONS.iter().any(|h| n == *h) || is_filler_only(&n)
}

/// ノイズを除き、直前と同じ内容の繰り返しを畳んだ発言を返す。
fn meaningful(speeches: &[WhisperContent]) -> Vec<&WhisperContent> {
    let mut kept: Vec<&WhisperContent> = Vec::new();
    let mut last = String::new();
    for speech in speeches {
        if is_noise(&speech.content) {
            continue;
        }
        let n = normalize(&speech.content);
        if n == last {
            continue;
        }
        last = n;
        kept.push(speech);
    }
    kept
}

fn char_count(speeches: &[&WhisperContent]) -> usize {
    speeches.iter().map(|s| normalize(&s.content).chars().count()).sum()
}

/// 発言を上限まで切り出す。戻り値は (今回処理する発言, 処理済みとして進める id)。
fn take_batch(pending: &[WhisperContent]) -> (&[WhisperContent], i64) {
    let mut total = 0;
    let mut end = pending.len();
    for (i, speech) in pending.iter().enumerate() {
        total += speech.content.chars().count();
        if total >= MAX_BATCH_CHARS {
            end = i + 1;
            break;
        }
    }
    let batch = &pending[..end];
    (batch, batch.last().map(|s| s.id as i64).unwrap_or(0))
}

enum Readiness {
    /// 意味のある発言がないので、呼び出さずに処理済みにする。
    Skip,
    Wait,
    Run,
}

fn readiness(chars: usize, min_chars: usize, since: &mut Option<Instant>, max_wait: Duration, more_queued: bool) -> Readiness {
    if chars == 0 {
        return Readiness::Skip;
    }
    let started = *since.get_or_insert_with(Instant::now);
    if chars >= min_chars || more_queued || started.elapsed() >= max_wait {
        Readiness::Run
    } else {
        Readiness::Wait
    }
}

fn bullet_list<'a>(items: impl Iterator<Item = &'a str>) -> String {
    items.map(|c| format!("- {c}")).collect::<Vec<_>>().join("\n")
}

pub struct Agent {
    runtime: Runtime,
    app_handle: AppHandle,
    note_id: u64,
    agent: sqlite::Agent,
    sqlite: Sqlite,
    provider: ChatProvider,
}

impl Agent {
    pub fn new(app_handle: AppHandle, note_id: u64, agent: String) -> Result<Self, String> {
        let runtime = Runtime::new().expect("Failed to create Tokio runtime");
        let sqlite = Sqlite::new(app_handle.clone());
        let agent = sqlite
            .select_agent(agent)
            .map_err(|e| format!("エージェントが見つかりません: {e}"))?;
        let provider = ChatProvider::load_for(
            &sqlite,
            sqlite.select_whisper_token().unwrap_or_default(),
            &agent.provider_id,
            &agent.model,
        )?;

        Ok(Agent {
            runtime,
            app_handle,
            sqlite,
            note_id,
            agent,
            provider,
        })
    }

    fn post_body(&self, messages: Vec<Value>, response_format: Value) -> Value {
        let model = self.provider.model("gpt-4.1");
        let mut body = json!({
            "model": model,
            "messages": messages,
            "response_format": response_format
        });
        // OpenAI の推論モデルは temperature を受け付けない。
        let reasoning = !self.provider.is_custom()
            && (model.starts_with("gpt-5")
                || (model.starts_with('o') && model[1..].starts_with(|c: char| c.is_ascii_digit())));
        if !reasoning {
            body["temperature"] = json!(0.2);
        }
        body
    }

    /// 直近の会話履歴（古い順）。`until_id` 以前のみなので、今回の発言と重複しない。
    fn history(&self, until_id: i64, count: u32) -> (Vec<String>, Vec<String>) {
        if self.agent.ref_recent_conversation != 1 {
            return (Vec::new(), Vec::new());
        }
        let mut speeches = self
            .sqlite
            .select_whisper_until(self.note_id, until_id, count)
            .unwrap_or_default();
        speeches.reverse();
        let speeches = meaningful(&speeches)
            .into_iter()
            .map(|s| s.content.clone())
            .collect();
        let mut replies = self
            .sqlite
            .select_latest_agent_speeches(self.note_id, self.agent.id, count as u64)
            .unwrap_or_default();
        replies.reverse();
        (speeches, replies.into_iter().map(|s| s.content).collect())
    }

    fn push_history(&self, messages: &mut Vec<Value>, speeches: &[String], replies: &[String]) {
        if !speeches.is_empty() {
            messages.push(json!({
                "role": "assistant",
                "content": format!(
                    "こちらは、過去のユーザーの発言です（古い順）。\n\n{}",
                    bullet_list(speeches.iter().map(String::as_str))
                )
            }));
        }
        if !replies.is_empty() {
            messages.push(json!({
                "role": "assistant",
                "content": format!(
                    "こちらは、過去の『{}』アシスタントである、あなたの発言です（古い順）。\n\n{}",
                    self.agent.name,
                    bullet_list(replies.iter().map(String::as_str))
                )
            }));
        }
    }

    fn workspace(&self) -> (Option<sqlite::AgentWorkspace>, String) {
        let workspace = self
            .sqlite
            .select_agent_workspace(self.note_id, self.agent.id)
            .ok()
            .flatten();
        let content = workspace
            .as_ref()
            .map(|w| w.content.clone())
            .unwrap_or_else(|| "現在のワークスペースは空です。".to_string());
        (workspace, content)
    }

    async fn request(&self, content: String, before_id: i64) -> Result<String, Box<dyn std::error::Error>> {
        let agent = &self.agent;
        let mut system_prompt = format!(
            "あなたは『{}』という名前の優秀なアシスタントです。
ユーザーから指定がない限りは、口頭での会話となるよう、長くても300文字以内で、Markdown形式を用いない、通常のテキストで返答してください。
ユーザーの発言は音声認識の結果のため、誤認識や複数の発言がまとめて届くことがあります。全体の文脈を踏まえて一度だけ返答してください。

**最終出力は必ず次の JSON だけにしてください。**

```json
{{
\"result\": \"プロンプトの実行結果をここに挿入\"
}}
```",
            agent.name
        );

        if agent.has_workspace == 1 {
            let (_, workspace_content) = self.workspace();
            system_prompt += &format!(
                "
あなたは自身の記憶として、下記ワークスペースの内容を参照しています。
なお更新等は別のアシスタントが行いますので、あなたは会話に注力してください。

{}",
                workspace_content
            );
        }

        let mut messages = vec![
            json!({ "role": self.provider.system_role(), "content": system_prompt }),
            json!({ "role": "user", "content": agent.role_prompt }),
        ];
        let (speeches, replies) = self.history(before_id, CHAT_HISTORY_COUNT);
        self.push_history(&mut messages, &speeches, &replies);
        messages.push(json!({ "role": "user", "content": content }));

        let response_format = json!({
            "type": "json_schema",
            "json_schema": {
                "name": "generate_result",
                "description": "プロンプトの実行結果を格納します。",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": {
                        "result": {
                            "type": "string",
                            "description": "プロンプトの実行結果。"
                        }
                    },
                    "required": ["result"],
                    "additionalProperties": false,
                }
            }
        });

        let response = self
            .provider
            .complete_text(self.post_body(messages, response_format))
            .await?;
        let content: Value = serde_json::from_str(&response)?;
        Ok(content["result"]
            .as_str()
            .ok_or("result field not found")?
            .to_string())
    }

    async fn request_with_workspace(
        &self,
        content: String,
        before_id: i64,
        workspace_content: String,
    ) -> Result<(String, bool), Box<dyn std::error::Error>> {
        let agent = &self.agent;
        let mut system_prompt = format!(
            "あなたは『{}』という名前の優秀なアシスタントです。

あなたは「ワークスペース」というノートを保持しており、新しい指示や実行結果があればワークスペースを更新・上書きしてください。
なお、ワークスペースはあなたの返答で完全に上書きされるので、必要な情報は残すようにしてください。
新しい発言は音声認識の結果で、複数の発言がまとめて届くことがあります。

あなたがユーザーに返す **最終的な出力** は必ず以下のJSON形式「だけ」にしてください。
「ワークスペースを更新します」等のメッセージは不要です。あくまでワークスペースの内容を返してください。
なお、ワークスペースの更新が不要の場合は、should_update_workspaceをfalseとし、workspaceは空文字としてください。

```json
{{
\"should_update_workspace\": boolean,
\"workspace\": \"あなたが保持しているワークスペースの最新内容\"
}}
```",
            agent.name
        );

        if agent.ref_recent_conversation == 1 {
            system_prompt += "

なお、直近の会話履歴を参考のため添付することがありますが、あなたは会話内容に言及することなく、ワークスペースの更新に注力してください。"
        }

        // 変化しにくい内容（システム・役割）を先頭に置き、プロンプトキャッシュが効くようにする。
        let mut messages = vec![
            json!({ "role": self.provider.system_role(), "content": system_prompt }),
            json!({ "role": "user", "content": agent.role_prompt }),
            json!({
                "role": "assistant",
                "content": format!("こちらは、現在のワークスペースの内容です。\n\n{}", workspace_content)
            }),
        ];
        let (speeches, replies) = self.history(before_id, WORKSPACE_HISTORY_COUNT);
        self.push_history(&mut messages, &speeches, &replies);
        messages.push(json!({ "role": "user", "content": content }));

        let response_format = json!({
            "type": "json_schema",
            "json_schema": {
                "name": "update_workspace",
                "description": "ワークスペースの内容を更新します。",
                "strict": true,
                "schema": {
                    "type": "object",
                    "properties": {
                        "should_update_workspace": {
                            "type": "boolean",
                            "description": "ワークスペースの更新が不要の場合はfalse、更新が必要な場合はtrue"
                        },
                        "workspace": {
                            "type": "string",
                            "description": "ワークスペースの内容。"
                        }
                    },
                    "required": ["workspace", "should_update_workspace"],
                    "additionalProperties": false,
                }
            }
        });

        let response = self
            .provider
            .complete_text(self.post_body(messages, response_format))
            .await?;
        let content: Value = serde_json::from_str(&response)?;
        let workspace = content["workspace"]
            .as_str()
            .ok_or("workspace field not found")?;
        let should_update = content["should_update_workspace"]
            .as_bool()
            .unwrap_or(false);
        Ok((workspace.to_string(), should_update))
    }

    fn run_chat(&self, batch: &[&WhisperContent], before_id: i64, reply_to: u16) {
        let content = batch
            .iter()
            .map(|s| s.content.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        match self.runtime.block_on(self.request(content, before_id)) {
            Ok(response) => {
                if let Ok(agent_speech) =
                    self.sqlite
                        .insert_agent_speech(reply_to, self.agent.id, response, self.note_id)
                {
                    let _ = self.app_handle.emit("agentHandled", agent_speech);
                }
            }
            Err(e) => println!("agent `{}` chat request failed, skipping: {e}", self.agent.name),
        }
    }

    fn run_workspace(&self, batch: &[&WhisperContent], before_id: i64) {
        let (workspace, workspace_content) = self.workspace();
        let content = format!(
            "新しい発言です（古い順）。\n\n{}",
            bullet_list(batch.iter().map(|s| s.content.as_str()))
        );
        match self
            .runtime
            .block_on(self.request_with_workspace(content, before_id, workspace_content))
        {
            Ok((response, true)) => {
                if let Ok(agent_workspace) = self.sqlite.upsert_agent_workspace(
                    workspace.map(|w| w.id),
                    response,
                    self.agent.id,
                    self.note_id,
                ) {
                    let _ = self.app_handle.emit("agentWorkspaceHandled", agent_workspace);
                }
            }
            Ok((_, false)) => {}
            Err(e) => println!("agent `{}` workspace request failed, skipping: {e}", self.agent.name),
        }
    }

    pub fn start(&mut self) {
        let wants_chat = self.agent.mode == 0;
        let wants_workspace = self.agent.has_workspace == 1;
        let Ok((mut chat_done, mut workspace_done)) =
            self.sqlite.select_agent_progress(self.note_id, self.agent.id)
        else {
            return;
        };
        let mut chat_since = None;
        let mut workspace_since = None;

        loop {
            let mut waiting = false;
            let mut pending_any = false;

            if wants_chat {
                let pending = self
                    .sqlite
                    .select_whisper_after(self.note_id, chat_done, MAX_BATCH_COUNT)
                    .unwrap_or_default();
                if !pending.is_empty() {
                    pending_any = true;
                    let (batch, last_id) = take_batch(&pending);
                    let kept = meaningful(batch);
                    let more_queued = batch.len() < pending.len();
                    match readiness(char_count(&kept), CHAT_MIN_CHARS, &mut chat_since, CHAT_MAX_WAIT, more_queued) {
                        Readiness::Wait => waiting = true,
                        ready => {
                            if matches!(ready, Readiness::Run) {
                                let reply_to = kept.last().map(|s| s.id).unwrap_or(0);
                                self.run_chat(&kept, chat_done, reply_to);
                            }
                            chat_done = last_id;
                            chat_since = None;
                        }
                    }
                }
            } else {
                chat_done = workspace_done;
            }

            if wants_workspace {
                let pending = self
                    .sqlite
                    .select_whisper_after(self.note_id, workspace_done, MAX_BATCH_COUNT)
                    .unwrap_or_default();
                if !pending.is_empty() {
                    pending_any = true;
                    let (batch, last_id) = take_batch(&pending);
                    let kept = meaningful(batch);
                    let more_queued = batch.len() < pending.len();
                    match readiness(char_count(&kept), WORKSPACE_MIN_CHARS, &mut workspace_since, WORKSPACE_MAX_WAIT, more_queued) {
                        Readiness::Wait => waiting = true,
                        ready => {
                            if matches!(ready, Readiness::Run) {
                                self.run_workspace(&kept, workspace_done);
                            }
                            workspace_done = last_id;
                            workspace_since = None;
                        }
                    }
                }
            } else {
                workspace_done = chat_done;
            }

            let _ = self.sqlite.save_agent_progress(self.note_id, self.agent.id, chat_done, workspace_done);
            let _ = self
                .sqlite
                .mark_speeches_agent_done(self.note_id, chat_done.min(workspace_done));

            if !pending_any {
                break;
            }
            if waiting {
                thread::sleep(POLL_INTERVAL);
            }
        }
        println!("agent `{}`: no more items. Stop loop.", self.agent.name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech(id: u16, content: &str) -> WhisperContent {
        WhisperContent { id, content: content.to_string() }
    }

    #[test]
    fn noise_detection() {
        for text in ["", "  。", "あ", "えーと、あのー", "うん。はい。", "ご視聴ありがとうございました。", "Thank you for watching!", "ああああああ", "……"] {
            assert!(is_noise(text), "{text}");
        }
        for text in ["今日の議題は予算です", "はい、それで大丈夫です", "コーヒー", "OK"] {
            assert!(!is_noise(text), "{text}");
        }
    }

    #[test]
    fn meaningful_drops_noise_and_repeats() {
        let speeches = [speech(1, "えー"), speech(2, "予算の話です"), speech(3, "予算の話です。"), speech(4, "次は人員")];
        let kept: Vec<u16> = meaningful(&speeches).iter().map(|s| s.id).collect();
        assert_eq!(kept, vec![2, 4]);
    }

    #[test]
    fn readiness_waits_for_short_text() {
        let mut since = None;
        assert!(matches!(readiness(0, 12, &mut since, CHAT_MAX_WAIT, false), Readiness::Skip));
        assert!(matches!(readiness(3, 12, &mut since, CHAT_MAX_WAIT, false), Readiness::Wait));
        assert!(matches!(readiness(3, 12, &mut since, Duration::ZERO, false), Readiness::Run));
        assert!(matches!(readiness(20, 12, &mut None, CHAT_MAX_WAIT, false), Readiness::Run));
    }

    #[test]
    fn batch_is_capped_by_chars() {
        let long = "あ".repeat(800);
        let pending = [speech(1, &long), speech(2, &long), speech(3, "x")];
        let (batch, last) = take_batch(&pending);
        assert_eq!(batch.len(), 2);
        assert_eq!(last, 2);
    }
}
