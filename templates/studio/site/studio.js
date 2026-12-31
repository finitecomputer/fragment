// The studio's page: say what to draw, see everything drawn, open one to
// change it (viewer.js). Those who may only look see the pictures alone.
import * as fragment from "./__fragment.js";
import { album, watch } from "./album.js";
import { SHAPES, el, icon, outline } from "./dom.js";
import { finishParts } from "./finish.js";
import { drawGallery } from "./gallery.js";
import { taken } from "./pixels.js";
import { Viewer } from "./viewer.js";

const IDEAS = [
  { say: "A field guide plate", shape: "3:4", prompt: "A botanical field guide illustration of a fern, a pine cone and three mushrooms, fine ink lines and soft watercolour on cream paper, evenly spaced, no lettering" },
  { say: "A quiet still life", shape: "4:3", prompt: "A still life photograph of two pears and a blue enamel cup on a linen cloth, morning light from a window on the left, soft shadows, muted colours" },
  { say: "A poster scene", shape: "16:9", prompt: "A screen-printed travel poster scene of a night train crossing a stone viaduct under a full moon, four flat colours, bold shapes, slight paper grain, no lettering" },
];
const $ = (id) => document.getElementById(id);

let me = null;
let shape = "1:1";
const edits = () => me !== null && (me.role === "owner" || me.role === "editor");
const say = (text = "") => ($("status").textContent = text);
const failed = (error) => say(error.message);

// Runs `act` with `button` held, and says how it went wrong.
async function held(button, act) {
  button.disabled = true;
  say();
  try {
    return await act();
  } catch (error) {
    failed(error);
    return null;
  } finally {
    button.disabled = false;
  }
}

function pick(next) {
  shape = next;
  for (const chip of $("shapes").children) chip.setAttribute("aria-checked", chip.dataset.shape === shape);
}

async function upload(files) {
  const pictures = [...files].filter((f) => f.type.startsWith("image/"));
  if (!pictures.length) return say("Choose a picture: a JPEG, PNG, WebP or HEIC.");
  $("upload").classList.add("busy");
  say(pictures.length > 1 ? `Uploading ${pictures.length} pictures` : "Uploading");
  try {
    for (const picked of pictures) {
      const { file, width, height } = await taken(picked);
      const { sha256 } = await fragment.blob(file);
      await fragment.call("add", { sha256, width, height });
    }
    say();
  } catch (error) {
    failed(error);
  } finally {
    $("upload").classList.remove("busy");
  }
}

async function remove(p) {
  await fragment.call("remove", { id: p.id });
  album.forget(p.id);
}

// The same ask again, in place of the one that failed, which stays until
// then. A painted part is painted again: its paint was never kept.
async function again(p) {
  if (p.kind === "create") {
    await fragment.call("create", { prompt: p.prompt, shape: p.shape, instead: p.id });
    return album.again(p.id);
  }
  // refused here, where it is seen, when what it was made from is gone
  await fragment.call("picture", { id: p.parent });
  if (p.kind !== "edit") return viewer.repaint(p);
  await fragment.call("edit", { id: p.parent, prompt: p.prompt, instead: p.id });
  album.again(p.id);
}

const viewer = new Viewer($("viewer"), {
  mayEdit: edits,
  me: () => me,
  remove,
  reuse: (p) => {
    $("prompt").value = p.prompt;
    if (p.shape) pick(p.shape);
    location.hash = "";
    $("prompt").focus();
  },
});
const open = (id) => (location.hash = id);

function draw(error) {
  if (error) return failed(error);
  if (!album.ready || !me) return;
  drawGallery($("gallery"), { open, ...(edits() ? { again: (p) => again(p).catch(failed), remove: (p) => remove(p).catch(failed) } : {}) });
  const none = album.pictures.length === 0;
  $("empty").hidden = !none;
  $("older").hidden = !album.more;
  $("cost").hidden = !edits();
  if (edits()) finishParts(me, failed);
  viewer.refresh();
}

function begin() {
  $("ask").hidden = !edits();
  $("empty-text").textContent = edits() ? "Describe one above, drop a photo here, or start from one of these." : "They'll show here as they're made.";
  if (!edits()) return;
  $("ideas").append(...IDEAS.map((idea) => el("button.quiet", { type: "button", onclick: () => ($("prompt").value = idea.prompt, pick(idea.shape), $("prompt").focus()) }, idea.say)));
  document.addEventListener("dragover", (e) => e.dataTransfer.types.includes("Files") && e.preventDefault());
  document.addEventListener("drop", (e) => {
    if (!e.dataTransfer.files.length) return;
    e.preventDefault();
    upload(e.dataTransfer.files);
  });
  document.addEventListener("paste", (e) => {
    if (e.clipboardData.files.length) upload(e.clipboardData.files);
  });
}

$("shapes").append(
  ...Object.entries(SHAPES).map(([ratio, name]) =>
    el("button.chip", { type: "button", role: "radio", title: name, "aria-label": `${name}, ${ratio}`, "data-shape": ratio, onclick: () => pick(ratio) }, outline(ratio)),
  ),
);
pick(shape);
$("upload").prepend(icon("upload"));

$("ask").onsubmit = (e) => {
  e.preventDefault();
  const prompt = $("prompt").value.trim();
  if (!prompt) return $("prompt").focus();
  // the words stay, for another take of them
  held($("create"), () => fragment.call("create", { prompt, shape }));
};
$("prompt").onkeydown = (e) => {
  if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
  e.preventDefault();
  $("ask").requestSubmit();
};
$("file").onchange = () => {
  upload($("file").files);
  $("file").value = "";
};
$("older").onclick = () => held($("older"), () => album.showOlder());

watch(draw);
async function route() {
  try {
    await viewer.show(Number(location.hash.slice(1)) || null);
    // one opened by its link may be a part, past the pages shown
    if (edits()) finishParts(me, failed);
  } catch (error) {
    failed(error);
  }
}
window.addEventListener("hashchange", route);
fragment.me().then((who) => {
  me = who;
  begin();
  draw();
  return route();
});
