// A changed part comes back from the model as a picture of that part
// alone. Any editor's page can put it back in its whole picture: the one
// that asked does it at once, and another's after a while, should that
// page have been closed.
import * as fragment from "./__fragment.js";
import { album } from "./album.js";
import { source } from "./dom.js";
import { blended, opened } from "./pixels.js";

const ANOTHERS_MS = 12_000;
// Tried again after each of these, should the page be offline a moment.
const AGAIN_MS = [2_000, 8_000, 30_000];
const underWay = new Set();

export function finishParts(me, failed) {
  for (const p of album.parts) {
    if (underWay.has(p.id)) continue;
    underWay.add(p.id);
    finishing(p.id, [p.by === me.principal ? 0 : ANOTHERS_MS, ...AGAIN_MS]).catch((error) => {
      // the album's next change begins it afresh
      underWay.delete(p.id);
      failed(error);
    });
  }
}

async function finishing(id, [wait, ...again]) {
  await new Promise((resolve) => setTimeout(resolve, wait));
  try {
    await finish(id);
  } catch (error) {
    if (!again.length) throw error;
    await finishing(id, again);
  }
}

async function finish(id) {
  if (!album.get(id)) return; // removed meanwhile
  // asked again: another page may have done it by now
  const p = await fragment.call("picture", { id });
  if (p.status !== "blending") return;
  const from = await album.find(p.parent);
  if (!from) throw new Error("The picture this part belongs to is gone.");
  const [img, patch] = await Promise.all([opened(source(from)), opened(source(p))]);
  const { file } = await blended(img, patch, p.part);
  const { sha256 } = await fragment.blob(file);
  await fragment.call("blend", { id, sha256 });
}
