import { expect, test } from "bun:test"
import { capState, deviceHolds, describeDeviceHold, formatDeviceList } from "../../src/cli/commands/device"

test("capState: off, on, needs setup", () => {
  expect(capState(undefined)).toBe("off")
  expect(capState({ enabled: true, available: true, availability: "available" })).toBe("on")
  expect(capState({ enabled: false, available: true })).toBe("off")
  expect(capState({ enabled: true, available: false, availability: "needs_setup" })).toBe("needs setup")
})

test("formatDeviceList lists a Mac with its switches", () => {
  const text = formatDeviceList([
    {
      serial: "mac:1",
      platform: "macos",
      name: "Studio",
      online: true,
      capabilities: { calendar: { enabled: true, available: true }, contacts: { enabled: false } },
    },
  ])
  expect(text.split("\n")[0]).toContain("CAPABILITIES")
  expect(text).toContain("Studio")
  expect(text).toContain("calendar on, contacts off")
  expect(formatDeviceList([])).toContain("No devices yet")
})

test("deviceHolds keeps only device_write items that carry a payload hash", () => {
  const holds = deviceHolds([
    {
      id: "a1",
      subkind: "device_write",
      payloadHash: "h1",
      detail: { deviceWrite: { method: "device.calendar.create", params: { title: "Dentist" }, serial: "mac:1", deviceName: "Studio" } },
    },
    { id: "a2", subkind: "device_write", detail: { deviceWrite: { method: "device.calendar.create" } } },
    { id: "a3", subkind: "peer_message", payloadHash: "h3", detail: {} },
  ])
  expect(holds.map((h) => h.id)).toEqual(["a1"])
  expect(holds[0].title).toBe("Create calendar event")
  expect(describeDeviceHold(holds[0])).toEqual(["An agent wants to: Create calendar event (on Studio)", "  title: Dentist"])
})
