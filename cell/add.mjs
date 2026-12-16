// The page a person puts a fragment on their phone's home screen from
// (FIN-870, a prototype; crates/core/src/phone.rs serves it as the
// fragment's `__add`). It shows only the steps of the phone in hand, in
// that phone's own words for its buttons:
//   iPhone, in Finite from its icon   the sheet iOS opened this page in: Share is at its foot
//   iPhone, in a browser              Share, wherever that browser keeps it
//   Android, in a window of Finite's  Chrome never offers it there: its menu's own item
//   Android, in Chrome                our button, once Chrome offers it (`beforeinstallprompt`),
//                                     its menu's own item when it does not
// A page asked for again after that window was put away reads all this anew.

const { title } = document.body.dataset;
const ART = document.querySelector('link[rel="icon"]').href;
const main = document.getElementById("add");

const agent = navigator.userAgent;
const iphone = /iPhone|iPod/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
const ipad = /iPad/.test(agent) || (iphone && !/iPhone|iPod/.test(agent));
const android = /Android/.test(agent);
const standalone = navigator.standalone === true || matchMedia("(display-mode: standalone)").matches;

const SVG = {
  share: ["M12 3v12", "m16 6-4-4-4 4", "M8 9H6a1 1 0 0 0-1 1v10a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1V10a1 1 0 0 0-1-1h-2"],
  more: ["M5 12h.01", "M12 12h.01", "M19 12h.01"],
  page: ["M4 7h16", "M4 12h16", "M4 17h10"],
  kebab: ["M12 5h.01", "M12 12h.01", "M12 19h.01"],
  plus: ["M6 3h12a3 3 0 0 1 3 3v12a3 3 0 0 1-3 3H6a3 3 0 0 1-3-3V6a3 3 0 0 1 3-3z", "M12 8v8", "M8 12h8"],
  down: ["M12 4v16", "m5 13 7 7 7-7"],
  up: ["M12 20V4", "m5 11 7-7 7 7"],
};
function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", `i-${name}`);
  for (const d of SVG[name]) {
    const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
    path.setAttribute("d", d);
    svg.append(path);
  }
  return svg;
}
function el(tag, cls, ...children) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  e.append(...children);
  return e;
}
const b = (text) => el("strong", null, text);

// the app's icon among others on a home screen: what they will have
function picture() {
  const grid = el("div", "home");
  grid.setAttribute("aria-hidden", "true");
  for (let i = 0; i < 8; i++) {
    if (i !== 5) {
      grid.append(el("span", "blank"));
      continue;
    }
    const art = el("img");
    art.src = ART;
    art.alt = "";
    grid.append(el("span", "app", art, el("small", null, title)));
  }
  return grid;
}
function steps(...list) {
  return el("ol", null, ...list.map((parts) => el("li", null, el("span", null, ...parts))));
}
function arrow(where, name) {
  const a = el("div", `arrow ${where}`, icon(name));
  a.setAttribute("aria-hidden", "true");
  return a;
}
const OWN = "It gets its own icon on your home screen and opens straight away.";
const KEPT = "Deleting the icon doesn’t delete the app.";
function show(heading, said, ...rest) {
  main.replaceChildren(picture(), el("h1", null, heading), el("p", "said", said), ...rest);
}

