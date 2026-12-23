// The health build's entry, as cell/entry.mjs is the cell's: the classes
// workerd makes, around Blood's.
import { DurableObject } from "cloudflare:workers";
import app, * as blood from "./index.js";

const around = (Cell) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      this.blood = new Cell(ctx, env);
    }
    fetch(request) { return this.blood.fetch(request); }
    // for the test: what the object holds, as SQLite keeps it
    held() {
      const { sql } = this.ctx.storage;
      return {
        steps: sql.exec("SELECT version, name, sha, how FROM _schema ORDER BY version").toArray(),
        objects: sql.exec("SELECT type, name, tbl_name, sql FROM sqlite_master WHERE sql IS NOT NULL").toArray(),
      };
    }
    // for the test: newer code was here, and the object starts again
    newer() {
      this.ctx.storage.sql.exec("INSERT INTO _schema (version, name, sha, how, at) SELECT MAX(version) + 1, 'later', '0123456789abcdef', 'ran', 1 FROM _schema");
      this.ctx.waitUntil(this.ctx.storage.sync().then(() => this.ctx.abort("again")));
    }
  };

export class Fragment extends around(blood.FragmentCell) {}
export class Principal extends around(blood.PrincipalCell) {}
export class Ledger extends around(blood.LedgerCell) {}
export class Vault extends around(blood.VaultCell) {}
export class Migrations extends around(blood.MigrationsCell) {}
export class Registry extends around(blood.RegistryCell) {}
export class Computer extends around(blood.ComputerCell) {}
export class SearchIndex extends around(blood.SearchIndexCell) {}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === "/__held") return Response.json(await env[url.searchParams.get("binding")].getByName(url.searchParams.get("name")).held());
    if (url.pathname === "/__newer") return Response.json({ done: (await env[url.searchParams.get("binding")].getByName(url.searchParams.get("name")).newer()) ?? null });
    if (url.pathname === "/__object") {
      const to = new Request("https://object.internal" + url.searchParams.get("path"), request);
      return env[url.searchParams.get("binding")].getByName(url.searchParams.get("name")).fetch(to);
    }
    return app.fetch(request, env, ctx);
  },
};
