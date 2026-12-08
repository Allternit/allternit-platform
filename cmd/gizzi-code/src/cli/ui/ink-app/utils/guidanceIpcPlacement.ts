import { getIsRemoteMode, getDirectConnectServerUrl } from '../bootstrap/state'
import { SandboxManager } from './sandbox/sandbox-adapter'

/** Diagnostic only; a command still uses its actual authorized sandbox decision. */
export function inkIpcUnsupportedReason(includeDefaultSandbox = true): string | undefined {
  if (process.platform === 'win32') return 'windows'
  if (getIsRemoteMode() || getDirectConnectServerUrl() || process.env.GIZZI_CODE_SHELL_PREFIX) return 'remote_or_wrapped_shell'
  if (['true', '1', 'yes', 'on'].includes((process.env.GIZZI_VM_SESSIONS ?? '').toLowerCase()) || process.env.GIZZI_VM_API_URL) return 'vm_placement'
  if (includeDefaultSandbox && SandboxManager.isSandboxingEnabled()) return 'default_sandbox_requires_exact_command_socket_isolation'
  return undefined
}
