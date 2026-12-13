import fs from 'node:fs/promises'
import path from 'node:path'
import { createHash, randomUUID } from 'node:crypto'
import { Global } from '@/runtime/context/global'
import { gateway } from '@/cli/work/api'

export type Space = { id: string; name: string; kind: 'private' | 'team'; role: string; color: string; identity_version?: number; logo?: string | null; members: { user_id: string }[] }
export type Identity = { name?: string; color?: string; logo?: string | null }
const selectionFile = (user: string) => path.join(Global.Path.state, 'spaces', createHash('sha256').update(user).digest('hex') + '.json')
async function remembered(user: string): Promise<string> {
  try { const data = JSON.parse(await fs.readFile(selectionFile(user), 'utf8')); return typeof data.id === 'string' ? data.id : 'private' }
  catch (e) { if ((e as NodeJS.ErrnoException).code === 'ENOENT' || e instanceof SyntaxError) return 'private'; throw e }
}
async function persist(user: string, id: string) {
  const file = selectionFile(user), temporary = file + '.' + randomUUID()
  await fs.mkdir(path.dirname(file), { recursive: true, mode: 0o700 })
  try { await fs.writeFile(temporary, JSON.stringify({ id }) + '\n', { mode: 0o600 }); await fs.rename(temporary, file) }
  finally { await fs.rm(temporary, { force: true }) }
}
export async function listSpaces(): Promise<{ spaces: Space[]; selected: string }> {
  const data = await gateway<{ spaces: Space[] }>('/api/v1/spaces')
  const user = data.spaces.find(s => s.kind === 'private')?.members[0]?.user_id
  if (!user) throw new Error('Workspace service returned no account identity. Update your paired runtime and retry.')
  const old = await remembered(user)
  const selected = data.spaces.some(s => s.id === old) ? old : 'private'
  if (old !== selected) await persist(user, selected)
  return { ...data, selected }
}
export async function selectSpace(id: string) {
  const data = await listSpaces()
  const space = data.spaces.find(s => s.id === id)
  if (!space) throw new Error('Workspace is unavailable or you are no longer a member.')
  const user = data.spaces.find(s => s.kind === 'private')!.members[0].user_id
  await persist(user, id)
  return { selected: id, name: space.name, scope: 'Projects and artifacts; current sessions and personal tools stay account-wide.' }
}
async function requireIdentity() {
  const data = await listSpaces()
  if (data.spaces.find(s => s.kind === 'private')?.identity_version !== 1) throw new Error('Update the workspace service before saving names and logos.')
}
export async function createSpace(identity: Identity) {
  await requireIdentity()
  return gateway<Space>('/api/v1/spaces', { method: 'POST', body: JSON.stringify(identity) })
}
export async function editSpace(id: string, identity: Identity) {
  await requireIdentity()
  return gateway<Space>(`/api/v1/spaces/${encodeURIComponent(id)}`, { method: 'PATCH', body: JSON.stringify(identity) })
}

export type SpaceItem = { id: string; type: string; title: string; description?: string }
export const workspaceItems = (id: string) => gateway<{ items: SpaceItem[] }>(`/api/v1/spaces/${encodeURIComponent(id)}/items`)
export async function showSpace(id?: string) {
  const data = await listSpaces()
  const space = data.spaces.find(s => s.id === (id ?? data.selected))
  if (!space) throw new Error('Workspace is unavailable or you are no longer a member.')
  return { space, ...(await workspaceItems(space.id)) }
}
export async function workspaceView() {
  const data = await listSpaces()
  return { ...data, ...(await workspaceItems(data.selected)) }
}
