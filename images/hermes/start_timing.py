"""How long Hermes' own steps take in a start and its first turns (FIN-1203).

A wake's first reply waits on Hermes twice: its gateway's start (go, then
its Relay connected) and its first turn (the message, then its first model
call). Each step below is a Hermes function by its name, timed where it is
defined: its first FIRST_CALLS calls in this process each write one line
on stderr, in the boot's and the bridge's form:

    {"at": <ms since the epoch, as it ended>, "event": "hermes.step",
     "step": "start", "ms": 812, "n": 1}

with `"failed": true` when it raised. Durations and counts only: never a
message, a name, an id or an error's text. Timing only: each wrapper calls
the function with what it was given and gives back what it gave or raised.

The turn's own steps live in modules Hermes imports only at its warm-up
(`gateway.run._warm_turn_machinery_sync`), which imports `run_agent` first
thing: they are timed from then, so nothing here imports anything earlier
than Hermes would. A step this Hermes no longer has (an upgrade renamed
it) is said once, by name, as `hermes.timing_missing`, and goes untimed.
docs/technical-debt-ledger.md, "Hermes' steps are timed by their names".
"""

import functools
import inspect
import json
import os
import queue
import threading
import time

# Each step's first calls in a process: its start, and the first turns a
# wake waits on (a later, warm turn is not what this measures).
FIRST_CALLS = 3

# Lines waiting for the writer: more than every step's first calls; one
# past it is dropped, never waited for.
LINES_WAITING = 256

_lock = threading.Lock()
_calls = {}
_lines = queue.Queue(maxsize=LINES_WAITING)
_writer = None


def _write(lines):
    while True:
        line = lines.get()
        try:
            os.write(2, line)
        except Exception:
            pass


def _forked():
    # a child forked without exec has none of its parent's threads, and
    # maybe a lock its writer held: its own queue, and its own writer
    global _lines, _writer, _lock
    _lock = threading.Lock()
    _lines = queue.Queue(maxsize=LINES_WAITING)
    _writer = None


os.register_at_fork(after_in_child=_forked)


def say(event, **fields):
    """One line on stderr, written whole by a thread of its own, so lines
    never interleave and the caller never waits on stderr: a full pipe
    would otherwise hold Hermes' event loop at a step that writes nothing
    there itself (Codex on FIN-1203). Never raises, never blocks."""
    global _writer
    line = {"at": int(time.time() * 1000), "event": event}
    line.update(fields)
    try:
        with _lock:
            if _writer is None:
                _writer = threading.Thread(target=_write, args=(_lines,), name="start-timing", daemon=True)
                _writer.start()
        _lines.put_nowait((json.dumps(line, separators=(",", ":")) + "\n").encode())
    except Exception:
        pass


def _take(step):
    """This call's ordinal, while the step is within its first calls."""
    with _lock:
        n = _calls.get(step, 0) + 1
        if n > FIRST_CALLS:
            return None
        _calls[step] = n
        return n


def _ended(step, n, began, ok):
    fields = {"step": step, "ms": int((time.monotonic() - began) * 1000), "n": n}
    if not ok:
        fields["failed"] = True
    say("hermes.step", **fields)


def _timed(step, fn):
    if inspect.iscoroutinefunction(fn):
        @functools.wraps(fn)
        async def timed(*args, **kwargs):
            n = _take(step)
            if n is None:
                return await fn(*args, **kwargs)
            began, ok = time.monotonic(), False
            try:
                result = await fn(*args, **kwargs)
                ok = True
                return result
            finally:
                _ended(step, n, began, ok)
    else:
        @functools.wraps(fn)
        def timed(*args, **kwargs):
            n = _take(step)
            if n is None:
                return fn(*args, **kwargs)
            began, ok = time.monotonic(), False
            try:
                result = fn(*args, **kwargs)
                ok = True
                return result
            finally:
                _ended(step, n, began, ok)
    return timed


def _wrap(owner, name, step, missing):
    """`owner.name` timed as `step`: a plain function on a class (found
    through its bases, set on the class itself) or in a module. Anything
    else (absent, a static or class method, a property) is left alone and
    named in `missing`."""
    if inspect.isclass(owner):
        fn = inspect.getattr_static(owner, name, None)
    else:
        fn = owner.__dict__.get(name)
    if not inspect.isfunction(fn):
        missing.append(step)
        return
    setattr(owner, name, _timed(step, fn))


