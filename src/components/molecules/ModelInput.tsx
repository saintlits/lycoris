import { invoke } from "@tauri-apps/api/core";
import { useEffect, useId, useState } from "react";
import { useRecoilValue } from "recoil";
import { CustomProvider } from "../../store/atoms/chatProvidersState";
import { settingKeyState } from "../../store/atoms/settingKeyState";

export const OPENAI_BASE_URL = "https://api.openai.com/v1";
const OPENAI_CHAT_MODEL = /^(gpt-|chatgpt-|o\d)/;

type ModelInputProps = {
    /** null は OpenAI */
    provider: CustomProvider | null
    value: string
    onChange: (model: string) => void
    placeholder?: string
    disabled?: boolean
}

/** モデル ID の手入力と、プロバイダーからのモデル一覧取得をまとめた入力欄。 */
const ModelInput = ({ provider, value, onChange, placeholder, disabled }: ModelInputProps): JSX.Element => {
    const openaiKey = useRecoilValue(settingKeyState("settingKeyOpenai"));
    const [models, setModels] = useState<string[]>([]);
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState("");
    const listId = useId();
    const isClaudeCode = provider?.kind === "claudeCode";

    useEffect(() => {
        setModels([]);
        setMessage("");
    }, [provider?.id]);

    const fetchModels = async () => {
        setBusy(true);
        setMessage("");
        try {
            const list = await invoke<string[]>("list_custom_models_command", provider
                ? { baseUrl: provider.baseUrl, apiKey: provider.apiKey, kind: provider.kind ?? "openAiCompatible" }
                : { baseUrl: OPENAI_BASE_URL, apiKey: openaiKey, kind: "openAiCompatible" });
            const filtered = provider ? list : list.filter(id => OPENAI_CHAT_MODEL.test(id));
            setModels(filtered);
            if (!filtered.length) setMessage("利用可能なモデルがありません。モデル ID は手入力できます。");
        } catch (error) {
            setMessage(String(error));
        } finally {
            setBusy(false);
        }
    };

    return (
        <div className="space-y-1">
            <div className="flex gap-2">
                <input className="input input-bordered input-sm flex-1 min-w-0" list={listId} value={value} disabled={disabled}
                    placeholder={placeholder} onChange={e => onChange(e.target.value)} aria-label="モデル ID" />
                {!isClaudeCode && <button type="button" className="btn btn-sm" disabled={disabled || busy || (provider ? (provider.kind === "claude" ? !provider.apiKey : !provider.baseUrl) : !openaiKey)}
                    onClick={() => void fetchModels()}>{busy ? "取得中…" : "一覧を取得"}</button>}
            </div>
            <datalist id={listId}>
                {models.map(model => <option key={model} value={model} />)}
            </datalist>
            {models.length > 0 && (
                <select aria-label="取得したモデル" className="select select-bordered select-sm w-full" disabled={disabled}
                    value={models.includes(value) ? value : ""} onChange={e => onChange(e.target.value)}>
                    <option value="" disabled>取得したモデルから選択（{models.length}件）</option>
                    {models.map(model => <option key={model}>{model}</option>)}
                </select>
            )}
            {message && <p role="status" className="text-xs text-error break-words">{message}</p>}
        </div>
    );
};

export { ModelInput };
