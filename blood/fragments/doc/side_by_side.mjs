// The doc app in Blood beside templates/doc/app.mjs.   side_by_side.mjs WASM
import { proof } from "../../app/test/lab/proof.mjs";
import { notes } from "../notes/proof.mjs";

await proof("doc", process.argv[2], notes);
