'use strict';
/** electron-builder afterPack: macOS display name, then the native embeds in order (File Provider, then the Mac host). All run before signing. */
const embedFileProvider = require('./embed-file-provider.cjs');
const embedMacHost = require('./embed-mac-host.cjs');
const macDisplayName = require('./mac-display-name.cjs');

exports.default = async function afterPack(context) {
  await macDisplayName.default(context);
  await embedFileProvider.default(context);
  await embedMacHost.default(context);
};
