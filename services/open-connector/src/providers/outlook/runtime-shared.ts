import { ProviderRequestError } from "../provider-runtime.ts";

const outlookGraphBaseUrl = "https://graph.microsoft.com/v1.0";
const graphHost = "graph.microsoft.com";

type OutlookNextLinkPolicy = "mailFolders" | "messages" | "calendar";

export type OutlookRequestInput = {
  accessToken: string;
  fetcher: typeof fetch;
  method?: string;
  query?: Record<string, string | undefined>;
  absoluteUrlPolicy?: OutlookNextLinkPolicy;
  headers?: Record<string, string>;
  body?: unknown;
};

type OutlookErrorPayload = {
  error?: {
    code?: unknown;
    message?: unknown;
    innerError?: unknown;
  };
  message?: unknown;
};

export async function outlookJsonRequest<T>(pathOrUrl: string, input: OutlookRequestInput): Promise<T> {
  const response = await outlookRequest(pathOrUrl, input);
  return (await response.json()) as T;
}

export async function outlookRequest(pathOrUrl: string, input: OutlookRequestInput): Promise<Response> {
  const target = buildOutlookUrl(pathOrUrl, input.query, input.absoluteUrlPolicy);
  const hasJsonBody = input.body !== undefined;
  const method = (input.method ?? (hasJsonBody ? "POST" : "GET")).toUpperCase();
  const headers = {
    authorization: `Bearer ${input.accessToken}`,
    ...(input.headers ?? {}),
  };

  if ((method === "GET" || method === "HEAD") && hasJsonBody) {
    throw new ProviderRequestError(400, `outlook ${method} request must not include a body`);
  }

  const response = await input.fetcher(target.toString(), {
    method,
    headers:
      hasJsonBody && !hasContentTypeHeader(headers)
        ? {
            ...headers,
            "content-type": "application/json",
          }
        : headers,
    ...(hasJsonBody ? { body: JSON.stringify(input.body) } : {}),
  });

  await assertOutlookResponse(response);
  return response;
}

function buildOutlookUrl(
  pathOrUrl: string,
  query?: Record<string, string | undefined>,
  absoluteUrlPolicy: OutlookNextLinkPolicy = "messages",
) {
  const isAbsolutePath = isAbsoluteUrl(pathOrUrl);
  const target = isAbsolutePath ? new URL(pathOrUrl) : new URL(pathOrUrl, `${outlookGraphBaseUrl}/`);

  if (target.hostname !== graphHost) {
    throw new ProviderRequestError(400, "nextLink must target graph.microsoft.com");
  }
  if (isAbsolutePath) {
    assertAllowedOutlookNextLink(target, absoluteUrlPolicy);
  }

  for (const [key, value] of Object.entries(query ?? {})) {
    if (typeof value !== "string" || value.length === 0) {
      continue;
    }

    target.searchParams.set(key, value);
  }

  return target;
}

function isAbsoluteUrl(value: string) {
  return value.startsWith("https://") || value.startsWith("http://");
}

function assertAllowedOutlookNextLink(target: URL, absoluteUrlPolicy: OutlookNextLinkPolicy) {
  if (target.protocol !== "https:") {
    throw new ProviderRequestError(400, "nextLink must use https");
  }
  if (absoluteUrlPolicy === "messages" && !isAllowedOutlookMessageNextLinkPath(target.pathname)) {
    throw new ProviderRequestError(400, "nextLink must target Outlook message pagination endpoints");
  }
  if (absoluteUrlPolicy === "mailFolders" && !isAllowedOutlookMailFolderNextLinkPath(target.pathname)) {
    throw new ProviderRequestError(400, "nextLink must target Outlook mail folder pagination endpoints");
  }
  // Calendar links are never caller input: they come straight from a Graph response.
  if (absoluteUrlPolicy === "calendar" && !target.pathname.startsWith("/v1.0/")) {
    throw new ProviderRequestError(400, "nextLink must target Microsoft Graph v1.0");
  }
}

function isAllowedOutlookMessageNextLinkPath(pathname: string) {
  const normalizedPath = trimTrailingSlash(pathname);
  const segments = normalizedPath.split("/").filter(Boolean);

  if (segments[0] !== "v1.0") {
    return false;
  }
  if (segments[1] !== "me") {
    return false;
  }
  if (segments.length === 3 && segments[2] === "messages") {
    return true;
  }
  return segments.length === 5 && segments[2] === "mailFolders" && segments[3] !== "" && segments[4] === "messages";
}

function isAllowedOutlookMailFolderNextLinkPath(pathname: string) {
  const normalizedPath = trimTrailingSlash(pathname);
  const segments = normalizedPath.split("/").filter(Boolean);

  if (segments[0] !== "v1.0") {
    return false;
  }
  return segments[1] === "me" && segments.length === 3 && segments[2] === "mailFolders";
}

function trimTrailingSlash(value: string) {
  let normalizedValue = value;
  while (normalizedValue.endsWith("/") && normalizedValue.length > 1) {
    normalizedValue = normalizedValue.slice(0, -1);
  }
  return normalizedValue;
}

function hasContentTypeHeader(headers: Record<string, string>) {
  return Object.keys(headers).some((key) => key.toLowerCase() === "content-type");
}

export async function assertOutlookResponse(response: Response): Promise<void> {
  if (response.ok) {
    return;
  }

  const { code, message } = await extractOutlookError(response);

  if (response.status === 400) {
    throw new ProviderRequestError(400, message);
  }
  if (response.status === 401) {
    throw new ProviderRequestError(401, message);
  }
  if (response.status === 403 && isScopeError(code, message)) {
    throw new ProviderRequestError(403, message);
  }
  if (response.status === 403) {
    throw new ProviderRequestError(403, message);
  }
  if (response.status === 429) {
    throw new ProviderRequestError(429, message);
  }

  throw new ProviderRequestError(response.status, message);
}

async function extractOutlookError(response: Response) {
  const text = await response.text().catch(() => "");
  if (!text) {
    return {
      code: "",
      message: `outlook request failed with status ${response.status}`,
    };
  }

  try {
    const parsed = JSON.parse(text) as OutlookErrorPayload;
    const code = typeof parsed.error?.code === "string" ? parsed.error.code : "";
    const message =
      (typeof parsed.error?.message === "string" && parsed.error.message) ||
      (typeof parsed.message === "string" && parsed.message) ||
      text;

    return { code, message };
  } catch {
    return {
      code: "",
      message: text,
    };
  }
}

function isScopeError(code: string, message: string) {
  const loweredCode = code.toLowerCase();
  const loweredMessage = message.toLowerCase();
  return (
    loweredCode.includes("accessdenied") ||
    loweredMessage.includes("insufficient privileges") ||
    loweredMessage.includes("required scopes") ||
    loweredMessage.includes("does not have permission") ||
    loweredMessage.includes("access is denied")
  );
}
