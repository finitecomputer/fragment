# `app`: a fragment's own code, in Blood

What `cloudflare:workers`' `DurableObject` and the platform's `call` and
`job` are to an `app.mjs`, for an app compiled to Wasm. One file, one
function per operation of fragment.json:

    namespace todo

    @export("app")
    pub fn main() needs { app.Host } {
        app.serve({ mut ops =>
            ops.start({ => try start() })
            ops.mutation("add", { it, call => try add(it, call) })
            ops.query("list", { it, call => try list(it, call) })
        })
    }

    @derive(app.Shape) struct New { text: str }
    @derive(app.Shape) struct Id { id: i64 }

    fn add(input: New, call: app.Call) -> Id needs { app.Host } fails { base.Oops } {
        let made = app.sql("INSERT INTO todos (text, at) VALUES (?, ?) RETURNING id", [app.of(input.text), app.of(app.now())])?.one<Id>()?
        call.publish("activity", Did { did: "added", id: made.id, … })?
        made
    }

`fragments/todo/app.blood` is 65 lines beside its app.mjs's 53: the types
are the difference. An operation fails with `fail base.oops("words")`, which
a person reads as they read an `Error`'s.

| | |
|---|---|
| `ops.start` | makes the tables, before any call |
| `ops.mutation(name, f)` | `f(input, call)`: its SQL and all it asks of `call` commit together; it may not wait |
| `ops.query(name, f)` | `f(input, call)`: may wait for files and search |
| `ops.job(name, f)` | `f(input, job)`: each `job.…` is a durable step |
| `ops.fetch(f)` | the app's own routes: `Request` to `Response` |
| `app.sql(query, [app.of(x), …])?` | `.all<T>()?`, `.first<T>()?`, `.one<T>()?`, `.len()?` |
| `call.publish`, `.push`, `.write`, `.write_bytes`, `.remove` | once the mutation commits |
| `app.read`, `read_bytes`, `list`, `stat` | the files at main |
| `app.search(what, input)`, `app.fault()` | the search index, and what a refusal was |
| `job.call`, `.tell`, `.read`, `.invoke`, `.publish`, `.push`, `.fetch`, `.sleep`, `.ai`, `.members`, `.people`, `.presence`, `.read_file`, … | a job's steps |
| `app.now`, `uuid`, `random`, `log` | |
| `app.trim`, `one_line`, `cut`, `units`, `points`, `string`, `held`, `round`, `upper_first` | text and numbers as JavaScript has them, for an app that takes over from one |

| `job.say(channel, body, kind)` | a publish whose sequence number nobody asks for |
| `app.origin(url)?`, `form(pairs)`, `component(s)` | `new URL(url).origin` (the platform's own), `URLSearchParams`, `encodeURIComponent` |
| `app.json(x)`, `from_json<T>(text)`, `value(text)?` | |
| `app.truthy`, `same`, `with`, `entries`, `object_of`, `number`, `parse_float` | a `std.json.Value` as JavaScript has it: `v ? …`, `===`, `{ ...v, [key]: x }`, `Object.entries` |

An operation's types are its own, and what does not fit them is refused
before it runs. Where a body may be anything (a record someone posted),
take a `std.json.Value`.

**`@derive(app.Shape)`, never `std.Json`,** for what crosses as JSON:

- the same rules and words as `std.Json` (a test holds the two to each
  other on 6,000 broken texts), with one shared reader and writer, so a
  type costs a few hundred bytes and not 5 to 20 KB;
- `@app.Shape(rename: "type")` names a member that is a word of Blood's;
- an `Option` with `@app.Shape(omit_empty)` is left out when it is `.None`,
  and is `null` without it. `Option<std.json.Value>` with it keeps the two
  apart: `.None` is a member that is not there, `.Some(.Null)` is `null`;
- a member whose type is a struct with `@app.Shape(flatten)` stands beside
  the others;
- an input nests 128 levels at most: the platform itself reads 127.

## Build and test

    app/build.py fragments/todo out/todo.wasm      # needs blood, and rustc's rust-lld or BLOOD_WASM_LD
    NODE_MODULES=<repo>/node_modules app/test.sh   # everything below; or app/test.sh todo board
    HOW=--opt=z … app/test.sh brain                # the same on the smaller build
    WASM_OPT=… app/sizes.py out/todo.wasm          # what makes it large

- `test/trial_test.mjs`: an app that asks for all an app can, beside its
  JavaScript twin, in the repo's pinned workerd behind the cell's
  platform.mjs; then traps, waits and stack overflows.
- `fragments/*/side_by_side.mjs`: a ported app beside its template's
  app.mjs, on the same calls with the same clock and chance. Every answer,
  effect, step and refusal is compared, and both databases whole. Half way
  through its random calls each app goes on with the database the other
  has kept (`Pair.swap`).
- `fragments/vendors`: the connectors' Slack and Telegram, `blood/fakes`
  as a program beside the lab (`VENDORS`); `lab/vendor.mjs` takes a job's
  steps to it. SimpleX's door is `fragments/simplex/door.mjs`.
- `test/as_blood`: the repo's own tests of its templates, run on the Blood
  apps with not a word of them changed; a test that imports one of the
  connectors' shared modules gets `fragments/applib` (`applib.wasm`).
- `test/measure.mjs`: bytes, cold start, warm calls, memory.

`js/app.mjs` is the module's JavaScript half; the cell serves it as
`app.js`.

## What to know

- Nothing is kept from call to call but the database: every call starts
  with the memory the module starts with.
- An integer is an `i64`, but crosses as a JavaScript number, exact to 2^53.
- A module is 94 KB for the smallest app and 719 KB for the largest
  (telegram, 120 KB of JavaScript); `--opt=z` takes 11 to 21 % off. It
  must stay under 1 MiB to be committed. `app/sizes.py` says what is large.
- Some of `std` is large, and has a small twin here: `std.url.parse` is
  140 KB (`app.origin`), `js.of<i64>` 24 KB (`app.number`),
  `std.url.encode_form` 12 KB (`app.form`), `std.text.join` 10 KB
  (`app.joined`), `std.text.find` 8 KB (`app.find`), a `std.Map` 6 KB.
- A generic function is written out once for each type: keep in it only what
  needs the type, and give the rest to a plain `@inline(never)` one.
- A step or a wait that fails is caught with `let r = try job.…` and a
  `match r`; `match try f() { … }` does not parse.
- A stack is 256 KiB; running over it is a trap, not another value's bytes.
- `blood build --dev` makes a module no engine takes (Blood 0.0.19 loads
  through 64-bit addresses there); build.py builds for release.
- Text is UTF-8, so half of a character does not exist: `app.cut` leaves
  U+FFFD where `slice` leaves a lone surrogate.
