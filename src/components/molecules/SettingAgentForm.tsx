import { invoke } from "@tauri-apps/api/core";
import { forwardRef, useImperativeHandle, useRef, useState } from "react";
import { useRecoilValue } from "recoil";
import { toast } from "react-toastify";
import { Agent } from "../../type/Agent.type";
import { activeCustomProviderState, chatProvidersState } from "../../store/atoms/chatProvidersState";
import { ModelInput } from "./ModelInput";

/** エージェントが OpenAI を明示的に使う場合のプロバイダー ID（バックエンドと共通）。 */
export const OPENAI_PROVIDER_ID = "openai";

type RawAgent = Omit<Agent, "tool_list"> & { tool_list: string | string[] };

export const toAgent = (raw: RawAgent): Agent => ({
    ...raw,
    tool_list: Array.isArray(raw.tool_list) ? raw.tool_list : raw.tool_list ? raw.tool_list.split(",") : [],
    provider_id: raw.provider_id ?? "",
    model: raw.model ?? "",
});

export type SettingAgentFormHandle = {
    open: (agent?: Agent) => void
}

type SettingAgentFormProps = {
    agents: Agent[]
    onSaved: (agent: Agent, isNew: boolean) => void
}

const empty = { name: "", rolePrompt: "", mode: 0, hasWorkspace: 0, toolList: "", refRecentConversation: 0, providerId: "", model: "" };

