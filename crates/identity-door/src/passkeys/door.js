// The passkey door's page (passkeys.rs): sign in, enroll from an invite,
// add a passkey, save new backup words or (the home's owner) invite, list
// and remove the home's people, or recover a lost passkey by the backup key. Served by the door itself from its own origin; it loads
// nothing else. The browser's WebAuthn does the ceremony; the door checks
// it. The backup key (backup.rs) is made here, by WebCrypto, from words
// that never leave this page: the door gets its public key and its
// signatures alone. pages.rs puts "use strict" and BIP-39's English list,
// `WORDS`, before this script.

const main = document.querySelector("main");
const base = main.dataset.base;
const say = (text, bad) => {
  const p = document.getElementById("said");
  p.textContent = text;
  p.className = bad ? "bad" : "";
};

// base64url <-> bytes, for browsers without the JSON helpers
const b64 = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
const unb64 = (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((s.length + 3) % 4)), (c) => c.charCodeAt(0));

function creationOptions(o) {
  if (window.PublicKeyCredential?.parseCreationOptionsFromJSON) return PublicKeyCredential.parseCreationOptionsFromJSON(o);
  return { ...o, challenge: unb64(o.challenge), user: { ...o.user, id: unb64(o.user.id) }, excludeCredentials: (o.excludeCredentials || []).map((c) => ({ ...c, id: unb64(c.id) })) };
}
function requestOptions(o) {
  if (window.PublicKeyCredential?.parseRequestOptionsFromJSON) return PublicKeyCredential.parseRequestOptionsFromJSON(o);
  return { ...o, challenge: unb64(o.challenge), allowCredentials: (o.allowCredentials || []).map((c) => ({ ...c, id: unb64(c.id) })) };
}
function asJSON(cred) {
  if (cred.toJSON) return cred.toJSON();
  const r = cred.response;
  const response = { clientDataJSON: b64(r.clientDataJSON) };
  if (r.attestationObject) response.attestationObject = b64(r.attestationObject);
  if (r.authenticatorData) response.authenticatorData = b64(r.authenticatorData);
  if (r.signature) response.signature = b64(r.signature);
  if (r.userHandle) response.userHandle = b64(r.userHandle);
  return { id: cred.id, rawId: b64(cred.rawId), type: cred.type, response, clientExtensionResults: cred.getClientExtensionResults() };
}

// ---- the backup key (backup.rs): 12 words, 16 bytes, an Ed25519 key

const enc = new TextEncoder();
const hex = (bytes) => Array.from(new Uint8Array(bytes), (b) => b.toString(16).padStart(2, "0")).join("");
const sha256 = async (bytes) => new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));

// 16 bytes as 12 words: their 128 bits, then the first 4 of their SHA-256,
// 11 bits a word (BIP-39's)
async function wordsOf(entropy) {
  let bits = Array.from(entropy, (b) => b.toString(2).padStart(8, "0")).join("");
  bits += ((await sha256(entropy))[0] >> 4).toString(2).padStart(4, "0");
  return Array.from({ length: 12 }, (_, i) => WORDS[parseInt(bits.slice(i * 11, i * 11 + 11), 2)]);
}

// the 16 bytes 12 typed words stand for, or what is wrong with them
async function entropyOf(text) {
  const typed = text.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (typed.length !== 12) throw new Error(`Backup words are 12 words; these are ${typed.length}.`);
  let bits = "";
  for (const w of typed) {
    const i = WORDS.indexOf(w);
    if (i < 0) throw new Error(`"${w}" is not one of the backup words' list: check its spelling.`);
    bits += i.toString(2).padStart(11, "0");
  }
  const entropy = Uint8Array.from({ length: 16 }, (_, i) => parseInt(bits.slice(i * 8, i * 8 + 8), 2));
  if ((await sha256(entropy))[0] >> 4 !== parseInt(bits.slice(128), 2)) throw new Error("These are not backup words: check each one, and their order.");
  return entropy;
}

