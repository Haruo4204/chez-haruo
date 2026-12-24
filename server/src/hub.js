// Who is here right now. One object holds every open connection, and sleeps
// between messages (a sleeping one costs nothing). What a connection last
// said is kept with it, so it is still known after a sleep.

import { DurableObject } from "cloudflare:workers";

import { friendIds, presence, shownGame } from "./people.js";

/** Connections per person; the oldest goes. */
const EACH = 5;
/** Messages in a minute before a connection is closed. */
const MOST = 30;

export class Hub extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // answered without waking the object
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  /** A connection; the Worker checked whose it is. */
  async fetch(request) {
    const user = request.headers.get("x-user");
    const session = request.headers.get("x-session");
    const open = this.ctx.getWebSockets(user);
    const first = open.length === 0;
    const at = (socket) => socket.deserializeAttachment()?.since ?? 0;
    open
      .sort((a, b) => at(a) - at(b))
      .slice(0, Math.max(0, open.length - EACH + 1))
      .forEach((socket) => socket.close(4000, "too_many"));
    const [client, server] = Object.values(new WebSocketPair());
    this.ctx.acceptWebSocket(server, [user, `session:${session}`]);
    server.serializeAttachment({ user, since: Date.now(), away: false, game: null });
    if (first) await this.changed(user);
    return new Response(null, { status: 101, webSocket: client });
  }

  now(user) {
    const said = this.ctx
      .getWebSockets(user)
      .filter((socket) => socket.readyState === WebSocket.READY_STATE_OPEN)
      .map((socket) => socket.deserializeAttachment());
    if (!said.length) return null;
    return {
      away: said.every((one) => one.away),
      game: said.find((one) => one.game)?.game ?? null,
    };
  }

  present(users) {
    return Object.fromEntries(users.map((user) => [user, this.now(user)]));
  }

  send(users, message) {
    const text = JSON.stringify(message);
    for (const user of users) {
      for (const socket of this.ctx.getWebSockets(user)) {
        try {
          socket.send(text);
        } catch {
          // it is closing
        }
      }
    }
  }

  /** The friends list of `users` changed: they ask for it again. */
  tell(users) {
    this.send(users, { what: "list" });
  }

  /** A person's presence changed: their friends who are here hear it. */
  async changed(user) {
    const person = await this.env.DB.prepare(
      "SELECT id, seen, status, show_online, show_game FROM users WHERE id = ?",
    )
      .bind(user)
      .first();
    if (!person) return;
    this.send(await friendIds(this.env, user), {
      what: "presence",
      id: user,
      presence: presence(person, this.now(user)),
    });
  }

  close(user, session) {
    for (const socket of this.ctx.getWebSockets(session ? `session:${session}` : user)) {
      socket.close(4001, "signed_out");
    }
  }

  async webSocketMessage(socket, text) {
    const said = socket.deserializeAttachment();
    const minute = Math.floor(Date.now() / 60_000);
    const count = said.minute === minute ? said.count + 1 : 1;
    if (count > MOST || typeof text !== "string" || text.length > 1000) {
      socket.close(4002, "too_much");
      return;
    }
    let message;
    try {
      message = JSON.parse(text);
    } catch {
      message = null;
    }
    const before = JSON.stringify(this.now(said.user));
    const next = { ...said, minute, count };
    if (message?.what === "status") {
      const game = shownGame(message.game);
      next.away = message.away === true;
      next.game = game && {
        ...game,
        // keeps its time while the same game goes on
        since: said.game?.game === game.game ? said.game.since : Date.now(),
      };
    }
    socket.serializeAttachment(next);
    if (JSON.stringify(this.now(said.user)) !== before) await this.changed(said.user);
  }

  async webSocketClose(socket) {
    const { user } = socket.deserializeAttachment();
    try {
      // without an answer the other end waits
      socket.close(1000);
    } catch {
      // closed from here
    }
    if (this.now(user)) {
      await this.changed(user);
      return;
    }
    await this.env.DB.prepare("UPDATE users SET seen = ? WHERE id = ? AND status <> 'offline'").bind(Date.now(), user).run();
    await this.changed(user);
  }

  async webSocketError(socket) {
    await this.webSocketClose(socket);
  }
}
