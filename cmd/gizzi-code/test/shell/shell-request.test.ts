import { describe, expect, test } from "bun:test"
import { desktopShellCommand } from "../../src/runtime/server/routes/shell"

// Step 157: POST /v1/shell/request accepts only open <view> and focus <window>.
describe("desktop-only shell request", () => {
  test("open builds a ShellCommandV1 from the view id alone", () => {
    const r = desktopShellCommand({ action: "open", view_id: "chat", params: { rm: "-rf" }, task: { prompt: "x" } }, "os-1")
    expect(r).toEqual({
      ok: true,
      command: { schema_id: "allternit.os.ShellCommandV1", schema_version: "1.0.0", command_id: "os-1", action: "open", view_id: "chat" },
    })
  })

  test("focus needs an instance id", () => {
    expect(desktopShellCommand({ action: "focus" }, "c")).toEqual({ ok: false, error: "bad_request" })
    const r = desktopShellCommand({ action: "focus", instance_id: "win-1" }, "c")
    expect(r.ok && r.command.instance_id).toBe("win-1")
  })

  test("every other action is refused", () => {
    for (const action of ["close", "arrange", "start_run", "stop_run", "install_app", "fork_app", "get_state", "exec"]) {
      expect(desktopShellCommand({ action, view_id: "chat", instance_id: "w", run_id: "r" }, "c")).toEqual({ ok: false, error: "bad_request" })
    }
  })

  test("protected screens and odd ids are refused", () => {
    for (const v of ["approval", "login:x", "evidence", "emergency-stop", "protected/z"]) {
      expect(desktopShellCommand({ action: "open", view_id: v }, "c")).toEqual({ ok: false, error: "forbidden" })
    }
    for (const v of ["", "../etc", "a b", "x".repeat(65)]) {
      expect(desktopShellCommand({ action: "open", view_id: v }, "c")).toEqual({ ok: false, error: "bad_request" })
    }
  })
})
