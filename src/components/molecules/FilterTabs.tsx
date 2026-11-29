import { useEffect } from "react"
import { useRecoilState, useRecoilValue } from "recoil";
import { speechFilterState } from '../../store/atoms/speechFilterState'
import { speechHistoryState } from "../../store/atoms/speechHistoryState";
import { selectedNoteState } from "../../store/atoms/selectedNoteState";

const FilterTabs = (): JSX.Element => {
    const [filter, setFilterTarget] = useRecoilState(speechFilterState)
    const selectedNote = useRecoilValue(selectedNoteState)
    const histories = useRecoilValue(speechHistoryState(selectedNote!.note_id))
    const hasSpeech = histories.some(history => history.speech_type === "speech")
    const hasMemo = histories.some(history => history.speech_type === "memo")
    const hasScreenshot = histories.some(history => history.speech_type === "screenshot")
    const hasAction = histories.some(history => history.speech_type === "action")

    useEffect(() => {
        setFilterTarget(null)
    }, [selectedNote]);

    return (
        <div className="tabs">
            <a className={"tab tab-lifted border-none" + (filter === null ? " tab-active" : "")}
                onClick={() => { setFilterTarget(null); }}>
                全て
            </a>
            <a className={"tab tab-lifted border-none" + (filter === "speech" ? " tab-active" : "") + (!hasSpeech ? " hidden" : "")}
                onClick={() => { setFilterTarget("speech"); }}>
                発言
            </a>
            <a className={"tab tab-lifted border-none" + (filter === "memo" ? " tab-active" : "") + (!hasMemo ? " hidden" : "")}
                onClick={() => { setFilterTarget("memo"); }}>
                メモ
            </a>
            <a className={"tab tab-lifted border-none" + (filter === "screenshot" ? " tab-active" : "") + (!hasScreenshot ? " hidden" : "")}
                onClick={() => { setFilterTarget("screenshot") }}>
                スクリーンショット
            </a>
            <a className={"tab tab-lifted border-none" + (filter === "action" ? " tab-active" : "") + (!hasAction ? " hidden" : "")}
                onClick={() => { setFilterTarget("action") }}>
                アクション
            </a>
        </div>)
}

export { FilterTabs }