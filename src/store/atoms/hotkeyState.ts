import { atom } from "recoil";

export const hotkeyLabels = {
    record: "録音開始",
    screenshot: "スクリーンショット",
};

export type HotkeyAction = keyof typeof hotkeyLabels;
export type HotkeyBinding = { shortcut: string; global: boolean };
export type HotkeySettings = {
    bindings: Partial<Record<HotkeyAction, HotkeyBinding>>;
    errors: Partial<Record<HotkeyAction, string>>;
};

export const hotkeyState = atom<HotkeySettings | null>({
    key: "hotkeyState",
    default: null,
});

export function shortcutFromEvent(event: KeyboardEvent): string | null {
    if (event.isComposing || !/^(Key[A-Z]|Digit[0-9]|F(?:[1-9]|1[0-9]|20)|Arrow(?:Up|Down|Left|Right)|Space|Enter)$/.test(event.code)) return null;
    if (!event.metaKey && !event.ctrlKey && !event.altKey && !event.code.match(/^F\d/)) return null;
    return [
        event.metaKey && "Super",
        event.ctrlKey && "Ctrl",
        event.altKey && "Alt",
        event.shiftKey && "Shift",
        event.code,
    ].filter(Boolean).join("+");
}
