import { cmd } from "@/cli/commands/cmd"
import { bootstrap } from "@/cli/bootstrap"
import { Config } from "@/runtime/context/config/config"
import { guidancePolicyFingerprint, guidanceEnvironmentIdentity } from "@/runtime/session/guidance-evidence"
import { executionLimits, HARNESS_POLICY_REVISION } from "@/runtime/session/execution-policy"

export const GuidancePolicyCommand = cmd({
  command: "guidance-policy",
  describe: "show the guidance evaluation identity without exposing configuration secrets",
  builder: yargs => yargs.option("environment", { type: "string", default: "local", describe: "Actual session execution environment id" }),
  handler: async args => bootstrap(process.cwd(), async () => {
    const config = await Config.get()
    process.stdout.write(JSON.stringify({ harnessRevision: HARNESS_POLICY_REVISION,
      policyFingerprint: guidancePolicyFingerprint(config),
      environmentID: guidanceEnvironmentIdentity(args.environment, config.guidance?.environmentID),
      executionLimits: executionLimits("primary"),
    }, null, 2) + "\n")
  }),
})
