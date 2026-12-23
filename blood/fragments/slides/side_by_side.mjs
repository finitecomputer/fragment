// The slides app in Blood beside templates/slides/app.mjs.   side_by_side.mjs WASM
import { proof } from "../../app/test/lab/proof.mjs";
import { notes } from "../notes/proof.mjs";

await proof("slides", process.argv[2], notes);
