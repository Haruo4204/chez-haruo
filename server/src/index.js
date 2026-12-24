// The friends server of Chez Haruo.

import * as accounts from "./accounts.js";
import * as people from "./people.js";
import { answer, Refused } from "./util.js";

export { Hub } from "./hub.js";

async function route(request, env) {
  const url = new URL(request.url);
  const [first, id, more] = url.pathname.split("/").slice(1);
  const what = `${request.method} /${first}${id ? "/:id" : ""}`;
  if (more !== undefined) throw new Refused(404, "nothing_here");
  const hub = env.HUB.get(env.HUB.idFromName("all"));
  // what changed for whom is told to those who are here
  const done = async (result) => {
    if (result instanceof Response) return result;
    await hub.tell(result.tell);
    return result.response;
  };
  switch (what) {
    case "GET /":
      return answer({ server: "chez-haruo-friends", version: 1 });
    case "POST /sign-up":
      return accounts.signUp(request, env);
    case "POST /sign-in":
      return accounts.signIn(request, env);
    case "POST /recover": {
      const { user, response } = await accounts.recover(request, env);
      await hub.close(user);
      return response;
    }
  }
  const who = await accounts.whose(request, env);
  switch (what) {
    case "GET /live": {
      if (request.headers.get("upgrade") !== "websocket") throw new Refused(426, "not_live");
      const headers = new Headers(request.headers);
      headers.delete("authorization");
      headers.set("x-user", who.row.id);
      headers.set("x-session", who.session);
      return hub.fetch(new Request(request.url, { headers }));
    }
    case "GET /friends":
      return people.overview(env, hub, who);
    case "GET /friends/:id":
      return people.profile(env, hub, who, id);
    case "DELETE /friends/:id":
      return done(await people.remove(env, who, id));
    case "GET /find":
      return people.find(env, who, url.searchParams.get("who"));
    case "POST /requests":
      return done(await people.ask(request, env, who));
    case "PUT /requests/:id":
      return done(await people.accept(env, who, id));
    case "DELETE /requests/:id":
      return done(await people.drop(env, who, id));
    case "GET /blocks":
      return people.blocks(env, who);
    case "PUT /blocks/:id":
      return done(await people.block(env, who, id));
    case "DELETE /blocks/:id":
      return people.unblock(env, who, id);
    case "PUT /shows": {
      const response = await done(await people.shows(request, env, who));
      await hub.changed(who.row.id);
      return response;
    }
    case "PUT /status": {
      const response = await people.setStatus(request, env, who);
      await hub.changed(who.row.id);
      await hub.tell([who.row.id]);
      return response;
    }
    case "PUT /picture":
      return done(await people.putPicture(request, env, who));
    case "DELETE /picture":
      return done(await people.dropPicture(env, who));
    case "GET /pictures/:id":
      return people.picture(env, who, id);
    case "PUT /games":
      return people.putGames(request, env, who);
    case "POST /activity":
      return people.addActivity(request, env, who);
    case "POST /sign-out":
      await hub.close(who.row.id, who.session);
      return accounts.signOut(env, who);
    case "PUT /recovery":
      return accounts.newCode(request, env, who);
    case "DELETE /me": {
      const friends = await people.friendIds(env, who.row.id);
      const response = await accounts.erase(request, env, who);
      await hub.close(who.row.id);
      await hub.tell(friends);
      return response;
    }
  }
  throw new Refused(404, "nothing_here");
}

export default {
  async fetch(request, env) {
    try {
      return await route(request, env);
    } catch (error) {
      if (error instanceof Refused) return answer({ error: error.reason }, error.status);
      console.error(error);
      return answer({ error: "server" }, 500);
    }
  },
  async scheduled(_event, env) {
    await people.tidy(env);
  },
};
