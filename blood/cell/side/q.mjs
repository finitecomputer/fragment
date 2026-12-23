import { hand } from "./drive.mjs";
const [name, ...q] = process.argv.slice(2);
for (const side of ["rust", "blood"]) { const h = hand(side); for (const s of q) console.log(side, JSON.stringify(await h.sql(name, s)).slice(0, 1500)); }
