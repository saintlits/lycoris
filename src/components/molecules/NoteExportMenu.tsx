import { Menu, MenuItem } from "@szhsin/react-menu";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import { useState } from "react";
import { toast } from "react-toastify";
import { useRecoilValue } from "recoil";
import dayjs from "../../lib/dayjs";
import { speechFilterState } from "../../store/atoms/speechFilterState";
import { SpeechHistoryType } from "../../type/SpeechHistory.type";
import { Download } from "../atoms/Download";

const speechLabels = {
    speech: "発言",
    memo: "メモ",
    screenshot: "スクリーンショット",
    action: "アクション",
};

function csvCell(value: string | null | undefined): string {
    return '"' + (value ?? "").replaceAll('"', '""') + '"';
}

export function NoteExportMenu({ noteId, title, histories, includeActionColumn, recording }: {
    noteId: number;
    title: string;
    histories: SpeechHistoryType[];
    includeActionColumn: boolean;
    recording: boolean;
}) {
    const filter = useRecoilValue(speechFilterState);
    const [busy, setBusy] = useState(false);
    const filename = Array.from(title.replace(/[<>:"/\\|?*\u0000-\u001F]/g, "_").trim()).slice(0, 60).join("") || `note-${noteId}`;

    const exportFile = async (format: "csv" | "audio") => {
        setBusy(true);
        try {
            if (format === "csv") {
                const twoColumns = includeActionColumn || histories.some(history => history.speech_type === "action");
                const header = twoColumns ? "日付,種別,内容1,内容2" : "日付,種別,内容";
                const rows = histories.filter(history => !filter || history.speech_type === filter).map(history => {
                    const date = dayjs.unix(history.created_at_unixtime).format("YYYY-M-D H:mm");
                    const cells = [date, speechLabels[history.speech_type] ?? "不明", csvCell(history.content)];
                    if (twoColumns) cells.push(csvCell(history.content_2));
                    return cells.join(",");
                });
                const path = await save({
                    defaultPath: `${filename}_${filter ?? "all"}.csv`,
                    filters: [{ name: "CSV", extensions: ["csv"] }],
                });
                if (path) {
                    await writeTextFile(path, "\uFEFF" + [header, ...rows].join("\r\n"));
                    toast.success("会話を CSV に保存しました。");
                }
            } else {
                const result = await invoke<{ exported: number; missing: number } | null>("export_note_audio_command", {
                    noteId,
                    fileName: `${filename}_audio.wav`,
                });
                if (result?.missing) {
                    toast.warning(`${result.exported} 件の音声を保存しました。${result.missing} 件の音声ファイルが見つかりませんでした。`);
                } else if (result) {
                    toast.success(`${result.exported} 件の音声を 1 つの WAV に保存しました。`);
                }
            }
        } catch (error) {
            toast.error(`エクスポートできませんでした。 ${String(error)}`);
        } finally {
            setBusy(false);
        }
    };

    return (
        <Menu
            portal
            align="end"
            direction="bottom"
            menuButton={<button type="button" className="text-slate-500 hover:text-slate-800 mr-4 disabled:opacity-50" title="エクスポート" aria-label="エクスポート" disabled={busy}><Download /></button>}
        >
            <MenuItem onClick={() => void exportFile("csv")}>会話を CSV に保存</MenuItem>
            <MenuItem disabled={recording} onClick={() => void exportFile("audio")}>録音を時系列で結合して保存（WAV）</MenuItem>
        </Menu>
    );
}
