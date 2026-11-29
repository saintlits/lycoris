import { invoke } from "@tauri-apps/api/core";
import { FormEvent, useState } from "react";
import { useRecoilState } from "recoil";
import clipboard from "tauri-plugin-clipboard-api";
import { ChatProviders, CustomProvider, chatProvidersState } from "../../store/atoms/chatProvidersState";

const emptyProvider = { id: "", name: "", baseUrl: "", apiKey: "", model: "" };
const inputClass = "input input-bordered input-sm w-full";
const claudeLoginCommand = "claude auth login";

const SettingChatProviders = (): JSX.Element => {
    const [settings, setSettings] = useRecoilState(chatProvidersState);
    const [draft, setDraft] = useState<CustomProvider | null>(null);
    const [models, setModels] = useState<string[]>([]);
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState("");

    if (!settings) {
        return <p role="status" className="text-sm">プロバイダー設定を読み込んでいます。</p>;
    }

    const edit = (provider: CustomProvider | null) => {
        setDraft(provider);
        setModels([]);
        setMessage("");
    };

    const run = async (operation: () => Promise<void>) => {
        setMessage("");
        setBusy(true);
        try {
            await operation();
        } catch (error) {
            setMessage(String(error));
        } finally {
            setBusy(false);
        }
    };

    const save = async (next: ChatProviders) => {
        await invoke("save_chat_providers_command", { settings: next });
        setSettings(next);
    };

    const update = (field: keyof CustomProvider, value: string) => {
        if (field === "baseUrl" || field === "apiKey") setModels([]);
        setDraft(current => current && { ...current, [field]: value });
    };

    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (!draft) return;

        void run(async () => {
            const provider = {
                id: draft.id || Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-"),
                name: draft.name.trim(),
                kind: draft.kind,
                thinking: isCompatible ? draft.thinking : undefined,
                baseUrl: draft.baseUrl.trim(),
                apiKey: isClaudeCode ? "" : draft.apiKey.trim(),
                model: draft.model.trim(),
            };
            const providers = draft.id
                ? settings.providers.map(item => item.id === draft.id ? provider : item)
                : [...settings.providers, provider];
            await save({ ...settings, providers });
            edit(null);
        });
    };

    const isClaudeCode = draft?.kind === "claudeCode";
    const isCompatible = !draft?.kind || draft.kind === "openAiCompatible";

    return (
        <div className="space-y-4">
            <p className="text-sm">Claude や oMLX などを登録できます。選択したモデルはチャット、発話サジェスト、エージェントに使われます。</p>
            <label className="flex flex-wrap gap-2 items-center">
                利用するプロバイダー
                <select className="select select-bordered select-sm" value={settings.activeId ?? ""} disabled={busy} onChange={event => {
                    const activeId = event.target.value || null;
                    void run(() => save({ ...settings, activeId }));
                }}>
                    <option value="">OpenAI</option>
                    {settings.providers.map(provider => <option key={provider.id} value={provider.id}>{provider.name}</option>)}
                </select>
            </label>
            {settings.providers.map(provider => (
                <div key={provider.id} className="flex items-center justify-between gap-3 border-b pb-2">
                    <div className="min-w-0">
                        <p className="font-medium break-words">{provider.name}</p>
                        <p className="text-sm break-all">{provider.model}</p>
                    </div>
                    <button type="button" className="btn btn-ghost btn-sm" disabled={busy} onClick={() => edit(provider)} aria-label={`${provider.name} を編集`}>編集</button>
                </div>
            ))}
            {draft ? (
                <form className="space-y-3 rounded-lg border p-4" onSubmit={submit}>
                    <fieldset disabled={busy} className="space-y-3">
                        <label className="block space-y-1">
                            <span>接続方法</span>
                            <select className="select select-bordered select-sm w-full" value={draft.kind ?? "openAiCompatible"} onChange={event => {
                                const kind = event.target.value as CustomProvider["kind"];
                                edit({ ...draft, kind, baseUrl: "", apiKey: "", model: kind === "claudeCode" ? "sonnet" : "", thinking: undefined });
                            }}>
                                <option value="openAiCompatible">OpenAI 互換（oMLX など）</option>
                                <option value="claude">Claude（API キー）</option>
                                <option value="claudeCode">Claude Code（サブスクリプション）</option>
                            </select>
                        </label>
                        <label className="block space-y-1">
                            <span>プロバイダー名</span>
                            <input className={inputClass} value={draft.name} onChange={event => update("name", event.target.value)} required placeholder={isCompatible ? "oMLX" : "Claude"} />
                        </label>
                        {isCompatible && <label className="block space-y-1">
                            <span>Base URL</span>
                            <input className={inputClass} type="url" value={draft.baseUrl} onChange={event => update("baseUrl", event.target.value)} required placeholder="http://127.0.0.1:8000/v1" />
                        </label>}
                        {isClaudeCode ? <div className="space-y-2 text-sm">
                            <p>最新版の <a className="link link-primary" href="https://code.claude.com/docs/en/quickstart" target="_blank" rel="noreferrer">Claude Code</a> をインストールし、ターミナルで <code>{claudeLoginCommand}</code> を実行してください。ブラウザーで Claude Pro などの有料アカウントにログインします。</p>
                            <div className="flex flex-wrap gap-2">
                                <button type="button" className="btn btn-sm" onClick={() => void run(async () => {
                                    await clipboard.writeText(claudeLoginCommand);
                                    setMessage("ログインコマンドをコピーしました。");
                                })}>ログインコマンドをコピー</button>
                                <button type="button" className="btn btn-sm" onClick={() => void run(async () => {
                                    await invoke("check_claude_code_auth_command");
                                    setMessage("Claude のサブスクリプションでログイン済みです。");
                                })}>ログイン状態を確認</button>
                            </div>
                        </div> : <label className="block space-y-1">
                            <span>{draft.kind === "claude" ? "Anthropic API キー" : "API キー（任意）"}</span>
                            <input className={inputClass} type="password" autoComplete="off" value={draft.apiKey} required={draft.kind === "claude"} onChange={event => update("apiKey", event.target.value)} />
                        </label>}
                        <label className="block space-y-1">
                            <span>{isClaudeCode ? "モデル名またはモデル ID" : "モデル ID"}</span>
                            <input className={inputClass} value={draft.model} onChange={event => update("model", event.target.value)} required />
                        </label>
                        {!isClaudeCode && <div className="flex flex-wrap items-center gap-2">
                            <button type="button" className="btn btn-sm" disabled={draft.kind === "claude" ? !draft.apiKey.trim() : !draft.baseUrl.trim()} onClick={() => void run(async () => {
                                setModels([]);
                                const list = await invoke<string[]>("list_custom_models_command", { baseUrl: draft.baseUrl, apiKey: draft.apiKey, kind: draft.kind ?? "openAiCompatible" });
                                setModels(list);
                                if (!list.length) setMessage("利用可能なモデルがありません。モデル ID は手入力できます。");
                            })}>モデル一覧を取得</button>
                            {models.length > 0 && (
                                <select aria-label="取得したモデル" className="select select-bordered select-sm max-w-full" value={models.includes(draft.model) ? draft.model : ""} onChange={event => update("model", event.target.value)}>
                                    <option value="" disabled>モデルを選択</option>
                                    {models.map(model => <option key={model}>{model}</option>)}
                                </select>
                            )}
                        </div>}
                        {isCompatible && <label className="block space-y-1">
                            <span>思考レベル（oMLX 対応モデル）</span>
                            <select className="select select-bordered select-sm w-full" value={draft.thinking ?? "default"} onChange={event => update("thinking", event.target.value)}>
                                <option value="default">モデルの既定値</option>
                                <option value="off">オフ</option>
                                <option value="low">低</option>
                                <option value="medium">中</option>
                                <option value="high">高</option>
                                <option value="max">最大</option>
                            </select>
                        </label>}
                        <div className="flex flex-wrap gap-2">
                            <button type="submit" className="btn btn-primary btn-sm">保存</button>
                            <button type="button" className="btn btn-sm" onClick={() => edit(null)}>キャンセル</button>
                            {draft.id && <button type="button" className="btn btn-ghost btn-sm text-error" onClick={() => void run(async () => {
                                await save({
                                    activeId: settings.activeId === draft.id ? null : settings.activeId,
                                    providers: settings.providers.filter(provider => provider.id !== draft.id),
                                });
                                edit(null);
                            })}>削除</button>}
                        </div>
                    </fieldset>
                </form>
            ) : <button type="button" className="btn btn-sm" disabled={busy} onClick={() => edit(emptyProvider)}>プロバイダーを追加</button>}
            {message && <p role="status" className="text-sm">{message}</p>}
        </div>
    );
};

export { SettingChatProviders };
