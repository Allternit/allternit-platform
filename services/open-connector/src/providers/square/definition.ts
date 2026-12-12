import type { ProviderDefinition } from "../../core/types.ts";

import { squareActions } from "./actions.ts";

const service = "square";
// One environment per connector deployment; never selected by action input.
export const squareOrigin: string = process.env.SQUARE_ENVIRONMENT === "sandbox"
  ? "https://connect.squareupsandbox.com" : "https://connect.squareup.com";

export const provider: ProviderDefinition = {
  service,
  displayName: "Square",
  categories: ["Finance", "Productivity"],
  authTypes: ["api_key", "oauth2"],
  auth: [
    {
      type: "oauth2",
      authorizationUrl: `${squareOrigin}/oauth2/authorize`,
      tokenUrl: `${squareOrigin}/oauth2/token`,
      refreshTokenUrl: `${squareOrigin}/oauth2/token`,
      tokenEndpointAuthMethod: "client_secret_post",
      tokenRequestFormat: "json",
      scopeSeparator: " ",
      authorizationParams: { session: "false" },
      scopes: ["MERCHANT_PROFILE_READ", "ORDERS_WRITE", "PAYMENTS_WRITE", "ORDERS_READ", "PAYMENTS_READ"],
      // Application ID and secret use the connect kit's built-in clientId/clientSecret
      // fields, rather than duplicate extra fields that the token exchange ignores.
      clientConfigFields: [],
    },
    {
      type: "api_key",
      label: "Access Token",
      placeholder: "EAAA...",
      description:
        "Square access token used with the Authorization: Bearer header. Create or view a personal access token in the Square Developer Console credentials page.",
    },
  ],
  homepageUrl: "https://squareup.com",
  actions: squareActions,
};
