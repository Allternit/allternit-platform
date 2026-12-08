/** Credential-free request binding. Main validates it against its own auth state. */
export interface HostDeleteBinding {
  owner: string | null;
  session: string | null;
  org: string | null;
  runtime: string | null;
  target: string;
  hostEpoch: number;
  hostRuntime: string;
}
