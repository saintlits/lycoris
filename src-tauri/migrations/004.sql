ALTER TABLE agents ADD COLUMN provider_id TEXT;
ALTER TABLE agents ADD COLUMN model TEXT;

CREATE TABLE agent_progress (
    note_id INTEGER NOT NULL,
    agent_id INTEGER NOT NULL,
    last_chat_speech_id INTEGER NOT NULL DEFAULT 0,
    last_workspace_speech_id INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (note_id, agent_id),
    FOREIGN KEY(note_id) REFERENCES notes(id) ON DELETE CASCADE,
    FOREIGN KEY(agent_id) REFERENCES agents(id) ON DELETE CASCADE
);
