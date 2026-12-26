import { CLOUD_URLS } from '@/shared/constants/cloudUrls';
import { randomUUID } from 'node:crypto';
import type { Argv } from 'yargs';
import { cmd } from '@/cli/commands/cmd';
import { cloud, fail } from '@/cli/apps/client';

type Destination = { id: string; slug: string; name: string; version: number };
export const SaveCommand = cmd({
  command: 'save <url>',
  describe: 'Send a link to a private account app for review',
  builder: (y: Argv) =>
    y
      .positional('url', { type: 'string', demandOption: true })
      .option('app', { type: 'string', describe: 'Recipient app slug' })
      .option('note', { type: 'string', describe: 'What should the agent check?' })
      .option('text', { type: 'string', describe: 'Source text to include with the link' })
      .option('request', { type: 'string', describe: 'Reuse the request UUID after a network interruption' }),
  handler: async (args: { url: string; app?: string; note?: string; text?: string; request?: string }) => {
    const request = args.request ?? randomUUID();
    try {
      const url = new URL(args.url);
      if (!['http:', 'https:'].includes(url.protocol) || url.username || url.password)
        throw Error('Choose a web link without credentials.');
      const { apps } = await cloud<{ apps: Destination[] }>('GET', '/api/v2/app-captures');
      const app = args.app ? apps.find((a) => a.slug === args.app) : apps.length === 1 ? apps[0] : undefined;
      if (!app)
        throw Error(
          apps.length
            ? 'Choose --app from ' + apps.map((a) => a.slug).join(', ')
            : 'No private capture destination is enabled.',
        );
      await cloud('POST', '/api/v2/artifact-runtime/' + encodeURIComponent(app.id) + '/capture', {
        request,
        version: app.version,
        url: url.href,
        text: args.text ?? '',
        note: args.note ?? '',
      });
      process.stdout.write(
        'Waiting for review in ' + app.name + ' · ' + CLOUD_URLS.ai + '/app/' + app.slug + '\n',
      );
    } catch (e) {
      if (!args.request) process.stderr.write('Retry ID: ' + request + '\n');
      fail(e);
    }
  },
});
