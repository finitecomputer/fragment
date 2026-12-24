# worker: the Workers runtime for Blood

What workers-rs is to the Rust cell: requests, Durable Objects, SQLite, R2,
queues, sockets, streams. The Blood half is the `*.blood` files here, its
JavaScript half is `js/`, and `build.py` makes a module of the two.

## A Worker

```blood
@export("app")
pub fn app(_ctx: u32, _env: u32) needs { worker.Host } {
    worker.serve(App {}, { me, move ev => try me.on(ev) })
}

@export("Room")
pub fn room(ctx: u32, env: u32) needs { worker.Host } {
    let me = Room.new(worker.State.given(ctx), worker.Env.given(env))
    worker.serve(me, { me, move ev => try me.on(ev) })
}
```

`on` takes an `Event` (`Fetch`, `Queue`, `Scheduled`, `Alarm`, `Message`,
`Closed`, `Errored`, `Task`, `Call`) and answers `Done`, a `Response` or a
`Value`, or fails with `base.Oops`. A whole one is in `test/app`.

    build.py PACKAGE MANIFEST OUT [--wasm-opt=BIN] [--esbuild=BIN] [--sizes]

writes `index.js`, `index_bg.wasm` and the runtime. The manifest
(`test/worker.json`; `build.py` lists its keys) says which export is the
Worker, which are classes, and which functions JavaScript calls by name.
`index.js` exports the handlers as `default`, each class, each group of
calls, and `stats`. The classes are plain ones, as workers-rs makes them: an
entry like `test/entry.mjs` wraps them in `DurableObject`.

## From workers-rs

| Rust | here |
| --- | --- |
| `#[event(fetch)]`, `#[durable_object]`, `#[wasm_bindgen]` | an `@export` that calls `serve`, and the manifest |
| `x.await` | the call itself |
| `worker::Error` | `base.Oops`, with the same words |
| `Url` | `std.url.Url` |
| `JsValue`, `js_sys::*`, `web_sys::*`, `Reflect`, `JsFuture` | `JsValue`: `.global`, `.construct`, `.get`, `.set`, `.call`, `.settled` |
| `Fetch::Request(r).send()` | the same; `send_with_signal` too |
| `join_all`, `join!`, `select`, a race with `Delay` | `join_all`, `join`, `select`, `within` |
| `futures::lock::Mutex<()>`, `mpsc`, `oneshot` | `Mutex`, `Channel` |
| `RefCell`, `Rc<RefCell>`, `thread_local!` | `RefCell`, its `.clone()`, `local` |
| `ctx.wait_until(async …)`, `spawn_local` | `ctx.wait_until(value)`, `spawn(value)`: "Work that goes on" |
| `Date::now()`, `getrandom` | `Date.now()` or `now_ms()`, `random_bytes` |
| `console_log!("{x}")` | `console_log("$x")` |

Every function that reaches the host says `needs { worker.Host }`.
A closure cannot fail with what is around it, so one that may fail gives its
`Result`: `join_all(xs, { x => try ask(x) })`.

## Waiting

Blood is synchronous. A call that waits suspends its whole Wasm stack
(JSPI): V8 keeps the frames, and other events run in the same instance
meanwhile. Two parts of a stack are in linear memory, and V8 does not know
of them: the shadow stack, and Blood's thread-locals. So each **activation**
(an event, a task, a branch of a `join`) has its own of both.

- One import suspends: `Host.wait`. A call that may wait answers its result
  where it has it at once, and `WAITS` where not; `waited` (core.blood) then
  waits for it.
- `Host.wait` answers the activation's number. The first thing Blood does when
  it is back is `Host.resumed(number)`, which puts its stack pointer and its
  thread-locals in place and gives the result. Other microtasks may run
  between the promise and that, so nothing may come between the two.
- The thread-locals are one small block (596 bytes in the test Worker) that
  the code finds at one address. It is swapped by copying. `build.py` reads
  that address from the linker's map, and stops if it cannot.
- Past 16 stacks, an activation that waits gives its stack to another. What
  it has there is copied out, and back to the same addresses before anything
  runs that may look at it. `waits.py` reads each finished module for whether
  that is safe; one where it is not has a stack for each activation.
- A branch that loses a `select`, or a race with `within`, is woken at once
  and thrown out by `Host.resumed`. Left waiting, V8 would keep its Wasm stack
  until it is collected and map a new one for each race.
- `provide { std.mem.Arena }` may span a wait: the arena hangs off the
  thread-locals.
- Nothing may wait in a constructor (before `serve`), in `transaction_sync`,
  or in a call the manifest has as `now`. A wait there is a trap that says so.

As in Rust, state may change across a wait. `RefCell.with` may wait, and a
second `with` meanwhile is a trap, as a `borrow_mut` held across an await is.

## What lives how long

