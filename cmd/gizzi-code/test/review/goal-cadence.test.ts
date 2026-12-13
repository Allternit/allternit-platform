import { expect, test } from "bun:test"
import { GoalRoundChecks } from "../../src/runtime/review/goal-checks"

test("unchanged input reuses checks without escalating a repeated failure", async () => {
  const sessionID = "ses_goal_changes"
  let calls = 0, identity = "before"
  const deps = {
    policyIdentity: async () => "test-policy",
    goalConfig: async () => ({ checks: ["configured-check"], review: false }),
    inputs: async () => identity, trainOwnsChecks: async () => false,
    runCheck: async (command: string) => { calls++; return { command, ok: false, output: "real failure" } },
    escalationModel: async () => ({ providerID: "p", modelID: "larger" }),
  }
  try {
    await GoalRoundChecks.run({ sessionID, cwd: "/unused" }, deps)
    expect(await GoalRoundChecks.run({ sessionID, cwd: "/unused" }, deps)).toMatchObject({ reused: true, escalate: undefined })
    expect(calls).toBe(1)
    identity = "after"
    await GoalRoundChecks.run({ sessionID, cwd: "/unused" }, deps)
    expect(calls).toBe(2)
  } finally { GoalRoundChecks.reset(sessionID) }
})
test("train-owned checks are deferred, never spawned by a goal continuation", async () => {
  const sessionID = "ses_train_checks"
  try {
    const result = await GoalRoundChecks.run({ sessionID, cwd: "/unused" }, {
      policyIdentity: async () => "test-policy",
      goalConfig: async () => ({ checks: ["cargo check"], review: false }),
      trainOwnsChecks: async () => true, inputs: async () => "same",
      runCheck: async () => { throw new Error("must not launch") },
    })
    expect(result.checks).toEqual([])
    expect(result.deferredChecks).toEqual(["cargo check"])
  } finally { GoalRoundChecks.reset(sessionID) }
})
test("without explicitly configured checks no package script is inferred", async () => {
  const sessionID = "ses_no_inferred_checks"
  try {
    const result = await GoalRoundChecks.run({ sessionID, cwd: "/unused" }, {
      policyIdentity: async () => "test-policy",
      goalConfig: async () => ({ review: false }), inputs: async () => undefined,
      trainOwnsChecks: async () => false,
      runCheck: async () => { throw new Error("must not infer commands") },
    })
    expect(result.checks).toEqual([])
  } finally { GoalRoundChecks.reset(sessionID) }
})
