-- Who has an account. No email and no address: a name, and what checks a
-- password (never the password).
CREATE TABLE users (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  name_key TEXT NOT NULL UNIQUE,
  code TEXT NOT NULL UNIQUE,
  picture TEXT NOT NULL,
  salt TEXT NOT NULL,
  password TEXT NOT NULL,
  recovery TEXT NOT NULL,
  created INTEGER NOT NULL,
  seen INTEGER NOT NULL,
  -- what they chose: online, idle, busy or offline
  status TEXT NOT NULL DEFAULT 'online',
  show_online INTEGER NOT NULL DEFAULT 1,
  show_game INTEGER NOT NULL DEFAULT 1,
  show_hours INTEGER NOT NULL DEFAULT 0,
  show_shared INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;

CREATE TABLE sessions (
  key TEXT PRIMARY KEY,
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  created INTEGER NOT NULL
) WITHOUT ROWID;
CREATE INDEX sessions_user ON sessions(user);

-- A friendship is two rows, one from each side.
CREATE TABLE friends (
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  friend TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  since INTEGER NOT NULL,
  PRIMARY KEY (user, friend)
) WITHOUT ROWID;
CREATE INDEX friends_friend ON friends(friend);

CREATE TABLE requests (
  sender TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  receiver TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  sent INTEGER NOT NULL,
  PRIMARY KEY (sender, receiver)
) WITHOUT ROWID;
CREATE INDEX requests_receiver ON requests(receiver);

CREATE TABLE blocks (
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  blocked TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  PRIMARY KEY (user, blocked)
) WITHOUT ROWID;
CREATE INDEX blocks_blocked ON blocks(blocked);

-- A person's games in one row: {"steam:620": ["Portal 2", minutes]}.
CREATE TABLE games (
  user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  list TEXT NOT NULL
) WITHOUT ROWID;

-- A person's own picture: always a square PNG of 192 pixels.
CREATE TABLE pictures (
  user TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
  hash TEXT NOT NULL,
  image BLOB NOT NULL
) WITHOUT ROWID;

CREATE TABLE activity (
  id INTEGER PRIMARY KEY,
  user TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  kind TEXT NOT NULL,
  game TEXT NOT NULL,
  title TEXT NOT NULL,
  detail TEXT NOT NULL,
  at INTEGER NOT NULL
);
CREATE INDEX activity_user ON activity(user, at);

-- Wrong passwords and other things that are counted.
CREATE TABLE tries (
  what TEXT PRIMARY KEY,
  count INTEGER NOT NULL,
  until INTEGER NOT NULL
) WITHOUT ROWID;