// the key the 16 bytes stand for: its seed the SHA-256 of the domain and
// the bytes, as an Ed25519 PKCS#8 key
async function keyOf(entropy) {
  const seed = await sha256(new Uint8Array([...enc.encode("fragment backup key v1 seed\n"), ...entropy]));
  const pkcs8 = new Uint8Array([0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20, ...seed]);
  const key = await crypto.subtle.importKey("pkcs8", pkcs8, { name: "Ed25519" }, true, ["sign"]);
  return { key, publicKey: hex(unb64((await crypto.subtle.exportKey("jwk", key)).x)) };
}

// the key's signature of one step: its purpose and its flow's SHA-256
async function signed(k, purpose, flow) {
  const message = `fragment backup key v1\n${purpose}\n${hex(await sha256(enc.encode(flow)))}`;
  return hex(await crypto.subtle.sign({ name: "Ed25519" }, k.key, enc.encode(message)));
}

// whether this browser's WebCrypto makes and signs with the backup key
// (Ed25519: Chrome 137, Firefox 129, Safari 17), found before any words
// are shown, so none are written down for a key the browser cannot use
const OLD_BROWSER = "This browser cannot use backup words: update it, or open this page in another browser.";
const ed25519 = keyOf(new Uint8Array(16)).then((k) => signed(k, "check", "")).then(() => true, () => false);
async function needEd25519() {
  if (!(await ed25519)) throw new Error(OLD_BROWSER);
}

// new words: shown, and answered once the person types them back
async function newWords() {
  const entropy = crypto.getRandomValues(new Uint8Array(16));
  const box = document.getElementById("words");
  const keep = document.getElementById("keep");
  document.getElementById("shown").replaceChildren(...(await wordsOf(entropy)).map((w) => Object.assign(document.createElement("li"), { textContent: w })));
  keep.words.value = "";
  box.hidden = false;
  return new Promise((done) => {
    keep.onsubmit = (ev) => {
      ev.preventDefault();
      run(keep, async () => {
        if (hex(await entropyOf(keep.words.value)) !== hex(entropy)) throw new Error("Those are not the words above: check each one, and their order.");
        box.hidden = true;
        done(entropy);
      });
    };
  });
}

async function post(path, body) {
  const r = await fetch(base + path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({ error: "the door did not answer" }));
  if (!r.ok) throw new Error(j.error || "refused");
  return j;
}
const create = async (options) => asJSON(await navigator.credentials.create({ publicKey: creationOptions(options.publicKey) }));
const get = async (options) => asJSON(await navigator.credentials.get({ publicKey: requestOptions(options.publicKey) }));

function busy(form, on) {
  for (const b of form.querySelectorAll("button")) b.disabled = on;
}

async function run(form, steps) {
  busy(form, true);
  say("");
  try {
    await steps();
  } catch (e) {
    say(e.name === "NotAllowedError" ? "The passkey was not used: try again." : e.message, true);
  } finally {
    busy(form, false);
  }
}

const signin = document.getElementById("signin");
signin?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  run(signin, async () => {
    const begun = await post("/passkeys/signin/begin", { state: main.dataset.state, email: signin.email.value });
    const done = await post("/passkeys/signin/finish", { flow: begun.flow, credential: await get(begun.options) });
    say("Signed in.");
    location.assign(done.redirect);
  });
});

function onward(to) {
  const made = document.getElementById("made");
  made.querySelector("a").href = to;
  made.hidden = false;
}

// an invite: the backup words first, then the passkey; the account is made
// with both, so a page closed before then makes nothing and the invite
// still works
const enroll = document.getElementById("enroll");
if (enroll) {
  ed25519.then((ok) => (ok ? newWords() : Promise.reject(new Error(OLD_BROWSER)))).then((entropy) => {
    enroll.hidden = false;
    say("Your words are saved here. Now make your passkey.");
    enroll.addEventListener("submit", (ev) => {
      ev.preventDefault();
      run(enroll, async () => {
        const k = await keyOf(entropy);
        const begun = await post("/passkeys/enroll/begin", { invite: main.dataset.invite });
        const credential = await create(begun.options);
        const backup = { public_key: k.publicKey, signature: await signed(k, "enroll", begun.flow) };
        const done = await post("/passkeys/enroll/finish", { flow: begun.flow, credential, backup });
        enroll.hidden = true;
        say("Your account is made: your passkey and your backup words.");
        onward(done.continue);
      });
    });
  }, (e) => say(e.message, true));
}

