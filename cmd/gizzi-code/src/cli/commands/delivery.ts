import { cmd } from "@/cli/commands/cmd"
import { bootstrap } from "@/cli/bootstrap"
import { DeliveryError, deliveryService, loginDelivery, selectDeliveryWorkspace } from "@/cli/work/delivery"

export const DeliveryCommand = cmd({
  command: "delivery <action> [order]",
  describe: "Read a service summary or open signed-in Delivery",
  builder: yargs => yargs
    .positional("action", { type: "string", choices: ["service_summary", "summary", "links", "app", "login"], demandOption: true })
    .positional("order", { type: "string", describe: "Delivery order ID (dlo_…)" })
    .option("workspace", { type: "string", describe: "Delivery workspace ID (dlw_…)" }),
  async handler({ action, order, workspace }) {
    try {
      if (workspace) selectDeliveryWorkspace(workspace)
      const interactive = !!process.stdin.isTTY && !!process.stdout.isTTY
      if (action === "login" && !interactive) throw new DeliveryError("Sign in from an interactive terminal.")
      const run = () => action === "login" ? loginDelivery() : deliveryService(action, order, interactive)
      console.log(await (action === "links" || action === "app" ? run() : bootstrap(process.cwd(), run)))
    } catch (error) {
      console.error(error instanceof DeliveryError ? error.message : "Couldn't connect to Delivery. Run gizzi delivery login.")
      process.exitCode = 1
    }
  },
})
