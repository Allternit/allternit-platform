const sensitiveKeyPattern = /api[-_]?key|authorization|client[-_]?secret|password|refresh[-_]?token|secret|token/i;
const maxStringLength = 500;

/** Services whose input is people's mail. */
const mailServices = new Set(["gmail", "outlook", "generic_email"]);
/** The mail input fields that say what ran, not what was written or to whom. */
const mailFieldPattern = /(?:Ids?|^id|^folder|^destination|^limit|^top|^maxResults|^format|^detail|^read|^flagged|^replyAll)$/;

/**
 * What the run log keeps of an action's input. Mail text, addresses, searches and files are not
 * logged: an entry names the fields only.
 */
export function summarizeInputForRunLog(service: string, input: unknown): unknown {
  if (!mailServices.has(service)) return summarizeForRunLog(input);
  if (typeof input !== "object" || input === null || Array.isArray(input)) return "[not logged]";
  return Object.fromEntries(
    Object.entries(input).map(([key, item]) => [key, mailFieldPattern.test(key) ? summarizeForRunLog(item, 1) : "[not logged]"]),
  );
}

/**
 * Return a bounded, redacted value suitable for recent run logs.
 */
export function summarizeForRunLog(value: unknown, depth = 0): unknown {
  if (typeof value === "string") {
    return value.length > maxStringLength ? `${value.slice(0, maxStringLength)}[truncated]` : value;
  }

  if (value == null || typeof value === "number" || typeof value === "boolean") {
    return value;
  }

  if (depth > 3) {
    return "[truncated]";
  }

  if (Array.isArray(value)) {
    return value.slice(0, 20).map((item) => summarizeForRunLog(item, depth + 1));
  }

  if (typeof value === "object") {
    return Object.fromEntries(
      Object.entries(value as Record<string, unknown>)
        .slice(0, 50)
        .map(([key, item]) => [
          key,
          sensitiveKeyPattern.test(key) ? "[redacted]" : summarizeForRunLog(item, depth + 1),
        ]),
    );
  }

  return String(value);
}
