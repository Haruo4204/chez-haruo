// Signing up, in and out. The app turns the password into a key before it
// sends it, so the password itself never gets here; what is kept is a salted
// hash of that key.

import { answer, hash, isKey, letters, random, read, Refused, same } from "./util.js";

const NAME = /^[A-Za-z0-9](?:[A-Za-z0-9_-]{1,18})[A-Za-z0-9]$/;
const PICTURE = /^[a-z0-9-]{1,24}:[0-9]$/;
const RESERVED = new Set(["admin", "administrator", "chezharuo", "chez-haruo", "support", "system"]);
const HOUR = 60 * 60 * 1000;
/** Sessions per person; the oldest goes. */
const SESSIONS = 10;

export const nameKey = (name) => name.toLowerCase();

/** Counts `what`, and refuses it once it happened `most` times in `span`. */
export async function limit(env, what, most, span) {
  const now = Date.now();
  const row = await env.DB.prepare(
    `INSERT INTO tries (what, count, until) VALUES (?1, 1, ?2)
     ON CONFLICT (what) DO UPDATE SET
       count = CASE WHEN until < ?3 THEN 1 ELSE count + 1 END,
       until = CASE WHEN until < ?3 THEN ?2 ELSE until END
     RETURNING count`,
  )
    .bind(what, now + span, now)
    .first();
  if (row.count > most) throw new Refused(429, "too_many_tries");
}

const from = (request) => request.headers.get("cf-connecting-ip") ?? "unknown";

const sealed = (salt, key) => hash(`${salt}:${key}`);

async function newSession(env, user) {
  const key = random(32);
  await env.DB.batch([
    env.DB.prepare("INSERT INTO sessions (key, user, created) VALUES (?, ?, ?)").bind(
      await hash(key),
      user,
      Date.now(),
    ),
    env.DB.prepare(
      `DELETE FROM sessions WHERE user = ?1 AND key NOT IN
         (SELECT key FROM sessions WHERE user = ?1 ORDER BY created DESC LIMIT ?2)`,
    ).bind(user, SESSIONS),
  ]);
  return key;
}

function me(row) {
  return {
    id: row.id,
    name: row.name,
    code: row.code,
    picture: row.picture,
    status: row.status,
    shows: {
      online: !!row.show_online,
      game: !!row.show_game,
      hours: !!row.show_hours,
      shared: !!row.show_shared,
    },
  };
}
export { me };

