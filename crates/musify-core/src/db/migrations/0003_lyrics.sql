-- Lyrics files (`.lrc`) Musify wrote next to downloaded tracks. Only these are deleted with their
-- track; any other `.lrc` in the downloads folder is the user's.
CREATE TABLE download_lyrics (
  -- Path relative to the downloads folder.
  path TEXT PRIMARY KEY
) WITHOUT ROWID;