| made | lives until |
| --- | --- |
| a `JsValue` and all that wraps one, in an event | the event is over, its tasks included |
| the same, before `serve`, or `.keep()` (`Env` and `State`: `.kept()`) | the object goes |
| a `RefCell`, `Mutex`, `Channel`, in an event | the event is over, its tasks included |
| the same, before `serve`, or `.keep()` | the object goes; a `Mutex` until `.forget()` |
| `worker.local(name, …)` | the instance goes |
| the state given to `serve` | the object goes; its values are dropped then |

A value used after its time is a trap that says so, never another's value.

## Work that goes on

`ctx.wait_until(value)` and `spawn(value)` bring `value` back as
`Event.Task`: a closure cannot outlive its call in Blood, so the work is an
enum of the program's own. `on` takes it with `task.take<Job>()`; the type
must be the one that was given. It shares its event's values. A task that
fails is logged.

## A trap

Memory after a trap is not to be trusted, so the instance is not used again,
as with workers-rs. All that is under way in it fails, `Critical …` is
logged, and the next event gets a new instance. An object is made again with
the same `ctx` and `env`: what it stored is there, what it held is not.

`build.py --names` makes a module that names its functions, so the trap's
stack says which they were. `worker.broken("why")` logs its words with it;
`base.broken`'s are lost here (`trap 9`), since `base` cannot ask the host.

A handler's `Err` is no trap. The Worker's `fetch` logs it and answers 500;
a queue's batch, an alarm or an object's call rejects, with JavaScript's own
error where Blood only passed one on.

A stack that runs over is a trap too. Each stack has a guard at its end that
is checked when the activation waits and when it ends; by then it has
written over its neighbour's memory. A build that is not `--dev` checks each
use instead (`stack.py`).

## A cancelled request

When a client goes away, the runtime stops running its request where it
waits, and says so to no promise. What Blood held on its heap for it would
never come back, so each request is also a task of its own (`ctx.waitUntil`,
js/serve.mjs) and goes on to its end, for the 30 s the runtime gives a task.

With the compatibility flag `enable_request_signal` it ends at once instead,
unless a task still runs for it. **The cell runs without the flag.** With
it, and nothing else changed, the Rust cell itself fails the e2e's
platform-agents (workerd 1.20260930.2: an answer that never comes, and
workerd died of `kj/memory.h:557`, a null `Own<>`, as it logged the
cancelled event's failed task).

A request that is cut, and the loser of a `select`, never run again: no
`defer`, no `catch`. What they had on the heap is lost to the instance, as
nothing can say what it was, so a loser should hold little.

## The boundary

`host.blood` has the convention: text and bytes are a pointer and a length,
checked against the memory's size and copied within the call, and no pointer
is kept. What comes back is written into a buffer the call was given. Where it
is larger, the host holds it until Blood takes it into one of exactly its
length. JavaScript values are numbers, never used twice in an instance.

A crossing costs more than the bytes in it, so what belongs together crosses
in one call: a request, its headers, a response, the binds of a query and its
rows (`js/requests.mjs`, `js/pack.mjs`).

## What is not Blood's own

A build that is not `--dev` changes what Blood 0.0.19 makes:

- `runtime.py` puts C and LLVM IR (`rt/`) in the place of Blood's allocator, of
  the functions that grow strings and vectors, and of its product of two
  64-bit numbers. Without them main is 3.6 % larger and a signed request runs
  1.3 times the instructions. It stops when Blood's own are not what they were.
- `shard.py` stands between `blood build` and its C compiler, and has each part
  of the program as LLVM IR.
- `lto.py` compiles and links those as one program, and `stack.py` has each
  function check its stack.

A new Blood wants another look at all of them.

## Costs

For each activation that is under way:

- its stack, 256 KiB (`stack` in the manifest), up to 16 of them; past that,
  only what it has on one while it waits. The most any of the cell's
  calls used in the whole e2e: 129 KiB in main, 153 in the computer, 59 in the
  admin Worker, 49 in the registry.
  Ones that are over are used again; Wasm memory never shrinks. An object's
  state stays at the top of the stack its constructor ran on, and events run
  below it, so an object costs its state and no stack (js/stacks.mjs);
- its thread-locals, twice copied for each switch to another activation;
- **1 MiB more from its first arena slice to its end.** Blood 0.0.19 has no
  setting for that. `Vec`, `str` and `Map` don't use the arena; `std.slice.new`
  does.

`stats()` says how much there is; with `"paint": true` in the manifest it
also says how deep the deepest stack went.

## Tests

`test.sh` builds `test/app` and runs it in the repo's pinned workerd, with
the cell's compatibility date. `WASM_OPT=<wasm-opt> test.sh` does so for the
optimized module.

A package that depends on this one tests what never asks the host natively:
`blood test cell -k "wire:"`. Each `w_*` is in `c/native.c` there and stops
the program with its name; `native.py` writes that file from `host.blood`,
and `test.sh` refuses an old one.
