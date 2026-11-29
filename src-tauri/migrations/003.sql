ALTER TABLE speeches ADD COLUMN action_context TEXT;

INSERT INTO settings(setting_name, setting_status)
VALUES ('settingRecordingQuality', 'high');