/** エージェントの追加・編集ダイアログ。 */
const SettingAgentForm = forwardRef<SettingAgentFormHandle, SettingAgentFormProps>(({ agents, onSaved }, ref) => {
    const dialogRef = useRef<HTMLDialogElement>(null);
    const [editingId, setEditingId] = useState<number | null>(null);
    const [form, setForm] = useState(empty);
    const [busy, setBusy] = useState(false);
    const providers = useRecoilValue(chatProvidersState);
    const activeProvider = useRecoilValue(activeCustomProviderState);

    useImperativeHandle(ref, () => ({
        open: (agent?: Agent) => {
            setEditingId(agent?.id ?? null);
            setForm(agent ? {
                name: agent.name,
                rolePrompt: agent.role_prompt,
                mode: agent.mode,
                hasWorkspace: agent.has_workspace,
                toolList: agent.tool_list.join(","),
                refRecentConversation: agent.ref_recent_conversation,
                providerId: agent.provider_id,
                model: agent.model,
            } : empty);
            dialogRef.current?.showModal();
        },
    }));

    const close = () => {
        dialogRef.current?.close();
        setForm(empty);
        setEditingId(null);
    };

    const set = <K extends keyof typeof empty>(key: K, value: (typeof empty)[K]) => setForm(prev => ({ ...prev, [key]: value }));

    const name = form.name.trim();
    const isNameExists = agents.some(agent => agent.name === name && agent.id !== editingId);
    const invalid = name === "" || form.rolePrompt.trim() === "" || isNameExists;

    // 選択中のプロバイダー（null は OpenAI）と、モデル未指定時に使われるモデル
    const inherit = form.providerId === "";
    const selected = inherit
        ? activeProvider
        : form.providerId === OPENAI_PROVIDER_ID ? null : providers?.providers.find(p => p.id === form.providerId) ?? null;
    const missingProvider = !inherit && form.providerId !== OPENAI_PROVIDER_ID && !selected;
    const defaultModel = selected ? selected.model : "gpt-4.1";

    const save = async () => {
        if (invalid || busy || missingProvider) return;
        setBusy(true);
        const args = {
            name,
            hasWorkspace: form.hasWorkspace,
            mode: form.mode,
            rolePrompt: form.rolePrompt,
            toolList: form.toolList,
            refRecentConversation: form.refRecentConversation,
            providerId: form.providerId,
            // 全体設定に従う場合、モデルも全体設定に従う
            model: inherit ? "" : form.model.trim(),
        };
        try {
            const saved = editingId === null
                ? await invoke<RawAgent>("insert_agent_command", args)
                : await invoke<RawAgent>("update_agent_command", { id: editingId, ...args });
            onSaved(toAgent(saved), editingId === null);
            close();
        } catch (e) {
            console.error(e);
            toast.error(`エージェントを保存できませんでした: ${e}`);
        } finally {
            setBusy(false);
        }
    };

    return (
        <dialog ref={dialogRef} className="modal cursor-default"
            onClick={e => { e.stopPropagation(); if (e.target === dialogRef.current) close(); }}>
            <div className="modal-box">
                <h3 className="font-bold text-lg">{editingId === null ? "エージェントの追加" : "エージェントの編集"}</h3>
                <div className="flex flex-col">
                    <label className="label"><span className="label-text">エージェント名</span></label>
                    <input type="text" className="p-2.5 h-full rounded-2xl input input-bordered focus:outline-none"
                        value={form.name} onChange={e => set("name", e.target.value)} />
                    {isNameExists && <p className="text-xs text-error mt-1">同じ名前のエージェントがあります。</p>}
                    <label className="label"><span className="label-text">役割</span></label>
                    <textarea rows={6} className="p-2.5 h-full rounded-2xl input input-bordered focus:outline-none"
                        value={form.rolePrompt} onChange={e => set("rolePrompt", e.target.value)} />
                    <div className="flex flex-col gap-2 w-full mt-4">
                        <div className="flex">
                            <label className="label w-1/2"><span className="label-text">ワークスペース</span></label>
                            <select className="select select-bordered w-full max-w-xs" value={form.hasWorkspace}
                                onChange={e => {
                                    const value = parseInt(e.target.value);
                                    if (form.mode === 1 && value === 0) {
                                        toast.error("返答しないモードではワークスペースを無効にできません");
                                        return;
                                    }
                                    set("hasWorkspace", value);
                                }}>
                                <option value="0">無効</option>
                                <option value="1">有効</option>
                            </select>
                        </div>
                        <div className="flex">
                            <label className="label w-1/2"><span className="label-text">モード</span></label>
                            <select className="select select-bordered w-full max-w-xs" value={form.mode}
                                onChange={e => {
                                    const value = parseInt(e.target.value);
                                    if (form.hasWorkspace === 0 && value === 1) {
                                        toast.error("ワークスペースを無効にしている場合、返答しないモードは選択できません");
                                        return;
                                    }
                                    set("mode", value);
                                }}>
                                <option value="0">発言ごとに返答</option>
                                <option value="1">返答しない</option>
                            </select>
                        </div>
                        <div className="flex">
                            <label className="label w-1/2"><span className="label-text">直近の会話を参照</span></label>
                            <select className="select select-bordered w-full max-w-xs" value={form.refRecentConversation}
                                onChange={e => set("refRecentConversation", parseInt(e.target.value))}>
                                <option value="0">無効</option>
                                <option value="1">有効</option>
                            </select>
                        </div>
                        <div className="flex">
                            <label className="label w-1/2"><span className="label-text">プロバイダー</span></label>
                            <select className="select select-bordered w-full max-w-xs" value={missingProvider ? "__missing" : form.providerId}
                                onChange={e => setForm(prev => ({ ...prev, providerId: e.target.value, model: "" }))}>
                                <option value="">全体設定に従う（{activeProvider ? activeProvider.name : "OpenAI"}）</option>
                                <option value={OPENAI_PROVIDER_ID}>OpenAI</option>
                                {providers?.providers.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
                                {missingProvider && <option value="__missing" disabled>削除されたプロバイダー</option>}
                            </select>
                        </div>
                        {!inherit && !missingProvider && <div className="flex">
                            <label className="label w-1/2 items-start"><span className="label-text">モデル</span></label>
                            <div className="w-full max-w-xs">
                                <ModelInput provider={selected} value={form.model} onChange={value => set("model", value)}
                                    placeholder={`未入力: ${defaultModel}`} />
                            </div>
                        </div>}
                        <p className="text-xs text-black/50">
                            {inherit
                                ? `現在は ${activeProvider ? `${activeProvider.name} / ${activeProvider.model}` : `OpenAI / gpt-4.1`} を使います。`
                                : missingProvider ? "選択されていたプロバイダーが削除されています。選び直してください。"
                                : "このエージェントだけ別のプロバイダー・モデルを使います。"}
                        </p>
                    </div>
                </div>
                <div className="modal-action">
                    <button type="button" className="btn mr-2" onClick={close}>キャンセル</button>
                    <button type="button" className={`btn text-primary ${invalid || busy || missingProvider ? "btn-disabled" : ""}`}
                        onClick={() => void save()}>{editingId === null ? "追加" : "保存"}</button>
                </div>
            </div>
        </dialog>
    );
});

export { SettingAgentForm };
