/**
 * C4. Model-facing async tool text (handoffs/async-tools-2026-12-10/PLAN.md §3).
 * Copied verbatim from the spec pages; the API doesn't check it, but Claude is
 * trained on this wording, so don't reword it.
 *
 * Sources: make-tool-calls-async ("Answer a wait call"), manage-async-tool-calls
 * ("End a call early", "Send the last output"), async-tools-with-other-features
 * (withdrawn tools).
 */
export namespace AsyncToolsText {
  /** Answers to a wait call (make-tool-calls-async, "Answer a wait call"). */
  export const waitAnswer = {
    /** The message with the answer has a late result, running or final. */
    resultArrived: "A result arrived.",
    /** It has none and leaves a call running. `seconds` = whole seconds the wait was held (0 if not held). */
    noNews: (seconds: number) => `No news. The wait ended after ${Math.max(0, Math.floor(seconds))} seconds.`,
    /** It has none and leaves no call running. */
    noCallRunning: "No call is running.",
  } as const

  export const resultArrived = waitAnswer.resultArrived
  export const noNews = waitAnswer.noNews
  export const noCallRunning = waitAnswer.noCallRunning

  /**
   * Added (after one space) to the end of a wait answer's content when a user
   * message interrupts a held wait and a call stays running
   * (make-tool-calls-async lines 92-94).
   */
  export const userMessageSuffix =
    "If a message from the user follows that you have not answered and it needs a tool call, make that call now. Otherwise write your reply in a response with no call, even if you can only say that the work is still running. Do not call wait in that response."

  /** `answer` + one space + `userMessageSuffix`. */
  export function withUserMessageSuffix(answer: string): string {
    return `${answer} ${userMessageSuffix}`
  }

  /** Last sentence of a failed result that ends a call early (manage-async-tool-calls, "End a call early"). */
  export const stoppedUnknownOutcome = "This tool call was stopped before it finished. Its outcome is unknown."

  /** Short final content when a running result already carried the last output ("Job 12 has finished."). */
  export function finished(ref: string): string {
    return `${ref} has finished.`
  }

  /** Failed result for a call to a tool that was withdrawn (async-tools-with-other-features). */
  export function toolNoLongerAvailable(name: string): string {
    return `The tool ${name} is no longer available.`
  }
}
