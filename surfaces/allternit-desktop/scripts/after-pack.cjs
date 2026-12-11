'use strict';
/** electron-builder afterPack: runs the native embeds in order (File Provider, then the Mac host). */
const embedFileProvider = require('./embed-file-provider.cjs');
const embedMacHost = require('./embed-mac-host.cjs');

exports.default = async function afterPack(context) {
  await embedFileProvider.default(context);
  await embedMacHost.default(context);
};
