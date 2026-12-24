// Friends, requests, blocks, and what each may see of the other. Every
// privacy switch is applied here, before anything leaves the server.

import { limit, me, nameKey } from "./accounts.js";
import { answer, line, read, Refused } from "./util.js";

const DAY = 24 * 60 * 60 * 1000;
const FRIENDS = 200;
const WAITING = 50;
const GAMES = 3000;
const ACTIVITY = 20;
const KINDS = new Set(["started", "achievement", "hours", "finished"]);
/** Only a store's games: others stay on the player's PC. */
const GAME = /^(steam|epic|riot|ea|ubisoft|gog):[A-Za-z0-9_.-]{1,80}$/;

const STATUS = new Set(["online", "idle", "busy", "offline"]);

/** What friends may know of a person's presence. */
export function presence(person, now) {
  if (!person.show_online) return { state: "offline" };
  // "Offline" is told as if they had left when they chose it
  if (!now || person.status === "offline") return { state: "offline", seen: person.seen };
  const busy = person.status === "busy";
  if (now.game && person.show_game) return { state: "playing", busy, game: now.game };
  if (busy) return { state: "busy" };
  return { state: now.away || person.status === "idle" ? "away" : "online" };
}

const card = (row) => ({ id: row.id, name: row.name, picture: row.picture });

export async function friendIds(env, user) {
  const { results } = await env.DB.prepare("SELECT friend FROM friends WHERE user = ?")
    .bind(user)
    .all();
  return results.map((row) => row.friend);
}

/** Everything the friends list shows. */
export async function overview(env, hub, { row }) {
  const [friends, incoming, outgoing] = await env.DB.batch([
    env.DB.prepare(
      `SELECT users.id, name, picture, seen, status, show_online, show_game
       FROM friends JOIN users ON users.id = friends.friend WHERE friends.user = ?`,
    ).bind(row.id),
    env.DB.prepare(
      `SELECT users.id, name, picture, sent
       FROM requests JOIN users ON users.id = sender WHERE receiver = ? ORDER BY sent DESC`,
    ).bind(row.id),
    env.DB.prepare(
      `SELECT users.id, name, picture, sent
       FROM requests JOIN users ON users.id = receiver WHERE sender = ? ORDER BY sent DESC`,
    ).bind(row.id),
  ]);
  const now = await hub.present(friends.results.map((friend) => friend.id));
  const asked = (request) => ({ ...card(request), sent: request.sent });
  return answer({
    me: me(row),
    friends: friends.results.map((friend) => ({
      ...card(friend),
      presence: presence(friend, now[friend.id]),
    })),
    incoming: incoming.results.map(asked),
    outgoing: outgoing.results.map((request) => ({
      ...asked(request),
      picture: `letter:${request.picture.split(":").at(-1)}`,
    })),
  });
}

const parsed = (row) => (row ? JSON.parse(row.list) : {});

/** One friend's page. */
export async function profile(env, hub, { row }, id) {
  const friend = await env.DB.prepare(
    `SELECT users.* FROM friends JOIN users ON users.id = friends.friend
     WHERE friends.user = ? AND friends.friend = ?`,
  )
    .bind(row.id, id)
    .first();
  if (!friend) throw new Refused(404, "not_a_friend");
  const [mine, theirs, activity] = await env.DB.batch([
    env.DB.prepare("SELECT list FROM games WHERE user = ?").bind(row.id),
    env.DB.prepare("SELECT list FROM games WHERE user = ?").bind(id),
    env.DB.prepare(
      "SELECT kind, game, title, detail, at FROM activity WHERE user = ? ORDER BY at DESC LIMIT ?",
    ).bind(id, ACTIVITY),
  ]);
  const their = parsed(theirs.results[0]);
  const page = {
    ...card(friend),
    presence: presence(friend, (await hub.present([id]))[id]),
  };
  // both must agree: a shared game says something about each of them
  if (friend.show_shared && row.show_shared) {
    const own = parsed(mine.results[0]);
    page.shared = Object.keys(their)
      .filter((key) => key in own)
      .map((key) => ({
        game: key,
        title: their[key][0],
        ...(friend.show_hours ? { minutes: their[key][1] } : {}),
      }));
  }
  if (friend.show_hours) {
    page.minutes = Object.values(their).reduce((sum, [, minutes]) => sum + minutes, 0);
  }
  if (friend.show_game) {
    page.activity = activity.results.filter((event) => friend.show_hours || event.kind !== "hours");
  }
  return answer(page);
}

