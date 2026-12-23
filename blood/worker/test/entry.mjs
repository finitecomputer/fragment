// The test Worker's entry, as cell/entry.mjs is the cell's: classes that
// workerd makes, around the plain ones Blood's module gives.
import { DurableObject } from "cloudflare:workers";
import app, { Greeter, Room as BloodRoom, stats } from "./index.js";

export class Room extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.blood = new BloodRoom(ctx, env);
  }
  fetch(request) { return this.blood.fetch(request); }
  alarm(info) { return this.blood.alarm(info); }
  webSocketMessage(ws, message) { return this.blood.webSocketMessage(ws, message); }
  webSocketClose(ws, code, reason, clean) { return this.blood.webSocketClose(ws, code, reason, clean); }
  webSocketError(ws, error) { return this.blood.webSocketError(ws, error); }
}

export default {
  ...app,
  async fetch(request, env, ctx) {
    const { pathname, searchParams } = new URL(request.url);
    // what only the runtime's half can tell
    if (pathname === "/__stats") {
      if (searchParams.get("gc") !== "false") globalThis.gc();
      return Response.json(stats());
    }
    if (pathname === "/__calls") {
      const refused = (() => {
        try {
          return Greeter.greet.call(null);
        } catch (e) {
          return e.message;
        }
      })();
      return Response.json({ now: Greeter.greet("you"), later: await Greeter.later("you"), refused });
    }
    return app.fetch(request, env, ctx);
  },
};
