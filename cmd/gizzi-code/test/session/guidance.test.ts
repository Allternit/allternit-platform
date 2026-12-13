import { describe, expect, test } from "bun:test"
import { HARNESS_POLICY_REVISION } from "../../src/runtime/session/execution-policy"
import { guidancePolicyFingerprint, guidanceEnvironmentIdentity } from "../../src/runtime/session/guidance-evidence"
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

  test("Auto rejects legacy, expired and mismatched policy evidence", () => {
    expect(guidanceEnvironmentIdentity("local", "mac-v1")).not.toBe(guidanceEnvironmentIdentity("vm-1", "mac-v1"))
    const policyFingerprint = guidancePolicyFingerprint({ goal: { review: false } })
    const context = { providerID: "p", modelID: "m", task: "edit-v1", environment: "mac-v1", policyFingerprint }
    const evidence = { version: 2 as const, id: "reviewed-v2", ...context, profile: "lean" as const,
      harnessRevision: HARNESS_POLICY_REVISION, artifact: "local-reviewed-report.json",
      evaluatedAt: "2026-12-01T00:00:00Z", expiresAt: "2027-01-01T00:00:00Z",
      accepted: true as const, permissionsPassed: true as const, accountingComplete: true as const }
    const now = Date.parse("2026-12-09T00:00:00Z")
    expect(Guidance.resolveAuto([evidence], context, now)?.id).toBe("reviewed-v2")
    expect(Guidance.resolveAuto([{ ...evidence, version: 1 }], context, now)).toBeUndefined()
    expect(Guidance.resolveAuto([evidence], { ...context, policyFingerprint: "0".repeat(64) }, now)).toBeUndefined()
    expect(Guidance.resolveAuto([evidence], { ...context, task: "unspecified" }, now)).toBeUndefined()
    expect(Guidance.resolveAuto([evidence], { ...context, environment: "local" }, now)).toBeUndefined()
    expect(Guidance.resolveAuto([evidence], context, Date.parse("2027-01-02T00:00:00Z"))).toBeUndefined()
    expect(guidancePolicyFingerprint({ goal: { review: true } })).not.toBe(policyFingerprint)
    expect(Guidance.initial("auto")).toMatchObject({ effective: "full", reason: "no_evaluation_evidence" })
  })
})