function iosSheet() {
  // an iPad's sheet keeps Share at its top
  const at = ipad ? " at the top" : " at the bottom";
  show(`Put ${title} on your phone`, "Four taps, right here.", steps(
    ["Tap ", b("Share"), " ", icon("share"), at],
    ["Tap ", b("View More")],
    ["Tap ", b("Add to Home Screen"), " ", icon("plus")],
    ["Tap ", b("Add")],
  ), el("p", "note", KEPT));
  if (!ipad) document.body.append(arrow("foot", "down"));
}
// Safari 27 keeps Share in the menu beside its address (seen on a phone,
// 27.2), 26 behind ••• unless a person moved its bar (its default, seen on a
// simulator, 26.5); elsewhere Share is where that browser put it
const safari = /CriOS|FxiOS|EdgiOS/.test(agent) ? 0 : Number(/Version\/(\d+)/.exec(agent)?.[1] ?? 0);
function iosBrowser() {
  const share = safari >= 27 && !ipad
    ? ["Tap ", icon("page"), " by the address, then ", b("Share"), " ", icon("share"), el("small", null, "No ", icon("page"), "? Tap ", b("Share"), ", or ", icon("more"), " first.")]
    : safari >= 26 && !ipad
    ? ["Tap ", icon("more"), ", then ", b("Share"), " ", icon("share"), el("small", null, "No ", icon("more"), "? Just tap ", b("Share"), ".")]
    : ["Tap ", b("Share"), " ", icon("share"), el("small", null, "Can’t see it? Tap ", icon("more"), " first.")];
  const pick = safari >= 26
    ? ["Tap ", b("View More"), ", then ", b("Add to Home Screen"), " ", icon("plus")]
    : ["Tap ", b("Add to Home Screen"), " ", icon("plus"), el("small", null, "Can’t see it? Tap ", b("View More"), " first.")];
  show(`Put ${title} on your phone`, OWN, steps(share, pick, ["Tap ", b("Add")]), el("p", "note", KEPT));
}
// Chrome's menu's own way
function chromeSteps(...missing) {
  return steps(
    ["Tap ", icon("kebab"), " at the top right"],
    ["Tap ", b("Add to Home screen"), ...missing],
    ["Tap ", b("Install"), ", then ", b("Install"), " again", el("small", null, "If your phone asks, tap ", b("Add to home screen"), ".")],
  );
}
function androidWindow() {
  // a Chrome before 145 had no such item here: in Chrome itself our button is
  show(`Put ${title} on your phone`, "A few taps in Chrome’s menu.", chromeSteps(el("small", null, "Can’t see it? Tap ", b("Open in Chrome browser"), ".")), el("p", "note", KEPT));
  const pointer = arrow("head", "up");
  document.body.append(pointer);
  return pointer;
}
// Chrome says `appinstalled` before Android's own last question (a
// shortcut's "Add to home screen", over this page), and nothing after it
// (Chrome 145: no focus, no event): so what this says is true of either
// answer, and it offers the way back.
function placed() {
  const retry = el("button", "quiet", "Not there? Try again");
  retry.type = "button";
  retry.onclick = () => location.reload();
  show(`Look for ${title} on your home screen`, "If your phone asks first, tap “Add to home screen”.", el("p", "note", KEPT), retry);
}
// Chrome's offer, kept until it is asked: one shows its question once, and
// Chrome makes another after a Cancel. It comes a moment after the page (or
// the Cancel): the button waits OFFER_MS for it, then Chrome's menu's steps.
const OFFER_MS = 2500;
let offer = null;
let installed = false;
let waiting = null;
function androidChrome() {
  clearTimeout(waiting);
  if (!offer) waiting = setTimeout(() => { if (!offer && !installed) chromeMenu(); }, OFFER_MS);
  const add = el("button", "primary", "Add to phone");
  add.type = "button";
  add.disabled = !offer;
  add.onclick = async () => {
    const asked = offer;
    offer = null;
    add.disabled = true;
    try {
      await asked.prompt();
      const { outcome } = await asked.userChoice;
      if (outcome !== "accepted" && !installed) androidChrome();
    } catch {
      // Chrome would not ask: its menu's own way
      if (!installed) chromeMenu();
    }
  };
  show(`Keep ${title} on your phone`, OWN, add, openHere());
}
function chromeMenu() {
  show(`Keep ${title} on your phone`, OWN, chromeSteps(), openHere());
}
function openHere() {
  const open = el("a", "quiet", "Just open it here instead");
  open.href = "./";
  return open;
}
// what follows here stands on its own: a desktop, or a phone's other browser
function elsewhere() {
  show("Open this on your phone", `On your phone, open ${title} in Finite, tap its menu, and choose Add to phone.`, openHere());
}

if (iphone) standalone ? iosSheet() : iosBrowser();
else if (android && standalone) {
  const pointer = androidWindow();
  addEventListener("appinstalled", () => {
    pointer.remove();
    placed();
  });
} else if (android) {
  addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    offer = e;
    if (!installed) androidChrome();
  });
  addEventListener("appinstalled", () => {
    installed = true;
    clearTimeout(waiting);
    placed();
  });
  androidChrome();
} else elsewhere();
