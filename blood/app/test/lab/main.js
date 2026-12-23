// The loaded worker's main module in the lab: the platform's own, with a
// clock and dice the lab sets, and its database read whole.
import { set } from "./clock.js";
import { App as Platform } from "./platform.js";

export class App extends Platform {
  __lab(ms, seed) { set(ms, seed); }
  __rows() {
    const { sql } = this.ctx.storage;
    const tables = sql.exec("SELECT name, sql FROM sqlite_master WHERE type IN ('table', 'index') AND sql IS NOT NULL AND name NOT LIKE '\\_cf\\_%' ESCAPE '\\' ORDER BY name").toArray();
    const out = {};
    for (const { name, sql: made } of tables) {
      out[name] = { made, ...(made.startsWith("CREATE TABLE") ? { rows: sql.exec(`SELECT rowid AS "(rowid)", * FROM "${name}" ORDER BY rowid`).toArray() } : {}) };
    }
    out["(sequence)"] = tables.some((t) => /AUTOINCREMENT/.test(t.sql)) ? sql.exec("SELECT name, seq FROM sqlite_sequence ORDER BY name").toArray() : [];
    return JSON.stringify(out);
  }
}
