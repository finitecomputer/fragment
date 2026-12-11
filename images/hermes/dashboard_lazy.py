"""Pinned Hermes mounts its dashboard (`hermes_cli.web_server`, FastAPI and
about 690 routes) as soon as a supervised gateway is READY
(`gateway.run_api.warm_gateway_dashboard`), for Hermes' Desktop app and
the dashboard's page, which call its routes at once. A computer serves
neither: its agents are reached through the bridge and the Relay, its
desktop is the image's own screen, and the boot disables the dashboard's
auth providers (S3b made the dashboard lazy). So the mount only competed
with a wake's first turn: the message arrives as the gateway is READY,
and the dashboard's import held Python's lock beside that turn (FIN-1203:
about 1.7 s of CPU in the turn's first 3 s, on a computer).

Not warmed, the dashboard mounts on its first request, if one ever comes,
as Hermes mounts it for a gateway it does not warm
(`GatewayDashboardMount.ensure`). The debt ledger's "Hermes' dashboard
waits for a request" says when this goes
(`hermes_dashboard_waits_for_a_request` in images/bridge/tests/docker.rs).
"""

import inspect

from gateway import run_api


def install():
    """Whether pinned Hermes' warm-up was found and left out."""
    if not inspect.isfunction(getattr(run_api, "warm_gateway_dashboard", None)):
        return False

    def mounted_on_first_request(runner):
        return None

    run_api.warm_gateway_dashboard = mounted_on_first_request
    return True
