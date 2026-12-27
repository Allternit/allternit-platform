import { describe, expect, test } from "bun:test"
import { Guidance } from "../../src/runtime/session/guidance"
import { Session } from "../../src/runtime/session"
import { SessionStatus } from "../../src/runtime/session/status"
import { Storage } from "../../src/runtime/session/storage/storage"
import { Instance } from "../../src/runtime/context/project/instance"
import { tmpdir } from "../fixture/fixture"

async function fixture(body: () => Promise<void>) {
  await using tmp = await tmpdir({ git: true })
  await Instance.provide({ directory: tmp.path, fn: body })
}

describe("Guidance durable execution profile", () => {
  test("stale concurrent writes conflict rather than overwrite selection", () => fixture(async () => {
    const session = await Session.create({})
    const results = await Promise.allSettled([
      Guidance.patch(session.id, { mode: "lean", expectedRevision: 0 }),
      Guidance.patch(session.id, { mode: "auto", expectedRevision: 0 }),
    ])
    expect(results.filter((r) => r.status === "fulfilled")).toHaveLength(1)
    const failure = results.find((r) => r.status === "rejected") as PromiseRejectedResult
    expect(failure.reason).toBeInstanceOf(Guidance.Conflict)
    expect((await Guidance.get(session.id)).revision).toBe(1)
    await Session.remove(session.id)
  }))

  test("busy selection waits and never rewrites the executed prefix after idle", () => fixture(async () => {
    const session = await Session.create({ guidance: "full" })
    await Guidance.begin(session.id)
    SessionStatus.set(session.id, { type: "busy" })
    const pending = await Guidance.patch(session.id, { mode: "lean" })
    expect(pending).toMatchObject({ requested: "lean", effective: "full", status: "pending", reason: "turn_in_progress" })
    SessionStatus.set(session.id, { type: "idle" })
    const idle = await Guidance.get(session.id)
    expect(idle).toMatchObject({ effective: "full", status: "pending", context: "retained", nextAction: "new_session", reason: "new_session_required" })
    expect((await Guidance.begin(session.id)).effective).toBe("full")
    const saved = await Storage.read<{ state: Guidance.State }>(["session_guidance", session.id])
    expect(saved.state).toEqual(await Guidance.get(session.id))
    await Session.remove(session.id)
  }))

  test("Lean stays pinned across clear, fork and durable reload; removal cleans selection", () => fixture(async () => {
    const session = await Session.create({ guidance: "lean" })
    expect(await Guidance.begin(session.id)).toMatchObject({ effective: "lean", context: "fresh" })
    await Session.clear(session.id)
    await Guidance.patch(session.id, { mode: "full" })
    expect(await Guidance.begin(session.id)).toMatchObject({ effective: "lean", status: "pending", pending: "full" })
    const fork = await Session.fork({ sessionID: session.id })
    expect(await Guidance.get(fork.id)).toMatchObject({ effective: "lean", requested: "full", context: "retained", status: "pending" })
    await Session.remove(fork.id)
    await expect(Storage.read(["session_guidance", fork.id])).rejects.toBeInstanceOf(Storage.NotFoundError)
    await Session.remove(session.id)
  }))

  test("external context reports actual harness and cannot claim active native Lean", () => fixture(async () => {
    const session = await Session.create({ guidance: "lean" })
    await Guidance.reportExternal(session.id, "subscription-fabric")
    expect(await Guidance.get(session.id)).toMatchObject({ status: "unsupported", context: "external", actualHarness: "subscription-fabric", nextAction: "native_session" })
    await Guidance.reportNative(session.id)
    expect(await Guidance.get(session.id)).toMatchObject({ status: "pending", effective: "full", pending: "lean", nextAction: "new_session" })
    expect((await Guidance.get(session.id)).actualHarness).toBeUndefined()
    await Session.remove(session.id)
  }))

  test("a Lean parent's child runs Lean only with evidence for its own model", async () => {
    await using tmp = await tmpdir({ git: true, config: { guidance: { autoEvidence: [
      { version: 1, id: "reviewed-v1", providerID: "p", modelID: "proven", task: "unspecified", environment: "local", profile: "lean" },
    ] } } as any })
    await Instance.provide({ directory: tmp.path, fn: async () => {
      const on = (modelID: string) => ({ providerID: "p", modelID, task: "unspecified", environment: "local" })
      const parent = await Session.create({ guidance: "lean" })
      const proven = await Session.create({ parentID: parent.id })
      const small = await Session.create({ parentID: parent.id })
      expect(await Guidance.begin(proven.id, on("proven"))).toMatchObject({ requested: "auto", effective: "lean", evaluationID: "reviewed-v1" })
      expect(await Guidance.begin(small.id, on("small"))).toMatchObject({ requested: "auto", effective: "full", reason: "no_evaluation_evidence" })
      const full = await Session.create({ guidance: "full" })
      expect(await Guidance.get((await Session.create({ parentID: full.id })).id)).toMatchObject({ requested: "full", effective: "full" })
      await Session.remove(parent.id)
      await Session.remove(full.id)
    } })
  })

  test("Auto evidence requires exact version/model/task/environment without name inference", () => {
    const evidence = [{ version: 1 as const, id: "reviewed-v1", providerID: "p", modelID: "m", task: "edit", environment: "local", profile: "lean" as const }]
    expect(Guidance.resolveAuto(evidence, { providerID: "p", modelID: "m", task: "edit", environment: "local" })?.id).toBe("reviewed-v1")
    expect(Guidance.resolveAuto(evidence, { providerID: "p", modelID: "m", task: "edit", environment: "vm" })).toBeUndefined()
    expect(Guidance.resolveAuto(evidence, { providerID: "p", modelID: "m-lean", task: "edit", environment: "local" })).toBeUndefined()
    expect(Guidance.initial("auto")).toMatchObject({ effective: "full", reason: "no_evaluation_evidence" })
  })
})
