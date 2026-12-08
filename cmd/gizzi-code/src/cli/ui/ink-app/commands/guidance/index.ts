import type { Command } from "../../commands"
export default {
  type: "local", name: "guidance", description: "Read or change interactive Guidance",
  argumentHint: "[full|lean|auto|status]", supportsNonInteractive: true,
  load: () => import("./guidance.js"),
} satisfies Command
