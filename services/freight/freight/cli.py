import argparse
import json
from pathlib import Path

from .cache import Cache
from .contracts import SourcePolicy
from .importers import parse_import


def main():
    parser = argparse.ArgumentParser(description="Allternit Freight: local synthetic/manual imports")
    parser.add_argument("--db", type=Path, default=Path("data/freight.sqlite"))
    parser.add_argument("--policy", type=Path, required=True)
    commands = parser.add_subparsers(dest="command", required=True)
    imp = commands.add_parser("import")
    imp.add_argument("path", type=Path)
    imp.add_argument("--method", choices=["fixture", "manual_json", "manual_csv", "manual_email"], required=True)
    commands.add_parser("candidates")
    commands.add_parser("mcp", help="Run the STDIO MCP server, not an HTTP dev server")
    commands.add_parser("demo", help="Load explicitly synthetic fixtures and two vehicles")
    planning = commands.add_parser("optimize", help="Compute sandbox journeys from a PlanningRequest JSON file")
    planning.add_argument("path", type=Path)
    serving = commands.add_parser("serve", help="Run the local operator app and authenticated streamable MCP")
    serving.add_argument("--token-file", type=Path, required=True)
    serving.add_argument("--port", type=int, default=8768)
    serving.add_argument("--valhalla-url", default=None)
    serving.add_argument("--map-version", default=None)
    serving.add_argument("--dat-profile", type=Path, help="Dedicated private on-device DAT Chrome profile; never use a personal browser profile")
    serving.add_argument("--issuer-url", help="Explicit HTTPS origin of a carrier-controlled reverse proxy. Listener stays loopback; does not provision or publish anything.")
    args = parser.parse_args()
    policies = [SourcePolicy.model_validate(p) for p in json.loads(args.policy.read_text())]
    cache = Cache(args.db, policies)
    try:
        if args.command == "mcp":
            from .mcp_server import create_mcp
            cache.start_retention()
            create_mcp(cache).run(transport="stdio")
        elif args.command == "serve":
            import secrets
            import os
            import uvicorn
            from .api import create_app
            from .service import FreightService
            from .matrix import Valhalla
            if not args.token_file.exists():
                args.token_file.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
                descriptor = os.open(args.token_file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600)
                with os.fdopen(descriptor, "w") as file:
                    file.write(secrets.token_urlsafe(40))
            token = args.token_file.read_text().strip()
            if os.name != "nt" and args.token_file.stat().st_mode & 0o077:
                raise ValueError("token file must be private to its owner (mode 0600)")
            if args.valhalla_url and not args.map_version:
                raise ValueError("--map-version is required with Valhalla")
            road = Valhalla(args.valhalla_url, args.map_version) if args.valhalla_url else None
            from .dat import DatSession
            dat = DatSession(cache, args.dat_profile) if args.dat_profile else None
            app = create_app(cache, token, FreightService(cache, road, dat), issuer_url=args.issuer_url or f"http://127.0.0.1:{args.port}")
            print(f"Local operator app: http://127.0.0.1:{args.port}; private token file: {args.token_file}")
            uvicorn.run(app, host="127.0.0.1", port=args.port, access_log=False)
        elif args.command == "demo":
            from .service import FreightService
            from .demo import seed_demo
            print(json.dumps(seed_demo(FreightService(cache))))
        elif args.command == "optimize":
            from .service import FreightService
            from .contracts import PlanningRequest
            request = PlanningRequest.model_validate_json(args.path.read_text())
            print(json.dumps(FreightService(cache).optimize(request), indent=2))
        elif args.command == "import":
            print(json.dumps(cache.ingest(parse_import(args.path.read_bytes(), args.method))))
        else:
            print(json.dumps(cache.candidates(), indent=2))
    finally:
        cache.close()


if __name__ == "__main__":
    main()
