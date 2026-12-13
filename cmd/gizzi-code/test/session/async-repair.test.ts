import { expect, test } from "bun:test"
import type { Provider } from "../../src/runtime/providers/provider"
import { AsyncRepair } from "../../src/runtime/session/async/repair"
import { Storage } from "../../src/runtime/session/storage/storage"

const model = { providerID: "fixture", api: { id: "fixture-model", url: "https://example.invalid" } } as Provider.Model
const auth = (token: string): Provider.AuthPlan => ({
  providerID: model.providerID, modelID: model.api.id, baseURL: model.api.url,
  token, authType: "bearer", extraHeaders: {}, source: "profile",
})

test("classifies async validation errors but leaves authorization and unrelated requests alone", () => {
  const examples: Record<AsyncRepair.Reason, string[]> = {
    wait_definition: ["a request with a running or late result needs an entry for the wait tool",
      "must leave the wait tool available after its last message", "Tool names must be unique"],
    unsupported: ["does not support async tools", "uses async tools, which that model does not support"],
    hipaa: ["not available for HIPAA-configured organizations"],
    advisor: ["cannot be used as an advisor in a request that uses async tools"],
    compaction: ["`compaction` cannot be used with a running or late `tool_result`"],
    tool_kind: ["only when the call's tool is a custom tool that the request defines",
      "a `tool_result` for a call made by a program"],
    reference: ["a `tool_result` that holds a `tool_reference` block", "tool_reference cannot be mixed with other content"],
    status: ["`status` and `is_error` cannot be sent together", "Input should be 'running', 'completed' or 'failed'"],
    error_content: ["content cannot be empty if `is_error` is true", "all content must be type `text` if `is_error` is true"],
    pairing: ["`tool_use` ids were found without `tool_result` blocks immediately after",
      "unexpected `tool_use_id` found in `tool_result` blocks"],
    duplicate: ["each tool_use must have a single result", "was sent after the call ended"],
    ordering: ["`tool_result` blocks must come before other content"],
  }
  for (const [reason, messages] of Object.entries(examples) as [AsyncRepair.Reason, string[]][]) {
    for (const message of messages) {
      expect(AsyncRepair.classify(400, message)).toBe(reason)
      expect(AsyncRepair.classify(403, message)).toBeUndefined()
    }
  }
  expect(AsyncRepair.classify(400, "invalid payment method")).toBeUndefined()
})

test("history failures stay local and identity changes do not inherit route decisions", async () => {
  const plan = auth(crypto.randomUUID())
  await AsyncRepair.reject("a", model, plan, "pairing")
  expect(AsyncRepair.emulated("a", model, plan)).toBe(true)
  expect(AsyncRepair.emulated("b", model, plan)).toBe(false)
  expect(AsyncRepair.emulated("a", model, auth("different"))).toBe(false)
  expect(AsyncRepair.route(model)).toBeUndefined()
})

test("a matching identity restores a durable rejection, excluding raw credentials", async () => {
  const plan = auth(crypto.randomUUID())
  const key = AsyncRepair.route(model, plan)!
  expect(key).toMatch(/^[a-f0-9]{64}$/)
  const path = ["async-routes", key]
  try {
    await Storage.write(path, { until: Date.now() + 60000 })
    await AsyncRepair.restore(model, plan)
    expect(AsyncRepair.emulated("new", model, plan)).toBe(true)
    expect(AsyncRepair.emulated("new", model, auth("other"))).toBe(false)
    await AsyncRepair.reject("new", model, plan, "unsupported")
    expect(Object.keys(await Storage.read<object>(path))).toEqual(["until"])
  } finally {
    await Storage.remove(path)
  }
})
