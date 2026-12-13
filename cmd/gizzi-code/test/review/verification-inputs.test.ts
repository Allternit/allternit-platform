import { expect, test } from "bun:test"
import fs from "node:fs/promises"
import path from "node:path"
import { verificationInputs } from "../../src/runtime/review/verification-inputs"
import { tmpdir } from "../fixture/fixture"

test("same-sized untracked edits invalidate verification even when mtime is restored", async () => {
  await using tmp = await tmpdir({ git: true })
  const file = path.join(tmp.path, "input.txt")
  await fs.writeFile(file, "before")
  const stat = await fs.stat(file)
  const before = await verificationInputs(tmp.path)
  expect(before).toBeDefined()
  expect(await verificationInputs(tmp.path)).toBe(before)
  await fs.writeFile(file, "after!")
  await fs.utimes(file, stat.atime, stat.mtime)
  expect(await verificationInputs(tmp.path)).not.toBe(before)
})

test("unversioned workspaces do not reuse verification", async () => {
  await using tmp = await tmpdir()
  expect(await verificationInputs(tmp.path)).toBeUndefined()
})
