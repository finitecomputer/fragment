"""Run in the pinned image: a session's tool call is never blocked, nor its
end unobserved, because another session's call the provider named alike is
still in the same hook."""
import sys
sys.path.insert(0, '/opt/fragment')
import threading

from hermes_cli.plugins import PluginManager


def two_calls(hook, sessions):
    """Two calls both named `call_0`, as a provider names each response's
    first call; the second made while the hook's callback still runs for
    the first. What the second's hook returned, and the sessions the
    callback ran for."""
    manager = PluginManager()
    inside, release = threading.Event(), threading.Event()
    ran = []

    def callback(**kwargs):
        ran.append(kwargs['session_id'])
        if len(ran) == 1:
            inside.set()
            assert release.wait(10), 'the test released the first call'

    manager._hooks = {hook: [callback]}

    def call(session):
        return manager.invoke_hook(hook, tool_name='terminal', args={'command': 'true'}, task_id=session,
                                   session_id=session, tool_call_id='call_0', turn_id=session + '-turn')

    first = threading.Thread(target=call, args=(sessions[0],))
    first.start()
    assert inside.wait(10), 'the first call reached its callback'
    second = call(sessions[1])
    release.set()
    first.join(10)
    assert not first.is_alive()
    return second, ran


BLOCKED = [{'action': 'block', 'message': 'pre_tool_call plugin callback timed out or is still running'}]

# The pinned Hermes: another session's call is the same call to the gate.
# Fails once upstream tells sessions apart: delete the adapter.
assert two_calls('pre_tool_call', ['parent', 'child']) == (BLOCKED, ['parent']), 'upstream tells sessions apart now'
assert two_calls('post_tool_call', ['parent', 'child']) == ([], ['parent'])

import hook_gate
hook_gate.install()

# Each session's call is its own: it runs, and its hook sees it.
assert two_calls('pre_tool_call', ['parent', 'child']) == ([], ['parent', 'child'])
assert two_calls('post_tool_call', ['parent', 'child']) == ([], ['parent', 'child'])
# One session's same call still waits on itself, as upstream gates it.
assert two_calls('pre_tool_call', ['parent', 'parent']) == (BLOCKED, ['parent'])
print('a call named alike: blocked across sessions before, each its own after')