async function person(env, id) {
  if (typeof id !== "string" || !/^[0-9a-f]{24}$/.test(id)) return null;
  return env.DB.prepare("SELECT * FROM users WHERE id = ?").bind(id).first();
}

const blocked = (env, a, b) =>
  env.DB.prepare(
    "SELECT 1 FROM blocks WHERE (user = ?1 AND blocked = ?2) OR (user = ?2 AND blocked = ?1)",
  )
    .bind(a, b)
    .first();

/** Finds one person by their whole name or code: nobody can look around. */
export async function find(env, { row }, text) {
  await limit(env, `find:${row.id}`, 60, DAY / 24);
  const wanted = line(text, 40);
  const found =
    wanted &&
    (await env.DB.prepare("SELECT * FROM users WHERE name_key = ?1 OR code = ?2")
      .bind(nameKey(wanted), wanted.toUpperCase().replace(/\s+/g, "-"))
      .first());
  if (!found || found.id === row.id || (await blocked(env, row.id, found.id))) {
    throw new Refused(404, "nobody");
  }
  // a stranger's own picture isn't shown to whoever looks for a name
  const color = found.picture.split(":").at(-1);
  return answer({ ...card(found), picture: `letter:${color}` });
}

export async function ask(request, env, { row }) {
  const { id } = await read(request, 500);
  await limit(env, `ask:${row.id}`, 30, DAY);
  const other = await person(env, id);
  if (!other || other.id === row.id || (await blocked(env, row.id, other.id))) {
    throw new Refused(404, "nobody");
  }
  const [friend, theirs, count, waiting] = await env.DB.batch([
    env.DB.prepare("SELECT 1 FROM friends WHERE user = ? AND friend = ?").bind(row.id, id),
    env.DB.prepare("SELECT 1 FROM requests WHERE sender = ? AND receiver = ?").bind(id, row.id),
    env.DB.prepare("SELECT COUNT(*) AS n FROM requests WHERE sender = ?").bind(row.id),
    env.DB.prepare("SELECT COUNT(*) AS n FROM requests WHERE receiver = ?").bind(id),
  ]);
  if (friend.results.length) throw new Refused(409, "already_friends");
  // both asked: they are friends
  if (theirs.results.length) return accept(env, { row }, id);
  if (count.results[0].n >= WAITING || waiting.results[0].n >= WAITING) {
    throw new Refused(429, "too_many_requests");
  }
  await env.DB.prepare(
    "INSERT INTO requests (sender, receiver, sent) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
  )
    .bind(row.id, id, Date.now())
    .run();
  return { tell: [row.id, id], response: answer({}, 201) };
}

export async function accept(env, { row }, id) {
  const [request, mine, theirs] = await env.DB.batch([
    env.DB.prepare("SELECT 1 FROM requests WHERE sender = ? AND receiver = ?").bind(id, row.id),
    env.DB.prepare("SELECT COUNT(*) AS n FROM friends WHERE user = ?").bind(row.id),
    env.DB.prepare("SELECT COUNT(*) AS n FROM friends WHERE user = ?").bind(id),
  ]);
  if (!request.results.length) throw new Refused(404, "no_request");
  if (mine.results[0].n >= FRIENDS || theirs.results[0].n >= FRIENDS) {
    throw new Refused(409, "too_many_friends");
  }
  const now = Date.now();
  const add = env.DB.prepare(
    "INSERT INTO friends (user, friend, since) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
  );
  await env.DB.batch([
    add.bind(row.id, id, now),
    add.bind(id, row.id, now),
    env.DB.prepare(
      "DELETE FROM requests WHERE (sender = ?1 AND receiver = ?2) OR (sender = ?2 AND receiver = ?1)",
    ).bind(row.id, id),
  ]);
  return { tell: [row.id, id], response: answer({}) };
}

