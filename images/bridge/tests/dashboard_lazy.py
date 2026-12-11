# Hermes' dashboard waits for a request (FIN-1203): with the image's
# dashboard_lazy.py installed, the warm-up pinned Hermes starts when its
# gateway is READY starts nothing, and nothing imports the dashboard. Run
# with the image's Python by docker.rs (`hermes_dashboard_waits_for_a_request`);
# prints what it found and exits non-zero on a miss.
import asyncio
import inspect
import sys
import types

sys.path.insert(0, "/opt/fragment")

import dashboard_lazy  # noqa: E402
from gateway import run_api, run_bootstrap  # noqa: E402

# pinned Hermes still warms it at READY, by this name: else this is dead
warms = "warm_gateway_dashboard(runner)" in inspect.getsource(run_bootstrap)
installed = dashboard_lazy.install()


async def ready():
    runner = types.SimpleNamespace()
    runner.session_api = types.SimpleNamespace(app=run_api.GatewayDashboardMount(runner, types.SimpleNamespace()))
    # as the gateway's start does once READY
    run_api.warm_gateway_dashboard(runner)
    # an unpatched warm-up has begun its import by now
    await asyncio.sleep(1)
    return runner


runner = asyncio.run(ready())
warming = getattr(runner, "_gateway_dashboard_warmup", None)
imported = "hermes_cli.web_server" in sys.modules
print(f"Hermes warms it at READY: {warms}; installed: {installed}; a warm-up: {warming}; the dashboard imported: {imported}; mounted: {runner.session_api.app.loaded}")
sys.exit(0 if warms and installed and warming is None and not imported else 1)