// a lost passkey: the backup words sign for a new one, checked by the door
// before the device makes it (a passkey made for words the door refuses
// could take the place of one of that device's that worked)
const recover = document.getElementById("recover");
recover?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  run(recover, async () => {
    await needEd25519();
    const k = await keyOf(await entropyOf(recover.words.value));
    const begun = await post("/passkeys/recover/begin", { email: recover.email.value });
    const backup = { signature: await signed(k, "recover", begun.flow) };
    await post("/passkeys/recover/check", { flow: begun.flow, backup });
    const credential = await create(begun.options);
    const done = await post("/passkeys/recover/finish", { flow: begun.flow, credential, backup });
    recover.hidden = true;
    say("Your new passkey is made. Your other passkeys no longer sign in.");
    onward(done.continue);
  });
});

// new backup words, approved by one of the account's passkeys
const replace = document.getElementById("replace");
replace?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  run(replace, async () => {
    await needEd25519();
    const k = await keyOf(await newWords());
    const begun = await post("/passkeys/backup/begin", { email: replace.email.value });
    const credential = await get(begun.options);
    await post("/passkeys/backup/finish", { flow: begun.flow, credential, backup: { public_key: k.publicKey, signature: await signed(k, "replace", begun.flow) } });
    say("Your new backup words are saved. The old ones no longer work.");
  });
});

const add = document.getElementById("add");
add?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  run(add, async () => {
    const begun = await post("/passkeys/add/begin", { email: add.email.value });
    const proved = await post("/passkeys/add/prove", { flow: begun.flow, credential: await get(begun.options) });
    await post("/passkeys/add/finish", { flow: proved.flow, credential: await create(proved.options) });
    say("The new passkey is added.");
  });
});

// the home's owner's acts, each approved by one of the owner's passkeys
// (the door says no to anyone else once theirs has answered)
async function approved(begin, step) {
  const begun = await post(begin, step);
  return post("/passkeys/owner/finish", { flow: begun.flow, credential: await get(begun.options) });
}

// an invite: its link shown, for the owner to send; someone removed is
// brought back instead, to sign in with their own passkey or words
const invite = document.getElementById("invite");
invite?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  const link = document.getElementById("link");
  link.hidden = true;
  run(invite, async () => {
    const made = await approved("/passkeys/invite/begin", { email: invite.email.value, invitee: invite.invitee.value });
    if (made.back) {
      say(`${made.back} is back in this home. They sign in with their own passkey, or their backup words.`);
      return;
    }
    link.value = made.invite;
    link.hidden = false;
    link.select();
    say("Send them this link. It makes their account, once, within a day.");
  });
});

// the home's people, the owner first; each other one removed by another
// approval
const people = document.getElementById("people");
people?.addEventListener("submit", (ev) => {
  ev.preventDefault();
  const listed = document.getElementById("listed");
  listed.hidden = true;
  run(people, async () => {
    const owner = people.email.value;
    const shown = await approved("/passkeys/people/begin", { email: owner });
    listed.replaceChildren(...shown.people.map((p) => {
      const li = document.createElement("li");
      li.dataset.email = p.email;
      li.dataset.id = p.id;
      li.append(Object.assign(document.createElement("span"), { textContent: p.owner ? `${p.email} (you, the owner)` : p.email }));
      if (!p.owner) {
        const remove = Object.assign(document.createElement("button"), { type: "button", textContent: "Remove" });
        remove.addEventListener("click", () => run(listed, async () => {
          const done = await approved("/passkeys/remove/begin", { email: owner, person: p.id });
          li.remove();
          say(`${done.removed} is removed: they can no longer sign in here. Invite them again to bring them back.`);
        }));
        li.append(remove);
      }
      return li;
    }));
    listed.hidden = false;
    say(shown.people.length === 1 ? "Only you are here." : `${shown.people.length} people are here, you first.`);
  });
});

// the page answers now (a test waits for this before it presses a button)
// in an embedder's frame (PasskeysConfig::embedded_by) only the sign-in
// shows: the door's other pages refuse every frame, so its links open them
// in a tab of their own
if (window.top !== window) {
  for (const a of main.querySelectorAll("a[href]")) {
    a.target = "_blank";
    a.rel = "noopener";
  }
}

main.dataset.ready = "1";