/** Declines theirs or takes back one's own. */
export async function drop(env, { row }, id) {
  await env.DB.prepare(
    "DELETE FROM requests WHERE (sender = ?1 AND receiver = ?2) OR (sender = ?2 AND receiver = ?1)",
  )
    .bind(row.id, id)
    .run();
  return { tell: [row.id, id], response: answer({}) };
}

const part = (env, a, b) => [
  env.DB.prepare(
    "DELETE FROM friends WHERE (user = ?1 AND friend = ?2) OR (user = ?2 AND friend = ?1)",
  ).bind(a, b),
  env.DB.prepare(
    "DELETE FROM requests WHERE (sender = ?1 AND receiver = ?2) OR (sender = ?2 AND receiver = ?1)",
  ).bind(a, b),
];

export async function remove(env, { row }, id) {
  await env.DB.batch(part(env, row.id, id));
  return { tell: [row.id, id], response: answer({}) };
}

export async function block(env, { row }, id) {
  const other = await person(env, id);
  if (!other || other.id === row.id) throw new Refused(404, "nobody");
  await env.DB.batch([
    ...part(env, row.id, id),
    env.DB.prepare(
      "INSERT INTO blocks (user, blocked) VALUES (?, ?) ON CONFLICT DO NOTHING",
    ).bind(row.id, id),
  ]);
  return { tell: [row.id, id], response: answer({}) };
}

export async function unblock(env, { row }, id) {
  await env.DB.prepare("DELETE FROM blocks WHERE user = ? AND blocked = ?").bind(row.id, id).run();
  return answer({});
}

export async function blocks(env, { row }) {
  const { results } = await env.DB.prepare(
    "SELECT users.id, name, picture FROM blocks JOIN users ON users.id = blocked WHERE user = ?",
  )
    .bind(row.id)
    .all();
  const blocked = results.map((one) => ({
    ...one,
    picture: `letter:${one.picture.split(":").at(-1)}`,
  }));
  return answer({ blocked });
}

/** The privacy switches. Turning one off also forgets what it shared. */
export async function shows(request, env, { row }) {
  const body = await read(request, 500);
  const next = { ...me(row).shows };
  for (const name of Object.keys(next)) {
    if (name in body) {
      if (typeof body[name] !== "boolean") throw new Refused(400, "bad_switch");
      next[name] = body[name];
    }
  }
  const work = [
    env.DB.prepare(
      "UPDATE users SET show_online = ?, show_game = ?, show_hours = ?, show_shared = ? WHERE id = ?",
    ).bind(+next.online, +next.game, +next.hours, +next.shared, row.id),
  ];
  if (!next.game) {
    work.push(env.DB.prepare("DELETE FROM activity WHERE user = ?").bind(row.id));
  }
  if (!next.hours && !next.shared) {
    work.push(env.DB.prepare("DELETE FROM games WHERE user = ?").bind(row.id));
  }
  await env.DB.batch(work);
  return { tell: [row.id, ...(await friendIds(env, row.id))], response: answer({ shows: next }) };
}

/** Online, idle, busy, or offline to everyone. */
export async function setStatus(request, env, { row }) {
  const { status } = await read(request, 500);
  if (!STATUS.has(status)) throw new Refused(400, "bad_status");
  // from now on they look gone; back again, `seen` says nothing
  const seen = status === "offline" && row.status !== "offline" ? Date.now() : row.seen;
  await env.DB.prepare("UPDATE users SET status = ?, seen = ? WHERE id = ?")
    .bind(status, seen, row.id)
    .run();
  return answer({ status });
}

const SIDE = 192;
const LARGEST = 150_000;
const PNG = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52];

/** A new picture. The app always sends the same kind; nothing else is
 * taken, so no other file can be kept here. */
