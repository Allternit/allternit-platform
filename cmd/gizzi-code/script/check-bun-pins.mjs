// No dependency installation required. Run after setup-bun in the checkout.
import { execFileSync } from "node:child_process"
import { readFileSync } from "node:fs"

const read = path => readFileSync(new URL(path, import.meta.url), "utf8")
const version = read("../.bun-version").trim()
if (!/^\d+\.\d+\.\d+$/.test(version)) throw Error("Expected an exact stable Bun version")

function check(label, actual, wanted = version) {
  if (actual !== wanted) throw Error(`${label}: expected ${wanted}, found ${actual}`)
}
check("Bun on PATH", execFileSync("bun", ["--version"], { encoding: "utf8" }).trim())
check("packageManager", JSON.parse(read("../package.json")).packageManager, "bun@" + version)
for (const image of ["server", "worker"]) {
  const file = "../../../deploy/selfhost/Dockerfile." + image
  check(file, read(file).match(/^ARG BUN_VERSION=(\S+)\s*$/m)?.[1])
}
console.log("Gizzi compiler", execFileSync("bun", ["--revision"], { encoding: "utf8" }).trim())
