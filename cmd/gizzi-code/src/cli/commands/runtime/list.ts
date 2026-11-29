import { RuntimeService } from '../../../runtime/runtime-service';
import { connectedPlansOf, currentChoices, buildChoiceRows, detectCliStates, detectCloudSignedIn, KIND_TAG } from '../../ui/ink-app/components/runtime-rows';

/**
 * Ready choices (Cloud, connected plans, signed-in CLIs) by default; `--all`
 * adds "Set up more" with the action for each, then the registered runtimes.
 */
async function printChoices(all: boolean): Promise<void> {
  const choices = currentChoices();
  let sections: Parameters<typeof connectedPlansOf>[0] = [];
  try {
    const { refreshModelListSections } = await import('../../ui/ink-app/utils/model/modelOptions');
    sections = await refreshModelListSections();
  } catch {
    // No model list: plans read as not connected.
  }
  const state = { cloudSignedIn: await detectCloudSignedIn(), connectedPlans: connectedPlansOf(sections), cli: await detectCliStates(choices) };
  const rows = buildChoiceRows(choices, state, { showMore: all });
  const bold = '\x1b[1m';
  const dim = '\x1b[90m';
  const reset = '\x1b[0m';
  process.stdout.write('\n');
  for (const row of rows) {
    if (row.kind === 'header') process.stdout.write(`${bold}${row.title}${reset}\n`);
    else if (row.kind === 'choice') {
      const action = row.status.ready ? '' : `  ${dim}${row.status.action === 'Check' ? "Can't check" : row.status.action}${reset}`;
      process.stdout.write(`  ${row.choice.name.padEnd(20)} [${KIND_TAG[row.choice.kind]}]${action}\n`);
    } else process.stdout.write(`${dim}${row.count} more to set up. Show them with --all.${reset}\n`);
  }
  process.stdout.write('\n');
}

export async function runtimeListCommand(opts: { all?: boolean } = {}): Promise<void> {
  await printChoices(opts.all === true);
  if (!opts.all) return;
  const runtimes = await RuntimeService.list();

  if (runtimes.length === 0) {
    process.stdout.write('No runtimes registered.\n');
    process.stdout.write('Run `gizzi agents harness register` to discover local agent CLIs.\n');
    return;
  }

  process.stdout.write(`\nRegistered runtimes (${runtimes.length}):\n\n`);

  for (const rt of runtimes) {
    const statusIcon = rt.status === 'online' ? '●' : rt.status === 'busy' ? '◎' : '○';
    const statusColor = rt.status === 'online' ? '\x1b[32m' : rt.status === 'busy' ? '\x1b[33m' : '\x1b[90m';
    const reset = '\x1b[0m';

    process.stdout.write(
      `  ${statusColor}${statusIcon}${reset} ${rt.name.padEnd(20)} ${rt.host.padEnd(20)} ` +
      `${rt.agentClis.length} CLI${rt.agentClis.length !== 1 ? 's' : ''}\n`
    );

    for (const cli of rt.agentClis) {
      process.stdout.write(`      ${'\x1b[36m'}✓${reset} ${cli.name.padEnd(16)} ${cli.version}\n`);
    }
    process.stdout.write('\n');
  }
}