export async function signUp(request, env) {
  const body = await read(request, 2000);
  if (typeof body.name !== "string" || !NAME.test(body.name) || RESERVED.has(nameKey(body.name))) {
    throw new Refused(400, "bad_name");
  }
  if (!isKey(body.key) || !isKey(body.recovery)) throw new Refused(400, "bad_key");
  if (typeof body.picture !== "string" || !PICTURE.test(body.picture)) {
    throw new Refused(400, "bad_picture");
  }
  await limit(env, `up:${await hash(from(request))}`, 5, 24 * HOUR);
  const now = Date.now();
  const salt = random(16);
  const row = {
    id: random(12),
    name: body.name,
    code: `${body.name.replace(/[^A-Za-z0-9]/g, "").slice(0, 5).toUpperCase()}-${letters(6)}`,
    picture: body.picture,
  };
  try {
    await env.DB.prepare(
      `INSERT INTO users (id, name, name_key, code, picture, salt, password, recovery, created, seen)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
    )
      .bind(
        row.id,
        row.name,
        nameKey(row.name),
        row.code,
        row.picture,
        salt,
        await sealed(salt, body.key),
        await sealed(salt, body.recovery),
        now,
        now,
      )
      .run();
  } catch (error) {
    if (String(error).includes("name_key")) throw new Refused(409, "name_taken");
    throw error;
  }
  const session = await newSession(env, row.id);
  return answer({ session, me: me({ ...row, status: "online", show_online: 1, show_game: 1 }) }, 201);
}

/** The account a name and a key open. Wrong ones are counted, for the name
 * and for where they come from. */
async function opened(request, env, column) {
  const body = await read(request, 2000);
  if (typeof body.name !== "string" || !NAME.test(body.name) || !isKey(body.key)) {
    throw new Refused(401, "wrong");
  }
  const who = nameKey(body.name);
  await limit(env, `in:${await hash(from(request))}`, 40, HOUR);
  await limit(env, `in:${who}:${await hash(from(request))}`, 8, HOUR / 4);
  await limit(env, `in:${who}`, 60, HOUR);
  const row = await env.DB.prepare("SELECT * FROM users WHERE name_key = ?").bind(who).first();
  const right = await sealed(row?.salt ?? "none", body.key);
  if (!row || !same(right, row[column])) throw new Refused(401, "wrong");
  await env.DB.prepare("DELETE FROM tries WHERE what = ?")
    .bind(`in:${who}:${await hash(from(request))}`)
    .run();
  return { row, body };
}

export async function signIn(request, env) {
  const { row } = await opened(request, env, "password");
  return answer({ session: await newSession(env, row.id), me: me(row) });
}

/** A forgotten password: the recovery code sets a new one, and a new code.
 * Every other place is signed out. */
export async function recover(request, env) {
  const { row, body } = await opened(request, env, "recovery");
  if (!isKey(body.new_key) || !isKey(body.new_recovery)) throw new Refused(400, "bad_key");
  const salt = random(16);
  await env.DB.batch([
    env.DB.prepare("UPDATE users SET salt = ?, password = ?, recovery = ? WHERE id = ?").bind(
      salt,
      await sealed(salt, body.new_key),
      await sealed(salt, body.new_recovery),
      row.id,
    ),
    env.DB.prepare("DELETE FROM sessions WHERE user = ?").bind(row.id),
  ]);
  return { user: row.id, response: answer({ session: await newSession(env, row.id), me: me(row) }) };
}

/** Whose request this is. */
export async function whose(request, env) {
  const key = /^Bearer ([0-9a-f]{64})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!key) throw new Refused(401, "signed_out");
  const session = await hash(key);
  const row = await env.DB.prepare(
    "SELECT users.* FROM sessions JOIN users ON users.id = sessions.user WHERE sessions.key = ?",
  )
    .bind(session)
    .first();
  if (!row) throw new Refused(401, "signed_out");
  return { row, session };
}

export async function signOut(env, { session }) {
  await env.DB.prepare("DELETE FROM sessions WHERE key = ?").bind(session).run();
  return answer({});
}

/** A new recovery code in place of one that was lost. The password is asked
 * for: whoever sits at an open app can't take the account with it. */
export async function newCode(request, env, { row }) {
  const body = await read(request, 2000);
  await limit(env, `code:${row.id}`, 8, HOUR);
  if (!isKey(body.new_recovery)) throw new Refused(400, "bad_key");
  if (!isKey(body.key) || !same(await sealed(row.salt, body.key), row.password)) {
    throw new Refused(403, "wrong");
  }
  // a password changed in the meantime has another salt
  const set = await env.DB.prepare("UPDATE users SET recovery = ? WHERE id = ? AND salt = ?")
    .bind(await sealed(row.salt, body.new_recovery), row.id, row.salt)
    .run();
  if (!set.meta.changes) throw new Refused(403, "wrong");
  return answer({});
}

/** Everything about them goes. The password is asked for once more. */
export async function erase(request, env, { row }) {
  const body = await read(request, 2000);
  await limit(env, `erase:${row.id}`, 8, HOUR);
  if (!isKey(body.key) || !same(await sealed(row.salt, body.key), row.password)) {
    throw new Refused(403, "wrong");
  }
  const tables = ["sessions", "games", "pictures", "activity"];
  await env.DB.batch([
    ...tables.map((table) => env.DB.prepare(`DELETE FROM ${table} WHERE user = ?`).bind(row.id)),
    env.DB.prepare("DELETE FROM friends WHERE user = ?1 OR friend = ?1").bind(row.id),
    env.DB.prepare("DELETE FROM requests WHERE sender = ?1 OR receiver = ?1").bind(row.id),
    env.DB.prepare("DELETE FROM blocks WHERE user = ?1 OR blocked = ?1").bind(row.id),
    env.DB.prepare("DELETE FROM tries WHERE what LIKE ?").bind(`%${row.id}`),
    env.DB.prepare("DELETE FROM tries WHERE what = ?1 OR what LIKE ?1 || ':%'").bind(
      `in:${row.name_key}`,
    ),
    env.DB.prepare("DELETE FROM users WHERE id = ?").bind(row.id),
  ]);
  return answer({});
}
