-- Additive only: no reparenting or data migration. Existing IDs remain aliases.
CREATE TABLE project_session_memberships (
    session_id TEXT PRIMARY KEY,
    user_id TEXT NOT NULL,
    project_id TEXT,
    thread_id TEXT,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE INDEX project_session_memberships_project_idx ON project_session_memberships(project_id, user_id);
ALTER TABLE bot_thread_deps ADD COLUMN condition TEXT NOT NULL DEFAULT 'result'
    CHECK (condition IN ('result', 'approval'));
CREATE TABLE project_thread_approvals (
    thread_id TEXT PRIMARY KEY REFERENCES bot_threads(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    result_revision INTEGER NOT NULL,
    approved_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- Every change to a thread's result moves its revision, so an approval of an
-- earlier result never releases work, even when both writes land in the same
-- CURRENT_TIMESTAMP second. A result changes when the summary text changes or
-- the thread leaves review/done. Rewriting an unchanged status (status_line
-- refreshes, review -> done) keeps the revision and its approval.
ALTER TABLE bot_threads ADD COLUMN result_revision INTEGER NOT NULL DEFAULT 0;
CREATE TRIGGER project_result_revision AFTER UPDATE OF summary, status ON bot_threads
WHEN OLD.summary IS NOT NEW.summary
  OR (OLD.status IN ('review', 'done') AND NEW.status NOT IN ('review', 'done'))
BEGIN
    UPDATE bot_threads SET result_revision = OLD.result_revision + 1 WHERE id = NEW.id;
    DELETE FROM project_thread_approvals WHERE thread_id = NEW.id;
END;
