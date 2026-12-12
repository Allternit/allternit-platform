import type { Argv } from 'yargs'
import fs from 'node:fs/promises'
import { cmd } from './cmd'
import { projectsRun } from './trash'
import { createSpace, editSpace, listSpaces, selectSpace, showSpace, type Identity } from '@/cli/spaces/client'
const options = (y: Argv) => y.option('json', { type: 'boolean' })
const identityOptions = (y: Argv) => options(y).option('name', { type: 'string' }).option('color', { type: 'string' }).option('logo', { type: 'string', describe: 'PNG or JPEG file, at most 48 KiB; PNG dimensions at most 1024 px' }).option('remove-logo', { type: 'boolean' })
async function identity(args: any): Promise<Identity> {
  const value: Identity = {}
  if (args.name !== undefined) value.name = args.name
  if (args.color !== undefined) value.color = args.color
  if (args.logo && args.removeLogo) throw new Error('Choose --logo or --remove-logo.')
  if (args.removeLogo) value.logo = null
  if (args.logo) {
    const file = await fs.open(args.logo, 'r')
    try {
      const bytes = Buffer.alloc(49_153), { bytesRead } = await file.read(bytes, 0, bytes.length, 0)
      if (bytesRead > 49_000) throw new Error('Logo is too large. Resize it below 48 KiB.')
      const image = bytes.subarray(0, bytesRead)
      const mime = image.subarray(0, 8).equals(Buffer.from([137,80,78,71,13,10,26,10])) ? 'image/png' : image[0] === 255 && image[1] === 216 ? 'image/jpeg' : null
      if (!mime) throw new Error('Choose a PNG or JPEG logo.')
      value.logo = `data:${mime};base64,${image.toString('base64')}`
    } finally { await file.close() }
  }
  return value
}
export const SpacesCommand = cmd({
  command: 'spaces',
  describe: 'Beta workspaces: list, select, create and edit identity on your paired account',
  builder: (y: Argv) => y
    .command(cmd({ command: 'list', builder: options, handler: (a: any) => projectsRun(a, listSpaces) }))
    .command(cmd({ command: 'show [id]', builder: options, handler: (a: any) => projectsRun(a, () => showSpace(a.id)) }))
    .command(cmd({ command: 'use <id>', builder: options, handler: (a: any) => projectsRun(a, () => selectSpace(a.id)) }))
    .command(cmd({ command: 'create <name>', builder: identityOptions, handler: (a: any) => projectsRun(a, async () => createSpace(await identity(a))) }))
    .command(cmd({ command: 'edit <id>', builder: identityOptions, handler: (a: any) => projectsRun(a, async () => {
      const patch = await identity(a)
      if (!Object.keys(patch).length) throw new Error('Provide --name, --color, --logo or --remove-logo.')
      return editSpace(a.id, patch)
    }) }))
    .demandCommand(1),
  handler: () => {},
})
