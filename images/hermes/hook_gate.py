"""Hermes v0.23.2 runs a plugin's `pre_tool_call` and `post_tool_call`
callbacks on a worker with a timeout, and skips a call when the same
callback still runs for the same call. It knows the call by its
`tool_call_id` alone (`_hook_call_identity`), which the model's provider
names. Some providers name every response's first call alike (`call_0`),
so two sessions calling a tool at the same moment (a delegated group's two
children, or two chats of one agent) are one call to it: the second is
skipped. A skipped `pre_tool_call` fails closed, so that tool never runs
("pre_tool_call plugin callback timed out or is still running"), and the
model is told it was blocked. A skipped `post_tool_call` loses the step.
The image's own `fragment-skill-fork` hooks every tool call, so every
agent has the gate.

A call here is known by its session and task too. Only the same call of
the same session (Hermes renames an id said again within one) waits on
another, as upstream intends; a hung callback's back-off is unchanged.
Delete when upstream's `_hook_call_identity` names the session
(`hermes_hooks_tell_sessions_apart` in images/bridge/tests/docker.rs
fails then).
"""

from hermes_cli import plugins_dispatch


def install():
    upstream = plugins_dispatch._hook_call_identity

    def by_session(kwargs, hook_name=""):
        call = upstream(kwargs, hook_name)
        if call is None:
            return None
        return (str(kwargs.get("session_id") or ""), str(kwargs.get("task_id") or ""), call)

    plugins_dispatch._hook_call_identity = by_session
