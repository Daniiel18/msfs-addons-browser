-- (#23) Report threads mirrored with the GitHub issue:
-- · the developer's answers and the pilot's messages (sent from SimFleet
--   versions that say so) are posted as issue comments;
-- · comments the developer writes directly on GitHub reach the pilot.
-- `gh_comment_id` links each message to its comment so none is imported twice.

alter table fleet.bug_report_replies
  add column if not exists gh_comment_id bigint unique;
