import type { CredentialValidators, ProviderExecutors } from "../../core/types.ts";
import { defineBearerProviderExecutors } from "../provider-runtime.ts";
import { squareActionHandlers, validateSquareCredential } from "./runtime.ts";

const handlers = Object.fromEntries(Object.entries(squareActionHandlers).map(([name, handler]) => [
  name,
  (input: Record<string, unknown>, context: import("../provider-runtime.ts").BearerProviderContext) =>
    handler(input, { ...context, apiKey: context.accessToken }),
]));
export const executors: ProviderExecutors = defineBearerProviderExecutors("square", handlers);
export const credentialValidators: CredentialValidators = {
  apiKey(input, { fetcher, signal }) { return validateSquareCredential(input.apiKey, fetcher, signal); },
  async oauth2(input, { fetcher, signal }) {
    const result = await validateSquareCredential(input.accessToken, fetcher, signal);
    return { ...result, grantedScopes: typeof input.metadata.scope === "string" ? input.metadata.scope.split(/[ ,]+/).filter(Boolean) : input.profile.grantedScopes };
  },
};