export async function putPicture(request, env, { row }) {
  await limit(env, `picture:${row.id}`, 15, DAY);
  const bytes = await request.arrayBuffer();
  if (bytes.byteLength > LARGEST) throw new Refused(413, "too_large");
  const seen = new Uint8Array(bytes);
  const view = new DataView(bytes);
  if (
    seen.length < 60 ||
    PNG.some((byte, at) => seen[at] !== byte) ||
    view.getUint32(16) !== SIDE ||
    view.getUint32(20) !== SIDE
  ) {
    throw new Refused(400, "bad_picture");
  }
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  const hash = [...digest.slice(0, 8)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
  const picture = `photo:${hash}:${row.picture.split(":").at(-1)}`;
  await env.DB.batch([
    env.DB.prepare(
      `INSERT INTO pictures (user, hash, image) VALUES (?1, ?2, ?3)
       ON CONFLICT (user) DO UPDATE SET hash = ?2, image = ?3`,
    ).bind(row.id, hash, bytes),
    env.DB.prepare("UPDATE users SET picture = ? WHERE id = ?").bind(picture, row.id),
  ]);
  return { tell: [row.id, ...(await friendIds(env, row.id))], response: answer({ picture }) };
}

export async function dropPicture(env, { row }) {
  const picture = `letter:${row.picture.split(":").at(-1)}`;
  await env.DB.batch([
    env.DB.prepare("DELETE FROM pictures WHERE user = ?").bind(row.id),
    env.DB.prepare("UPDATE users SET picture = ? WHERE id = ?").bind(picture, row.id),
  ]);
  return { tell: [row.id, ...(await friendIds(env, row.id))], response: answer({ picture }) };
}

/** Someone's picture: for themself, their friends, and whoever they asked to
 * be one. */
export async function picture(env, { row }, id) {
  const found = await env.DB.prepare(
    `SELECT image FROM pictures WHERE user = ?1 AND (?1 = ?2
       OR EXISTS (SELECT 1 FROM friends WHERE user = ?2 AND friend = ?1)
       OR EXISTS (SELECT 1 FROM requests WHERE sender = ?1 AND receiver = ?2))`,
  )
    .bind(id, row.id)
    .first();
  if (!found) throw new Refused(404, "no_picture");
  return new Response(new Uint8Array(found.image), {
    headers: {
      "content-type": "image/png",
      "cache-control": "no-store",
      "x-content-type-options": "nosniff",
      "content-security-policy": "default-src 'none'",
    },
  });
}

/** The player's store games with their minutes. */
export async function putGames(request, env, { row }) {
  if (!row.show_hours && !row.show_shared) throw new Refused(403, "not_shared");
  const { games } = await read(request, 400_000);
  if (!Array.isArray(games) || games.length > GAMES) throw new Refused(400, "bad_games");
  const list = {};
  for (const entry of games) {
    const title = line(entry?.title, 200);
    const minutes = entry?.minutes;
    if (!GAME.test(entry?.game) || !title || !Number.isInteger(minutes) || minutes < 0) {
      throw new Refused(400, "bad_games");
    }
    list[entry.game] = [title, row.show_hours ? Math.min(minutes, 10_000_000) : 0];
  }
  await env.DB.prepare(
    "INSERT INTO games (user, list) VALUES (?, ?) ON CONFLICT (user) DO UPDATE SET list = excluded.list",
  )
    .bind(row.id, JSON.stringify(list))
    .run();
  return answer({});
}

/** A game as friends see it, or null when it isn't a store's. */
export function shownGame(game) {
  const title = line(game?.title, 200);
  return typeof game?.game === "string" && GAME.test(game.game) && title
    ? { game: game.game, title }
    : null;
}

export async function addActivity(request, env, { row }) {
  if (!row.show_game) throw new Refused(403, "not_shared");
  const body = await read(request, 2000);
  const game = shownGame(body);
  if (!KINDS.has(body.kind) || !game) throw new Refused(400, "bad_activity");
  if (body.kind === "hours" && !row.show_hours) throw new Refused(403, "not_shared");
  // news of a game would tell that someone who looks gone is here
  if (row.status === "offline" || !row.show_online) return answer({}, 201);
  await limit(env, `did:${row.id}`, 200, DAY);
  await env.DB.prepare(
    "INSERT INTO activity (user, kind, game, title, detail, at) VALUES (?, ?, ?, ?, ?, ?)",
  )
    .bind(row.id, body.kind, game.game, game.title, line(body.detail, 200) ?? "", Date.now())
    .run();
  return answer({}, 201);
}

/** Once a day: old activity and counts go. */
export async function tidy(env) {
  const now = Date.now();
  await env.DB.batch([
    env.DB.prepare("DELETE FROM activity WHERE at < ?").bind(now - 30 * DAY),
    env.DB.prepare("DELETE FROM tries WHERE until < ?").bind(now),
  ]);
}
