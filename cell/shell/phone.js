// Finite on a phone, and an app's way to its home screen (FIN-870, a
// prototype). An app goes by a page of its own address (`__add`, cell/
// add.mjs), which a phone adds it from; Finite itself by one row of
// Settings, and nothing asks anyone.
import { icon } from "./icons.js";
import { closeOnOutsidePress } from "./dialog.js";
import { el } from "./settings.js";

const agent = navigator.userAgent;
export const iphone = /iPhone|iPod|iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
export const android = /Android/.test(agent);
export const onPhone = iphone || android;
const standalone = () => navigator.standalone === true || matchMedia("(display-mode: standalone)").matches;

// Chrome's offer to add Finite, kept for Settings' row: it asks only there
let offer = null;
if (android) addEventListener("beforeinstallprompt", (e) => { e.preventDefault(); offer = e; });

const strong = (text) => el("strong", null, text);
const step = (...parts) => {
  const li = el("li");
  const said = el("span");
  said.append(...parts);
  li.append(said);
  return li;
};
function sheet(label, ...children) {
  const dialog = el("dialog", "phone-sheet");
  dialog.setAttribute("aria-label", label);
  dialog.autofocus = true; // the sheet itself, so no button opens ringed
  dialog.append(...children);
  closeOnOutsidePress(dialog);
  dialog.addEventListener("close", () => dialog.remove());
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}
// a home screen with `art` among its icons
function home(art, title) {
  const grid = el("div", "phone-home");
  grid.setAttribute("aria-hidden", "true");
  // bounded: 8 icons
  for (let i = 0; i < 8; i++) {
    if (i !== 5) {
      grid.append(el("span", "blank"));
      continue;
    }
    const app = el("span", "app");
    app.append(art, el("small", null, title));
    grid.append(app);
  }
  return grid;
}

// An app's "Add to phone": its own page, by `open`, in the tap that asked
// (a phone opens no window later). An iPhone hears first what is next;
// Android's page is itself the question.
export function addApp(title, art, open) {
  if (!iphone) return open();
  const go = el("button", "phone-go", "Continue");
  go.type = "button";
  const dialog = sheet(`Add ${title} to phone`, home(art, title), el("h2", null, `Keep ${title} on your phone`),
    el("p", null, "It gets its own icon on your home screen and opens straight away."), go,
    el("p", "phone-next", standalone() ? "Next: four taps in Apple’s menu. We’ll show you." : "Next: a few taps in Apple’s menu. We’ll show you."));
  go.onclick = () => { open(); dialog.close(); };
}

// Safari 27 keeps Share in the menu beside its address, 26 behind ••• unless
// a person moved its bar (cell/add.mjs)
const safari = /CriOS|FxiOS|EdgiOS|iPad|Macintosh/.test(agent) ? 0 : Number(/Version\/(\d+)/.exec(agent)?.[1] ?? 0);
function small(...parts) {
  const hint = el("small");
  hint.append(...parts);
  return hint;
}
function finiteSteps() {
  if (iphone && safari >= 26) {
    const share = safari >= 27
      ? step("Tap ", icon("pageMenu"), " by the address, then ", strong("Share"), " ", icon("share"), small("No ", icon("pageMenu"), "? Tap ", strong("Share"), ", or ••• first."))
      : step("Tap •••, then ", strong("Share"), " ", icon("share"), small("No •••? Just tap ", strong("Share"), "."));
    return [share, step("Tap ", strong("View More"), ", then ", strong("Add to Home Screen"), " ", icon("addHome")), step("Tap ", strong("Add"))];
  }
  if (iphone) {
    return [step("Tap ", strong("Share"), " ", icon("share"), small("Can’t see it? Tap ••• first.")),
      step("Tap ", strong("Add to Home Screen"), " ", icon("addHome"), small("Can’t see it? Tap ", strong("View More"), " first.")), step("Tap ", strong("Add"))];
  }
  return [step("Tap ⋮ at the top right"), step("Tap ", strong("Add to Home screen")),
    step("Tap ", strong("Install"), ", then ", strong("Install"), " again", small("If your phone asks, tap ", strong("Add to home screen"), "."))];
}

// Settings' row for Finite itself: none off a phone, nor in the Finite a
// phone already opens from its home screen.
export function finiteRow(actionLine) {
  if (!onPhone || standalone()) return [];
  const add = el("button", "quiet", "Add");
  add.type = "button";
  const row = actionLine("Finite on your home screen", add);
  const guide = () => {
    const art = el("img");
    art.src = "/__shell/apple-touch-icon.png";
    art.alt = "";
    const list = el("ol");
    list.append(...finiteSteps());
    sheet("Add Finite to phone", home(art, "Finite"), el("h2", null, "Put Finite on your phone"), list);
  };
  add.onclick = async () => {
    if (offer) {
      const asked = offer;
      offer = null;
      let outcome;
      try {
        await asked.prompt();
        ({ outcome } = await asked.userChoice);
      } catch {
        return guide(); // Chrome would not ask: its menu's own way
      }
      if (outcome !== "accepted" || row.querySelector(".phone-said")) return;
      // Android may ask once more, and never says what was answered
      add.textContent = "Add again";
      row.firstElementChild.after(el("p", "phone-said", "Look for Finite on your home screen. If your phone asks, tap “Add to home screen”."));
      return;
    }
    guide();
  };
  return [row];
}