# The gateway's start, in the order it runs them (gateway/run_startup.py,
# `_start_impl`): the runner made, then its steps; its Relay's connect; the
# warm-up of the turn's machinery beside the connects; the inbound gate,
# which opens as `finish_startup_restore` ends.
RUNNER_STEPS = [
    ("__init__", "runner"),
    ("start", "start"),
    ("_start_log_startup_environment", "startup_environment"),
    ("_start_recover_previous_run", "recover_previous_run"),
    ("_start_prefilter_platforms", "prefilter_platforms"),
    ("_start_connect_pending", "connect"),
    ("_start_aggregate_connect_results", "connect_results"),
    ("_start_secondary_profiles", "secondary_profiles"),
    ("_start_finish_wiring", "finish_wiring"),
    ("_warm_turn_prerequisites", "warm_up"),
    ("_finish_startup_restore", "finish_startup_restore"),
    # a turn: a message from the moment the gateway takes it to its end
    ("_handle_message", "handle_message"),
]


# Before the runner is made, and between it and its start
# (gateway/run_bootstrap.py, `_start_gateway_runtime` and
# `_start_gateway_run_runner`), in the order they run: each by the module the
# bootstrap reads it from as it runs (an import inside the function, or its
# own module's global).
BOOT_STEPS = [
    ("run", "load_gateway_config_for_runner", "config"),
    ("bootstrap", "_start_gateway_early_environment_probe", "environment_probe"),
    ("run", "_host_attach_or_none", "host_attach"),
    ("bootstrap", "_start_gateway_reserve_profiles", "reserve_profiles"),
    ("bootstrap", "_start_gateway_claim_pid_file", "pid_file"),
    ("bootstrap", "_start_gateway_configure_logging", "logging"),
    ("startup", "recover_left_core_at_gateway_start", "recover_left_core"),
    ("runtime", "pin_launch_store", "pin_store"),
    ("runtime", "initialize_gateway_runtime", "runtime"),
    ("bootstrap", "_start_gateway_start_control_socket", "control_socket"),
    ("runtime", "start_gateway_runtime_api", "runtime_api"),
    ("run", "_discover_gateway_mcp_tools", "mcp_tools"),
]


def install():
    """The start's steps, timed from here; the turn's from the warm-up's
    imports (`_warm`)."""
    import gateway.run as run
    import gateway.run_bootstrap as bootstrap
    import gateway.run_runtime as runtime
    import gateway.run_startup as startup
    from agent import turn_api_request
    from gateway.relay import adapter as relay
    from gateway.relay import inbound_admission

    missing = []
    modules = {"run": run, "bootstrap": bootstrap, "runtime": runtime, "startup": startup}
    for module, name, step in BOOT_STEPS:
        _wrap(modules[module], name, step, missing)
    for name, step in RUNNER_STEPS:
        _wrap(run.GatewayRunner, name, step, missing)
    _wrap(relay.RelayAdapter, "connect", "relay_connect", missing)
    # a message from its Relay: taken, then admitted (a durable row), then
    # handed to the runner's `_handle_message`
    _wrap(relay.RelayAdapter, "_on_inbound", "inbound", missing)
    _wrap(inbound_admission, "admit_relay_delivery", "admission", missing)
    _wrap(run, "_resolve_gateway_model_context", "model_context", missing)
    # the request a turn's model call sends, assembled: the call's start
    _wrap(turn_api_request, "_fire_pre_api_request_hook", "api_request", missing)
    warm = run.__dict__.get("_warm_turn_machinery_sync")
    if inspect.isfunction(warm):
        run._warm_turn_machinery_sync = _warm(warm)
    else:
        missing.append("warm_up_sync")
    if missing:
        say("hermes.timing_missing", steps=missing)


def _warm(fn):
    """Hermes' warm-up, timed, its first act (importing `run_agent` and
    `model_tools`) done here first and timed apart, so the turn's steps
    are timed from then on."""
    done = []

    @functools.wraps(fn)
    def warm(*args, **kwargs):
        if not done:
            done.append(True)
            # timing only: one that fails leaves Hermes' warm-up to run as
            # it would (Codex on FIN-1203)
            try:
                began = time.monotonic()
                # in the warm-up's own order: `run_agent` loads the profile's
                # environment, which `model_tools`' discovery may read
                import run_agent
                import model_tools
                say("hermes.step", step="turn_imports", ms=int((time.monotonic() - began) * 1000), n=1)
                missing = []
                _wrap(run_agent.AIAgent, "__init__", "agent", missing)
                _wrap(run_agent.AIAgent, "_build_system_prompt", "system_prompt", missing)
                _wrap(run_agent.AIAgent, "run_conversation", "conversation", missing)
                _wrap(model_tools, "get_tool_definitions", "tool_definitions", missing)
                if missing:
                    say("hermes.timing_missing", steps=missing)
            except Exception:
                say("hermes.timing_failed")
        return fn(*args, **kwargs)

    return _timed("warm_up_sync", warm)
