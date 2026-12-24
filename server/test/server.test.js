// The whole server on this PC, with made-up people.

import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { deflateSync } from "node:zlib";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { after, before, test } from "node:test";

const PORT = 8790;
const HOME = `http://127.0.0.1:${PORT}`;
const WRANGLER = join("node_modules", "wrangler", "bin", "wrangler.js");
const env = { ...process.env, WRANGLER_SEND_METRICS: "false", CI: "1" };
const data = mkdtempSync(join(tmpdir(), "friends-"));
let server;

const key = (text) => createHash("sha256").update(text).digest("hex");
let place = 0;

async function call(method, path, { body, session, ip } = {}) {
  const headers = { "cf-connecting-ip": ip ?? "10.0.0.1" };
  if (session) headers.authorization = `Bearer ${session}`;
  const response = await fetch(HOME + path, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return { status: response.status, body: await response.json() };
}

async function join_(name) {
  const { status, body } = await call("POST", "/sign-up", {
    body: { name, key: key(name), recovery: key(`${name} again`), picture: "gamepad-2:1" },
    ip: `10.1.0.${++place}`,
  });
  assert.equal(status, 201, JSON.stringify(body));
  return { ...body.me, session: body.session };
}

async function friends(a, b) {
  assert.equal((await call("POST", "/requests", { body: { id: b.id }, session: a.session })).status, 201);
  assert.equal((await call("PUT", `/requests/${a.id}`, { session: b.session })).status, 200);
}

const list = async (who) => (await call("GET", "/friends", { session: who.session })).body;
const show = (who, body) => call("PUT", "/shows", { body, session: who.session });

/** A live connection that keeps what it hears. */
async function live(who) {
  const socket = new WebSocket(`ws://127.0.0.1:${PORT}/live`, {
    headers: { authorization: `Bearer ${who.session}` },
  });
  const heard = [];
  let wake = () => {};
  socket.addEventListener("message", ({ data }) => {
    if (data !== "pong") heard.push(JSON.parse(data));
    wake();
  });
  const closed = new Promise((done) => socket.addEventListener("close", ({ code }) => done(code)));
  await new Promise((done, failed) => {
    socket.addEventListener("open", done);
    socket.addEventListener("error", () => failed(new Error("no connection")));
  });
  const hears = async (wanted) => {
    const until = Date.now() + 5000;
    for (;;) {
      const at = heard.findIndex(wanted);
      if (at >= 0) return heard.splice(0, at + 1).at(-1);
      if (Date.now() > until) throw new Error(`not heard; got ${JSON.stringify(heard)}`);
      await new Promise((done) => {
        wake = done;
        setTimeout(done, 100);
      });
    }
  };
  return {
    heard,
    hears,
    closed,
    say: (message) => socket.send(typeof message === "string" ? message : JSON.stringify(message)),
    close: () => {
      socket.close();
      return closed;
    },
  };
}

const HADES = { game: "steam:1145360", title: "Hades" };
const state = (id, wanted) => (m) =>
  m.what === "presence" && m.id === id && m.presence.state === wanted;

before(async () => {
  const run = [WRANGLER, "d1", "migrations", "apply", "DB", "--local", "--persist-to", data];
  execFileSync(process.execPath, run, { env, stdio: "pipe" });
  server = spawn(
    process.execPath,
    [WRANGLER, "dev", "--port", String(PORT), "--ip", "127.0.0.1", "--persist-to", data, "--show-interactive-dev-session=false"],
    { env, stdio: ["pipe", "pipe", "pipe"] },
  );
  let log = "";
  server.stdout.on("data", (text) => (log += text));
  server.stderr.on("data", (text) => (log += text));
  for (let i = 0; i < 150; i++) {
    try {
      if ((await fetch(HOME)).ok) return;
    } catch {
      // not yet
    }
    await new Promise((done) => setTimeout(done, 200));
  }
  throw new Error(`the server didn't start:\n${log}`);
});

after(() => {
  if (process.platform === "win32") {
    execFileSync("taskkill", ["/pid", String(server.pid), "/t", "/f"], { stdio: "ignore" });
  } else {
    server.kill();
  }
  try {
    rmSync(data, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
  } catch {
    // Windows may hold the files a moment longer
  }
});

test("an account: up, in, out, and a taken name", async () => {
  const ana = await join_("Ana-1");
  assert.match(ana.code, /^ANA1-[A-Z2-9]{6}$/);
  const again = await call("POST", "/sign-up", {
    body: { name: "aNA-1", key: key("x"), recovery: key("y"), picture: "heart:2" },
    ip: "10.2.0.1",
  });
  assert.deepEqual([again.status, again.body.error], [409, "name_taken"]);
  const body = { name: "ana-1", key: key("Ana-1") };
  const back = await call("POST", "/sign-in", { body });
  assert.equal(back.status, 200);
  assert.equal(back.body.me.id, ana.id);
  assert.equal((await call("POST", "/sign-out", { session: back.body.session })).status, 200);
  assert.equal((await call("GET", "/friends", { session: back.body.session })).status, 401);
  assert.equal((await call("GET", "/friends", { session: ana.session })).status, 200);
});

test("bad names, keys and bodies are refused", async () => {
  const good = { name: "Fine", key: key("a"), recovery: key("b"), picture: "heart:1" };
  for (const [bad, why] of [
    [{ name: "ab" }, "bad_name"],
    [{ name: "admin" }, "bad_name"],
    [{ name: "<b>hi</b>" }, "bad_name"],
    [{ name: "a".repeat(21) }, "bad_name"],
    [{ key: "password" }, "bad_key"],
    [{ picture: "https://example.com/x.png" }, "bad_picture"],
  ]) {
    const { status, body } = await call("POST", "/sign-up", { body: { ...good, ...bad }, ip: "10.3.0.1" });
    assert.deepEqual([status, body.error], [400, why]);
  }
  const large = await call("POST", "/sign-up", { body: { ...good, more: "x".repeat(3000) } });
  assert.equal(large.status, 413);
});

test("wrong passwords lock the name for whoever tries, not for its owner", async () => {
  await join_("Locked");
  const attempt = (secret, ip) =>
    call("POST", "/sign-in", { body: { name: "Locked", key: key(secret) }, ip });
  for (let i = 0; i < 8; i++) assert.equal((await attempt("guess", "10.4.0.1")).status, 401);
  assert.equal((await attempt("Locked", "10.4.0.1")).status, 429);
  assert.equal((await attempt("Locked", "10.4.0.2")).status, 200);
  // a name nobody has answers the same
  const nobody = await call("POST", "/sign-in", { body: { name: "Nobody", key: key("a") }, ip: "10.4.0.3" });
  assert.deepEqual([nobody.status, nobody.body.error], [401, "wrong"]);
});

test("the recovery code sets a new password and signs out every place", async () => {
  const rita = await join_("Rita");
  const socket = await live(rita);
  const body = { name: "Rita", key: key("Rita again"), new_key: key("new"), new_recovery: key("newer") };
  assert.equal((await call("POST", "/recover", { body })).status, 200);
  assert.equal(await socket.closed, 4001);
  assert.equal((await call("GET", "/friends", { session: rita.session })).status, 401);
  assert.equal((await call("POST", "/recover", { body })).status, 401);
  assert.equal((await call("POST", "/sign-in", { body: { name: "Rita", key: key("new") } })).status, 200);
});

test("a new recovery code needs the password, and the old one stops working", async () => {
  const vera = await join_("Vera");
  const change = (secret, code) =>
    call("PUT", "/recovery", { body: { key: key(secret), new_recovery: code }, session: vera.session });
  assert.equal((await change("wrong", key("fresh"))).status, 403);
  assert.equal((await change("Vera", "short")).status, 400);
  assert.equal((await call("PUT", "/recovery", { body: { key: key("Vera"), new_recovery: key("fresh") } })).status, 401);
  assert.equal((await change("Vera", key("fresh"))).status, 200);
  // nobody is signed out by it
  assert.equal((await call("GET", "/friends", { session: vera.session })).status, 200);
  const recover = (code) =>
    call("POST", "/recover", {
      body: { name: "Vera", key: key(code), new_key: key("new"), new_recovery: key("newer") },
    });
  assert.equal((await recover("Vera again")).status, 401);
  assert.equal((await recover("fresh")).status, 200);
  const more = await call("POST", "/sign-in", { body: { name: "Vera", key: key("new") } });
  let last;
  for (let i = 0; i < 9; i++) {
    last = await call("PUT", "/recovery", {
      body: { key: key("no"), new_recovery: key("x") },
      session: more.body.session,
    });
  }
  assert.equal(last.status, 429);
});

test("asking, accepting, declining, taking back and removing", async () => {
  const [bo, cy] = [await join_("Bo-b"), await join_("Cyan")];
  const found = await call("GET", `/find?who=${encodeURIComponent(cy.code.toLowerCase())}`, { session: bo.session });
  assert.equal(found.body.id, cy.id);
  assert.deepEqual(Object.keys(found.body).sort(), ["id", "name", "picture"]);
  assert.equal((await call("GET", "/find?who=cya", { session: bo.session })).status, 404);
  assert.equal((await call("GET", "/find?who=bo-b", { session: bo.session })).status, 404);

  const socket = await live(cy);
  const ask = () => call("POST", "/requests", { body: { id: cy.id }, session: bo.session });
  assert.equal((await ask()).status, 201);
  await socket.hears((m) => m.what === "list");
  assert.equal((await list(cy)).incoming[0].id, bo.id);
  assert.equal((await list(bo)).outgoing[0].id, cy.id);
  // nobody accepts their own request
  assert.equal((await call("PUT", `/requests/${cy.id}`, { session: bo.session })).status, 404);
  await call("DELETE", `/requests/${bo.id}`, { session: cy.session });
  assert.equal((await list(bo)).outgoing.length, 0);
  await ask();
  await call("DELETE", `/requests/${cy.id}`, { session: bo.session });
  assert.equal((await list(cy)).incoming.length, 0);
  // both ask: friends at once
  await ask();
  assert.equal((await call("POST", "/requests", { body: { id: bo.id }, session: cy.session })).status, 200);
  assert.equal((await list(bo)).friends[0].id, cy.id);
  assert.equal((await ask()).status, 409);
  await call("DELETE", `/friends/${bo.id}`, { session: cy.session });
  assert.equal((await list(bo)).friends.length, 0);
  await socket.close();
});

test("a blocked person can't find or ask, and isn't told why", async () => {
  const [di, ed] = [await join_("Dina"), await join_("Eddy")];
  await friends(di, ed);
  assert.equal((await call("PUT", `/blocks/${ed.id}`, { session: di.session })).status, 200);
  assert.equal((await list(ed)).friends.length, 0);
  assert.equal((await call("GET", "/find?who=Dina", { session: ed.session })).status, 404);
  const asked = await call("POST", "/requests", { body: { id: di.id }, session: ed.session });
  assert.deepEqual([asked.status, asked.body.error], [404, "nobody"]);
  assert.equal((await call("GET", "/blocks", { session: di.session })).body.blocked[0].id, ed.id);
  await call("DELETE", `/blocks/${ed.id}`, { session: di.session });
  assert.equal((await call("GET", "/find?who=Dina", { session: ed.session })).status, 200);
});

test("friends see each other come, play, go away and leave, at once", async () => {
  const [fay, gus] = [await join_("Fay-1"), await join_("Gus-1")];
  await friends(fay, gus);
  const eyes = await live(fay);
  const socket = await live(gus);
  await eyes.hears(state(gus.id, "online"));
  socket.say({ what: "status", away: false, game: HADES });
  const playing = await eyes.hears(state(gus.id, "playing"));
  assert.equal(playing.presence.game.title, "Hades");
  assert.ok(Math.abs(playing.presence.game.since - Date.now()) < 10_000);
  assert.equal((await list(fay)).friends[0].presence.state, "playing");
  socket.say({ what: "status", away: true, game: null });
  await eyes.hears(state(gus.id, "away"));
  socket.say("ping");
  await socket.close();
  assert.ok((await eyes.hears(state(gus.id, "offline"))).presence.seen > 0);
  await eyes.close();
});

test("strangers see and hear nothing", async () => {
  const [hal, ivy] = [await join_("Hal-1"), await join_("Ivy-1")];
  const eyes = await live(ivy);
  const socket = await live(hal);
  socket.say({ what: "status", game: HADES });
  assert.equal((await call("GET", `/friends/${hal.id}`, { session: ivy.session })).status, 404);
  await new Promise((done) => setTimeout(done, 500));
  assert.deepEqual(eyes.heard, []);
  assert.equal((await call("GET", "/friends")).status, 401);
  assert.equal((await call("GET", "/friends", { session: "0".repeat(64) })).status, 401);
  await assert.rejects(live({ session: "0".repeat(64) }));
  await Promise.all([eyes.close(), socket.close()]);
});

test("each privacy switch hides its part on the server", async () => {
  const [jo, kim] = [await join_("Jo-Jo"), await join_("Kim-1")];
  await friends(jo, kim);
  const eyes = await live(jo);
  const socket = await live(kim);
  const page = async () => (await call("GET", `/friends/${kim.id}`, { session: jo.session })).body;
  socket.say({ what: "status", game: HADES });
  await eyes.hears(state(kim.id, "playing"));
  assert.equal((await call("POST", "/activity", { body: { ...HADES, kind: "started" }, session: kim.session })).status, 201);
  // hours and shared games are off at first: they aren't even taken
  const games = [{ ...HADES, minutes: 120 }, { game: "steam:620", title: "Portal 2", minutes: 5 }];
  const give = (who, some) => call("PUT", "/games", { body: { games: some }, session: who.session });
  assert.equal((await give(kim, games)).status, 403);
  let seen = await page();
  assert.deepEqual([seen.minutes, seen.shared, seen.activity.length], [undefined, undefined, 1]);

  await show(kim, { shared: true });
  assert.equal((await give(kim, games)).status, 200);
  assert.equal((await page()).shared, undefined, "only one of them agreed");
  await show(jo, { shared: true });
  await give(jo, [{ ...HADES, minutes: 1 }]);
  seen = await page();
  assert.deepEqual(seen.shared, [HADES], "only what both have, without hours");
  assert.equal(seen.minutes, undefined);

  await show(kim, { hours: true });
  await give(kim, games);
  seen = await page();
  assert.deepEqual([seen.minutes, seen.shared[0].minutes], [125, 120]);

  await show(kim, { game: false });
  await eyes.hears(state(kim.id, "online"));
  assert.equal((await page()).activity, undefined);
  assert.equal((await call("POST", "/activity", { body: { ...HADES, kind: "started" }, session: kim.session })).status, 403);

  await show(kim, { online: false });
  assert.equal((await eyes.hears(state(kim.id, "offline"))).presence.seen, undefined);
  assert.deepEqual((await list(jo)).friends[0].presence, { state: "offline" });
  assert.equal((await show(kim, { online: "no" })).status, 400);
  await Promise.all([eyes.close(), socket.close()]);
});

test("idle, busy and offline, and activity hidden", async () => {
  const [ren, sol] = [await join_("Ren-1"), await join_("Sol-1")];
  await friends(ren, sol);
  const eyes = await live(ren);
  const socket = await live(sol);
  await eyes.hears(state(sol.id, "online"));
  const choose = (status) => call("PUT", "/status", { body: { status }, session: sol.session });
  await choose("idle");
  await eyes.hears(state(sol.id, "away"));
  await choose("busy");
  await eyes.hears(state(sol.id, "busy"));
  socket.say({ what: "status", game: HADES });
  assert.equal((await eyes.hears(state(sol.id, "playing"))).presence.busy, true);
  await show(sol, { game: false });
  await eyes.hears(state(sol.id, "busy"));
  await choose("offline");
  assert.ok((await eyes.hears(state(sol.id, "offline"))).presence.seen > 0);
  // hidden, a game started is no news, and they still see their friend
  await show(sol, { game: true });
  eyes.heard.length = 0;
  socket.say({ what: "status", game: null });
  socket.say({ what: "status", game: HADES });
  await new Promise((done) => setTimeout(done, 400));
  assert.ok(eyes.heard.every((m) => m.what !== "presence" || m.presence.state === "offline"));
  assert.equal((await list(sol)).friends[0].presence.state, "online");
  await call("POST", "/activity", { body: { ...HADES, kind: "started" }, session: sol.session });
  const page = await call("GET", `/friends/${sol.id}`, { session: ren.session });
  assert.deepEqual(page.body.activity, [], "someone who looks gone does nothing");
  assert.equal((await choose("sleeping")).status, 400);
  await Promise.all([eyes.close(), socket.close()]);
});

/** A square PNG of one gray. */
function png(side, more = 0) {
  const chunk = (name, body) => {
    const size = Buffer.alloc(4);
    size.writeUInt32BE(body.length);
    return Buffer.concat([size, Buffer.from(name), body, Buffer.alloc(4)]);
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(side, 0);
  head.writeUInt32BE(side, 4);
  head[8] = 8;
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", head),
    chunk("IDAT", deflateSync(Buffer.alloc(side * (side + 1)))),
    chunk("IEND", Buffer.alloc(more)),
  ]);
}

test("a picture is seen by friends and by who was asked, and nobody else", async () => {
  const [tia, uma, vic] = [await join_("Tia-1"), await join_("Uma-1"), await join_("Vic-1")];
  const put = async (who, body) => {
    const headers = { authorization: `Bearer ${who.session}` };
    const response = await fetch(`${HOME}/picture`, { method: "PUT", headers, body });
    return { status: response.status, body: await response.json() };
  };
  const look = async (who) => {
    const headers = { authorization: `Bearer ${who.session}` };
    const response = await fetch(`${HOME}/pictures/${tia.id}`, { headers });
    return { status: response.status, bytes: Buffer.from(await response.arrayBuffer()) };
  };
  assert.equal((await put(tia, png(500))).status, 400);
  assert.equal((await put(tia, Buffer.from("<svg onload=alert(1)>".repeat(9)))).status, 400);
  assert.equal((await put(tia, png(192, 200_000))).status, 413);
  const image = png(192);
  const { body } = await put(tia, image);
  assert.match(body.picture, /^photo:[0-9a-f]{16}:1$/);
  assert.equal((await look(tia)).status, 200);
  assert.equal((await look(uma)).status, 404);
  assert.equal((await call("GET", "/find?who=Tia-1", { session: uma.session })).body.picture, "letter:1");
  await call("POST", "/requests", { body: { id: uma.id }, session: tia.session });
  assert.deepEqual((await look(uma)).bytes, image);
  await call("POST", "/requests", { body: { id: tia.id }, session: vic.session });
  assert.equal((await look(vic)).status, 404, "asking someone doesn't show theirs");
  await call("PUT", `/requests/${tia.id}`, { session: uma.session });
  assert.equal((await look(uma)).status, 200);
  await call("PUT", `/blocks/${uma.id}`, { session: tia.session });
  assert.equal((await look(uma)).status, 404);
  const gone = await call("DELETE", "/picture", { session: tia.session });
  assert.equal(gone.body.picture, "letter:1");
  assert.equal((await look(tia)).status, 404);
});

test("a game from outside a store stays hidden", async () => {
  const [lea, max] = [await join_("Lea-1"), await join_("Max-1")];
  await friends(lea, max);
  const eyes = await live(lea);
  const socket = await live(max);
  await eyes.hears(state(max.id, "online"));
  socket.say({ what: "status", game: { game: "custom:123", title: "Secret" } });
  await new Promise((done) => setTimeout(done, 400));
  assert.equal((await list(lea)).friends[0].presence.state, "online");
  assert.ok(!JSON.stringify(eyes.heard).includes("Secret"));
  const did = await call("POST", "/activity", { body: { game: "custom:1", title: "Secret", kind: "started" }, session: max.session });
  assert.equal(did.status, 400);
  await Promise.all([eyes.close(), socket.close()]);
});

test("a flood closes the connection", async () => {
  const nia = await join_("Nia-1");
  const socket = await live(nia);
  for (let i = 0; i < 40; i++) socket.say({ what: "status", away: i % 2 === 0 });
  assert.equal(await socket.closed, 4002);
});

test("a deleted account leaves nothing", async () => {
  const [oz, pam] = [await join_("Ozzy"), await join_("Pam-1")];
  await friends(oz, pam);
  await call("POST", "/activity", { body: { ...HADES, kind: "started" }, session: oz.session });
  const socket = await live(oz);
  const gone = (secret) => call("DELETE", "/me", { body: { key: key(secret) }, session: oz.session });
  assert.equal((await gone("wrong")).status, 403);
  assert.equal((await gone("Ozzy")).status, 200);
  assert.equal(await socket.closed, 4001);
  assert.equal((await list(pam)).friends.length, 0);
  assert.equal((await call("GET", "/friends", { session: oz.session })).status, 401);
  // the whole database, looked through for them
  const file = readdirSync(data, { recursive: true }).find(
    (name) => /[\\/]d1[\\/].*\.sqlite$/.test(name) && !name.endsWith("metadata.sqlite"),
  );
  const db = new DatabaseSync(join(data, file), { readOnly: true });
  const tables = ["users", "sessions", "friends", "requests", "blocks", "games", "pictures", "activity", "tries"];
  const text = JSON.stringify(tables.map((table) => db.prepare(`SELECT * FROM ${table}`).all()));
  db.close();
  assert.ok(text.includes(pam.id));
  assert.ok(!text.includes(oz.id) && !/ozzy/i.test(text));
  assert.ok(!text.includes(key("Pam-1")), "a password's key is never kept as it came");
});
