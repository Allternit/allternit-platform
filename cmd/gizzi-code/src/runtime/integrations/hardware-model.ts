/**
 * What this computer is, for the picture other devices show of it: the Mac's
 * model code ("Mac16,11"), or the PC's maker, model and case type
 * ("LENOVO ThinkPad X1 laptop"). Never a serial number. Undefined when unknown.
 * Same as surfaces/allternit-desktop/src/main/hardware-model.ts: Desktop bundles no gizzi source.
 */
import { execFile } from 'node:child_process';
import { readFile } from 'node:fs/promises';
import { promisify } from 'node:util';

const run = promisify(execFile);

/** SMBIOS chassis types, in the words the clients match. */
export function chassisWord(type: number): string {
  if ([8, 9, 10, 14, 30, 31, 32].includes(type)) return 'laptop';
  if (type === 35) return 'mini pc';
  if ([3, 4, 5, 6, 7, 13, 15, 16].includes(type)) return 'desktop';
  return '';
}

async function read(): Promise<string> {
  if (process.platform === 'darwin') {
    return (await run('/usr/sbin/sysctl', ['-n', 'hw.model'], { timeout: 3000 })).stdout;
  }
  if (process.platform === 'win32') {
    const script = '$c=Get-CimInstance Win32_ComputerSystem;$e=Get-CimInstance Win32_SystemEnclosure|Select-Object -First 1;'
      + '"$($c.Manufacturer)`n$($c.Model)`n$($e.ChassisTypes[0])"';
    const { stdout } = await run('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], { timeout: 15_000, windowsHide: true });
    const [maker = '', model = '', chassis = ''] = stdout.split(/\r?\n/);
    return `${maker} ${model} ${chassisWord(Number(chassis))}`;
  }
  const dmi = (name: string) => readFile(`/sys/class/dmi/id/${name}`, 'utf8').catch(() => '');
  const [maker, model, chassis] = await Promise.all([dmi('sys_vendor'), dmi('product_name'), dmi('chassis_type')]);
  return `${maker} ${model} ${chassisWord(Number(chassis))}`;
}

let known: Promise<string | undefined> | null = null;

export function hardwareModel(): Promise<string | undefined> {
  // eslint-disable-next-line no-control-regex
  known ??= read().then((text) => text.replace(/[\u0000-\u001f\u007f\s]+/g, ' ').trim().slice(0, 80) || undefined).catch(() => undefined);
  return known;
}
