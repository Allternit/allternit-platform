import type { CatalogStore } from "../../catalog-store.ts";
import type { ConnectionService } from "../../connection-service.ts";
import type { ActionPolicyService } from "../../core/action-policy.ts";
import type { ExecutionContext, ExecutionResult, TransitFileWriter } from "../../core/types.ts";
import type { IProviderLoader } from "../../providers/provider-loader.ts";
import type { Logger } from "../logger.ts";
import type { IRunLogStore, RunLogListInput, RunLogPage, RunLogCaller } from "../storage/runtime-store.ts";

import { executeAction as executeProviderAction } from "../../core/execution.ts";
import {
  createReadGuardedFetcher,
  isReadGuardRefusedService,
  isWriteNamedAction,
  outsideReadScope,
  runReadGuarded,
} from "../../core/read-guard.ts";
import { summarizeInputForRunLog } from "./run-log-summary.ts";

export interface ActionRunnerOptions {
  catalog: CatalogStore;
  providerLoader: IProviderLoader;
  connections: ConnectionService;
  runs: IRunLogStore;
  transitFiles?: TransitFileWriter;
  actionPolicy?: ActionPolicyService;
  logger?: Logger;
}

export interface RunActionInput {
  actionId: string;
  input: unknown;
  caller: RunLogCaller;
  connectionName?: string;
  /**
   * Run under the read-only write guard (MCP `read_action`): every outbound
   * request must be GET, HEAD or OPTIONS, and providers with transports the
   * guard cannot see are refused before they run.
   */
  readOnly?: boolean;
}

export interface ActionRunResult {
  executionId: string;
  result: ExecutionResult;
}

/**
 * Shared execution boundary for HTTP, MCP, and future local callers.
 */
export class ActionRunner {
  private readonly options: ActionRunnerOptions;

  constructor(options: ActionRunnerOptions) {
    this.options = options;
  }

  async run(input: RunActionInput): Promise<ActionRunResult | undefined> {
    const action = this.options.catalog.actionsById.get(input.actionId);
    if (!action) {
      this.options.logger?.warn(
        {
          actionId: input.actionId,
          caller: input.caller,
          connectionName: input.connectionName,
          errorCode: "invalid_input",
        },
        "action run rejected",
      );
      return undefined;
    }

    const logContext = {
      actionId: action.id,
      service: action.service,
      caller: input.caller,
      connectionName: input.connectionName,
    };
    this.options.logger?.info(logContext, "action run started");
    const connection = await this.options.connections.getConnectionSummary(action.service, input.connectionName);
    const startedAtMs = Date.now();
    const startedAt = new Date(startedAtMs).toISOString();
    const executor = action.execution.locallyExecutable
      ? await this.options.providerLoader.loadActionExecutor(
          action.service,
          action.id,
          this.options.catalog.providers.find((provider) => provider.service === action.service)?.displayName,
        )
      : undefined;
    const context = this.createExecutionContext(input.connectionName);
    const result = input.readOnly
      ? await this.runReadOnly(action.service, action.id, () =>
          executeProviderAction(
            action,
            executor,
            input.input,
            {
              ...context,
              getCredential: (service) => outsideReadScope(() => context.getCredential(service)),
              fetcher: createReadGuardedFetcher(),
            },
            this.options.actionPolicy,
          ),
        )
      : await executeProviderAction(action, executor, input.input, context, this.options.actionPolicy);
    const completedAtMs = Date.now();
    const executionId = crypto.randomUUID();

    await this.options.runs.add({
      id: executionId,
      service: action.service,
      actionId: input.actionId,
      caller: input.caller,
      startedAt,
      completedAt: new Date(completedAtMs).toISOString(),
      durationMs: completedAtMs - startedAtMs,
      ok: result.ok,
      connectionProfile: connection?.profile,
      inputSummary: summarizeInputForRunLog(action.service, input.input),
      errorCode: result.error?.code,
      errorMessage: result.error?.message,
    });

    const completedLogContext = {
      ...logContext,
      executionId,
      durationMs: completedAtMs - startedAtMs,
      ok: result.ok,
      errorCode: result.error?.code,
    };
    if (result.ok) {
      this.options.logger?.info(completedLogContext, "action run completed");
    } else {
      this.options.logger?.warn(completedLogContext, "action run failed");
    }

    return { executionId, result };
  }

  private async runReadOnly(
    service: string,
    actionId: string,
    run: () => Promise<ExecutionResult>,
  ): Promise<ExecutionResult> {
    if (isWriteNamedAction(actionId)) {
      return {
        ok: false,
        error: {
          code: "read_only_refused",
          message: `read_action refuses ${actionId}: this action writes; use execute_action through an approval`,
        },
      };
    }
    if (isReadGuardRefusedService(service)) {
      return {
        ok: false,
        error: {
          code: "read_only_refused",
          message: `read_action refuses ${service}: not readable safely (it can send through a transport the write guard cannot check); use execute_action through an approval`,
        },
      };
    }

    const { result, refusals } = await runReadGuarded(run);
    if (refusals.length === 0) {
      return result;
    }
    // A refused write fails the whole run, even when the executor caught the
    // error and returned partial data.
    return {
      ok: false,
      error: {
        code: "read_only_refused",
        message: refusals[0],
        details: { refused: refusals },
      },
    };
  }

  listRuns(input?: RunLogListInput): Promise<RunLogPage> {
    return this.options.runs.list(input);
  }

  private createExecutionContext(connectionName: string | undefined): ExecutionContext {
    const context: ExecutionContext = {
      ...this.options.connections.forConnection(connectionName),
    };
    if (this.options.transitFiles) {
      context.transitFiles = this.options.transitFiles;
    }
    return context;
  }
}
