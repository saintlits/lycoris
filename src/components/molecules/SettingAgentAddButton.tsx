type SettingAgentAddButtonProps = {
    onClick: () => void
}

const SettingAgentAddButton = ({ onClick }: SettingAgentAddButtonProps): JSX.Element => (
    <div className="flex items-center">
        <button
            className="btn text-primary bg-base-100 border border-solid border-neutral-300"
            onClick={(e) => {
                e.stopPropagation();
                onClick();
            }}>
            <svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" strokeWidth={1.5} stroke="currentColor" className="size-5">
                <path strokeLinecap="round" strokeLinejoin="round" d="M12 4.5v15m7.5-7.5h-15" />
            </svg>
            エージェントを追加</button>
    </div>
)

export { SettingAgentAddButton }
