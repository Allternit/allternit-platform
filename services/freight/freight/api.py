"""Authenticated local operator app, REST and streamable MCP share one writer."""
import asyncio
import secrets
from urllib.parse import urlparse
from contextlib import asynccontextmanager, suppress
from fastapi import Depends, FastAPI, HTTPException, Request
from fastapi.responses import HTMLResponse, JSONResponse, RedirectResponse
from fastapi.security import HTTPAuthorizationCredentials, HTTPBearer
from starlette.middleware.trustedhost import TrustedHostMiddleware
from .contracts import DatSnapshot, ImportBatch, PlanningRequest, VehicleChange, VersionAction, BookingCreate, BookingAction, PulseRequest, DriverEvent
from .service import FreightService


def create_app(cache, token: str, service=None, issuer_url=None):
    if len(token) < 32:
        raise ValueError("use a random bearer token of at least 32 characters")
    service = service or FreightService(cache)
    from .mcp_server import create_mcp
    from .oauth import FreightOAuth
    oauth = FreightOAuth(cache, token, issuer_url) if issuer_url else None
    mcp = create_mcp(cache, service, oauth)
    bearer = HTTPBearer(auto_error=False)

    @asynccontextmanager
    async def lifecycle(app):
        async def retention():
            while True:
                await asyncio.sleep(1)
                await asyncio.to_thread(cache.candidates)
        async with mcp.session_manager.run():
            task = asyncio.create_task(retention())
            try:
                yield
            finally:
                task.cancel()
                with suppress(asyncio.CancelledError):
                    await task
                if service.dat:
                    await asyncio.to_thread(service.dat.close)

    app = FastAPI(title="Allternit Freight", version="0.2.0", lifespan=lifecycle, max_body_size=8 * 1024 * 1024,
                  docs_url=None, redoc_url=None, openapi_url=None)
    hosts = ["127.0.0.1", "localhost", "[::1]", "testserver"]
    if issuer_url:
        hosts.append(urlparse(issuer_url).hostname)
    app.add_middleware(TrustedHostMiddleware, allowed_hosts=hosts)

    def authorize(credentials: HTTPAuthorizationCredentials | None = Depends(bearer)):
        if not credentials or not secrets.compare_digest(credentials.credentials, token):
            raise HTTPException(401, "authorization required")

    @app.middleware("http")
    async def protect(request: Request, call_next):
        if request.method in ("POST", "PUT", "PATCH"):
            body = bytearray()
            async for chunk in request.stream():
                body.extend(chunk)
                if len(body) > 8 * 1024 * 1024:
                    return JSONResponse({"detail": "request exceeds 8 MiB"}, status_code=413,
                                        headers={"Cache-Control": "no-store"})
            request._body = bytes(body)
        origin = request.headers.get("origin")
        if origin and origin != str(request.base_url).rstrip("/"):
            return JSONResponse({"detail": "cross-origin access denied"}, status_code=403)
        if request.url.path.startswith("/mcp") and oauth is None:
            if not secrets.compare_digest(request.headers.get("authorization", ""), "Bearer " + token):
                return JSONResponse({"detail": "authorization required"}, status_code=401)
        response = await call_next(request)
        response.headers["Cache-Control"] = "no-store"
        response.headers["X-Content-Type-Options"] = "nosniff"
        response.headers["Referrer-Policy"] = "no-referrer"
        return response

    @app.exception_handler(PermissionError)
    async def permission(request, exc):
        return JSONResponse({"detail": str(exc)}, status_code=403)

    @app.exception_handler(KeyError)
    async def missing(request, exc):
        return JSONResponse({"detail": "record not found, expired or access denied"}, status_code=404)

    @app.exception_handler(ValueError)
    async def conflict(request, exc):
        message = str(exc)
        return JSONResponse({"detail": message}, status_code=409 if "version conflict" in message else 422)

    @app.get("/", response_class=HTMLResponse)
    def view():
        from .ui import app_html
        return HTMLResponse(app_html(), headers={"Content-Security-Policy":
            "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; frame-ancestors 'none'; base-uri 'none'"})

    auth = [Depends(authorize)]

    @app.get("/connect/{pending}", response_class=HTMLResponse)
    def connect(pending: str):
        if not oauth:
            raise HTTPException(404)
        return HTMLResponse(oauth.consent_page(pending), headers={"Content-Security-Policy":
            "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'"})

    @app.post("/connect/{pending}")
    async def consent(pending: str, request: Request):
        if not oauth:
            raise HTTPException(404)
        form = await request.form()
        url = oauth.consent(pending, str(form.get("csrf", "")), str(form.get("operator_token", "")), str(form.get("decision", "")))
        return RedirectResponse(url, status_code=303)

    @app.get("/v1/freight/status", dependencies=auth)
    def status(): return service.status()

    @app.get("/v1/freight/workspace", dependencies=auth)
    def workspace(): return service.workspace()

    @app.post("/v1/freight/dat/open", dependencies=auth)
    def dat_open():
        if not service.dat:
            raise HTTPException(409, "DAT browser adapter is not configured")
        return service.dat.open()

    @app.post("/v1/freight/dat/capture", dependencies=auth)
    def dat_capture():
        if not service.dat:
            raise HTTPException(409, "DAT browser adapter is not configured")
        return service.dat.capture()

    @app.post("/v1/freight/dat/snapshot", dependencies=auth)
    def dat_snapshot(snapshot: DatSnapshot):
        return service.dat_snapshot(snapshot)

    @app.post("/v1/freight/import", dependencies=auth)
    def ingest(batch: ImportBatch): return cache.ingest(batch)

    @app.get("/v1/freight/candidates", dependencies=auth)
    def candidates(): return {"candidates": cache.candidates()}

    @app.put("/v1/freight/vehicles", dependencies=auth)
    def vehicle(change: VehicleChange): return service.save_vehicle(change)

    @app.post("/v1/freight/optimize", dependencies=auth)
    def optimize(request: PlanningRequest): return service.optimize(request)

    @app.get("/v1/freight/plans/{plan_id}", dependencies=auth)
    def plan(plan_id: str): return service.get_plan(plan_id)

    @app.post("/v1/freight/plans/{plan_id}/approve", dependencies=auth)
    def approve(plan_id: str, action: VersionAction): return service.approve(plan_id, action.expected_version, action.evidence)

    @app.get("/v1/freight/plans/{plan_id}/manifest", dependencies=auth)
    def manifest(plan_id: str): return service.manifest(plan_id)

    @app.get("/v1/freight/plans/{plan_id}/offline", dependencies=auth)
    def offline(plan_id: str): return service.offline_bundle(plan_id)

    @app.post("/v1/freight/bookings", dependencies=auth)
    def booking(request: BookingCreate): return service.create_booking(request.plan_id, request.shipment_id)

    @app.post("/v1/freight/bookings/{booking_id}/actions", dependencies=auth)
    def booking_action(booking_id: str, action: BookingAction): return service.booking_action(booking_id, action)

    @app.post("/v1/freight/pulse", dependencies=auth)
    def pulse(request: PulseRequest):
        from .pulse import decide
        return decide(service, request)

    @app.post("/v1/freight/vehicles/{vehicle_id}/events", dependencies=auth)
    def driver_event(vehicle_id: str, event: DriverEvent):
        return service.driver_event(vehicle_id, event)

    @app.post("/v1/freight/demo", dependencies=auth)
    def demo():
        from .demo import seed_demo
        return seed_demo(service)

    app.mount("/" if oauth else "/mcp", mcp.streamable_http_app())
    return app
