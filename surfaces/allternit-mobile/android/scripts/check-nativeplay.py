"""Check the store bundle manifest (bundletool dump manifest) against nativeapp."""
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

ANDROID = "{http://schemas.android.com/apk/res/android}"
SIM = {"SEND_SMS", "RECEIVE_SMS", "READ_PHONE_STATE", "READ_SMS", "READ_CALL_LOG", "WRITE_SMS"}
SERVICES = {"DeliveryBusinessSenderService", "DeliveryLocationService", "InterpretForegroundService"}


def inspect(path):
    root = ET.parse(path).getroot()
    if root.get("package") != "com.allternit.app":
        raise SystemExit(f"Unexpected app in {path}")
    permissions = {p.get(ANDROID + "name").split(".")[-1] for p in root if p.tag.startswith("uses-permission")}
    services = {s.get(ANDROID + "name").split(".")[-1] for s in root.findall("application/service")}
    return root, permissions, services


def verify(store, full):
    root, permissions, services = inspect(store)
    blocked = {p for p in permissions if p in SIM or p.startswith("FOREGROUND_SERVICE") or p == "ACCESS_BACKGROUND_LOCATION"}
    if blocked or SERVICES & services or root.findall("application/service[@" + ANDROID + "foregroundServiceType]"):
        raise SystemExit(f"Unexpected store capabilities: {blocked}, {SERVICES & services}")
    _, full_permissions, full_services = inspect(full)
    if not SERVICES <= full_services or not {"SEND_SMS", "RECEIVE_SMS", "FOREGROUND_SERVICE"} <= full_permissions:
        raise SystemExit("Full build lost delivery or interpretation services")
    if full_services - services != SERVICES or full_permissions - permissions - SIM - {p for p in full_permissions if p.startswith("FOREGROUND_SERVICE")}:
        raise SystemExit("Unexpected removal outside store exclusions")
    if not {"RECORD_AUDIO", "INTERNET"} <= permissions:
        raise SystemExit("In-app voice or network permission missing")
    print("Store permissions verified. Full build retains all three background services.")


if __name__ == "__main__":
    verify(Path(sys.argv[1]), Path(sys.argv[2]))
