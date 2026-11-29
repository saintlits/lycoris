import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import { useRecoilState } from "recoil";
import { HotkeyAction, HotkeyBinding, HotkeySettings, hotkeyLabels, hotkeyState, shortcutFromEvent } from "../../store/atoms/hotkeyState";

function displayShortcut(shortcut: string) {
    return shortcut.replace(/Super\+/g, "⌘+").replace(/(?:Key|Digit)/g, "");
}

function HotkeyRow({ action, binding, registrationError, save, busy }: {
    action: HotkeyAction;
    binding?: HotkeyBinding;
    registrationError?: string;
    save: (action: HotkeyAction, binding: HotkeyBinding | null) => Promise<boolean>;
    busy: boolean;
}) {
    const [shortcut, setShortcut] = useState(binding?.shortcut ?? "");
    const [global, setGlobal] = useState(binding?.global ?? false);
    const [invalid, setInvalid] = useState(false);
    const label = hotkeyLabels[action];
    const changed = shortcut !== binding?.shortcut || global !== binding?.global;

    return (
        <div className="space-y-2 border-b pb-4 last:border-b-0">
            <h3 className="font-medium">{label}</h3>
            <div className="flex flex-wrap items-center gap-2">
                <input
                    type="text"
                    className="input input-bordered input-sm w-52 cursor-pointer"
                    aria-label={`${label}のキー入力`}
                    data-hotkey-capture
                    placeholder="キーを押して入力"
                    value={displayShortcut(shortcut)}
                    readOnly
                    disabled={busy}
                    onKeyDown={event => {
                        if (event.key === "Tab") return;
                        event.preventDefault();
                        event.stopPropagation();
                        if (event.key === "Escape") {
                            event.currentTarget.blur();
                            return;
                        }
                        if (event.repeat || ["Meta", "Control", "Alt", "Shift"].includes(event.key)) return;
                        const value = shortcutFromEvent(event.nativeEvent);
                        setInvalid(!value);
                        if (value) setShortcut(value);
                    }}
                />
                <select aria-label={`${label}の適用範囲`} className="select select-bordered select-sm" value={global ? "global" : "app"} disabled={busy} onChange={event => setGlobal(event.target.value === "global")}>
                    <option value="app">アプリ内</option>
                    <option value="global">グローバル</option>
                </select>
                <button type="button" className="btn btn-primary btn-sm" disabled={busy || !shortcut || (!changed && !registrationError)} onClick={() => {
                    setInvalid(false);
                    void save(action, { shortcut, global });
                }}>保存</button>
                <button type="button" className="btn btn-ghost btn-sm" disabled={busy || (!binding && !shortcut)} onClick={async () => {
                    if (binding && !await save(action, null)) return;
                    setShortcut("");
                    setInvalid(false);
                }}>解除</button>
            </div>
            {invalid && <p role="status" className="text-sm text-error">Command、Control、Option のいずれかを含む組み合わせ、またはファンクションキーを押してください。</p>}
            {registrationError && <p role="status" className="text-sm text-error">{registrationError}</p>}
        </div>
    );
}

export function SettingHotkeys() {
    const [settings, setSettings] = useRecoilState(hotkeyState);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState("");

    const save = async (action: HotkeyAction, binding: HotkeyBinding | null) => {
        setBusy(true);
        setError("");
        try {
            setSettings(await invoke<HotkeySettings>("save_hotkey_command", { action, binding }));
            return true;
        } catch (error) {
            setError(String(error));
            return false;
        } finally {
            setBusy(false);
        }
    };

    return (
        <section className="mt-2 px-5 py-6 border bg-white/60 drop-shadow-md rounded-lg">
            <h2 className="text-xl mb-4">ホットキー</h2>
            <p className="text-sm mb-4">グローバルに設定すると、Lycoris が背面にあるときも選択中の会話で実行できます。スクリーンショットを撮るには、撮影する画面を会話画面で選択してください。</p>
            {settings ? <div className="space-y-4">
                {(Object.keys(hotkeyLabels) as HotkeyAction[]).map(action =>
                    <HotkeyRow key={action} action={action} binding={settings.bindings[action]} registrationError={settings.errors[action]} save={save} busy={busy} />
                )}
            </div> : <p role="status" className="text-sm">ホットキー設定を読み込んでいます。</p>}
            {error && <p role="alert" className="text-sm text-error mt-3">{error}</p>}
        </section>
    );
}
