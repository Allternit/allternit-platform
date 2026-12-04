#!/usr/bin/env node
/**
 * `computers-mcp` bin entry — stdio MCP server for the Allternit Computers API.
 *
 *   computers-mcp          lifecycle + (with a project key) toolset tools
 *   computers-mcp driver   first-party driver mode: structured members of this device
 *
 * Env:
 *   ALLTERNIT_API_URL  base URL of allternit-api (default http://127.0.0.1:8013)
 *   ALLTERNIT_TOKEN    Clerk bearer token (Authorization header), or a
 *                      Platform API project key (alt_live_… / alt_test_…)
 *   ALLTERNIT_API_KEY  Platform API project key (takes precedence)
 *   ALLTERNIT_PLATFORM_URL  Platform API base (default https://api.allternit.com)
 */
import { startDriverServer } from './driver.js';
import { runComputersMcpServer } from './server.js';

// Library use (gizzi): import { startDriverServer } from '@allternit/computers-server/driver'.
// This file only runs the bin, so it exports nothing.
const driver = process.argv[2] === 'driver';
(driver ? startDriverServer() : runComputersMcpServer()).catch((error) => {
  console.error('computers-mcp failed to start:', error);
  process.exit(1);
});
