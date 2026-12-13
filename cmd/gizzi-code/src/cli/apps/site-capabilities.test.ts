import { expect, test } from "bun:test"
import { cloudOrigin } from "@/runtime/providers/discovery/allternit-cloud"
import { showCapabilities, siteCapabilities } from "./site-capabilities"

const entry = {
  id: "new-id", title: "New capability", description: "From the API", requires: ["forms"],
  operations: [], example: "  await window.Allternit.submit(formKey, answers)\n",
}

test("public discovery uses the cloud without credentials and preserves the exact example", async () => {
  const rows = await siteCapabilities(async (url, init) => {
    expect(url).toBe(cloudOrigin() + "/api/v2/public/site-capabilities")
    expect(init.credentials).toBe("omit")
    expect(new Headers(init.headers).has("authorization")).toBe(false)
    return Response.json({ capabilities: [entry], grants: ["ignored"] })
  })
  expect(JSON.parse(await showCapabilities(rows, entry.id, false, true))).toEqual({ capabilities: [entry] })
  const detail = await showCapabilities(rows, entry.id, false, false, "/app capabilities")
  expect(detail).toContain("Requires: forms")
  expect(detail).toContain("Service operations: none")
  expect(detail).toContain(entry.example)
  expect(detail).toContain("/app capabilities new-id --copy")
  await expect(showCapabilities(rows, "absent", true)).rejects.toThrow("Unknown capability")
})

test("bad responses never appear as an empty or grantable catalog", async () => {
  for (const capabilities of [[entry, entry], [{ ...entry, requires: null }], [{ ...entry, example: "\x1b[2J" }]]) {
    await expect(siteCapabilities(async () => Response.json({ capabilities }))).rejects.toThrow()
  }
  await expect(siteCapabilities(async () => new Response(null, { status: 503 }))).rejects.toThrow("503")
  expect(await showCapabilities([])).toContain("No public site capabilities")
})
