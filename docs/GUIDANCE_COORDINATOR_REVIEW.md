# Coordinator review while implementation proceeds

Critical follow-up before final completion: exact standalone string interception (`guidance {json}` inside BashTool) is not a shell-accessible capability broker. The model cannot call it from a generated Python/JS/shell script, pipe/filter output, or compose calls, which is the central Code Mode/Freehand integration goal. Keep the wrapper as an optional compatibility shortcut, but publish a real scoped transport/frontend design in GUIDANCE_RUNTIME_BRIDGE.md for integration worker. It must call the existing wrapped dispatch, not duplicate MCP clients. No host/provider credentials. Explicit unsupported VM path is acceptable when placement is unavailable, but local native Lean needs composable capability access.

MCP-only entries also omit native skills, memory, file and computer capabilities. Assess exposing all authorized non-shell native tools through the same wrapped entry map; preserve any tools disabled by model/session/agent/connector and permission gates. `LLM.resolveTools` filters need to be applied before bridge catalog materializes, not only to advertised Bash.

Resource meter currently says context estimated_by_runtime without a numeric estimate and hardcodes cost unknown despite assistant cost accounting. Provide actual measured/estimated context count + source, and distinguish missing price vs known model costs. Avoid repeating instructions/catalog descriptions unnecessarily.

Context compact/clear must not fake success: explicit unsupported is correct until a provider-safe codec exists, and this limitation must be prominent in notes. Do not claim full Freehand parity.

No builds or tests. Preserve ongoing changes. Finish scoped runtime, note bridge ownership for integration lane, then sentinel.
