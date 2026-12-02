//! One way to stage and run an answer card's write (`AnswerAction` kind `mutation`).
//!
//! Shared by the channel card presses (`channel_actions`, OpenUI channels step 7) and the
//! Ready for you scan (`ready_scan`, step 13), so a card write has exactly one path:
//!
//! 1. [`stage`]: the write is held as a pending gateway approval (authority `allternit`,
//!    action `<serverId>.<tool>`, the args in `detail_json`). The inbox shows it and pins its
//!    `contentHash`; nothing runs yet.
//! 2. The owner approves it (the inbox approve path, or Allow on a channel card).
//! 3. [`run`]: the call itself. A server attached to the MCP dispatcher (`/mcp/server`) goes
//!    through `McpDispatcher::dispatch_call`, which runs the authority kernel check. Any other
//!    `serverId` is one of the owner's connected apps (`mcp_connectors`): the kernel check runs
//!    here, then the call goes through the per-user connector proxy with the owner's approval
//!    flag, so the connector's own team rules still apply.

use std::sync::Arc;

use serde_json::{json, Value};

use crate::db::DbHandle;
use crate::AppState;

/// `gateway_approvals.authority` of a staged card write: an Allternit approval that gates the
/// write before it runs (the column allows only `allternit` and `vendor`, V199).
pub const AUTHORITY: &str = "allternit";
/// The session label a card write carries into the connector proxy (no chat turn runs it).
const CARD_WRITE_SESSION: &str = "card-write";

/// Hold `server.tool` as a pending gateway approval. `detail` must carry `serverId`, `tool`
/// and `args`: it is what the inbox shows and what [`run`] runs once approved.
pub(crate) fn stage(
    db: &DbHandle,
    cx: &crate::gateway_runner::Cx,
    server: &str,
    tool: &str,
    detail: Value,
    correlation_id: Option<&str>,
) -> Result<String, String> {
    crate::gateway_runner::create_approval(
        db,
        cx,
        AUTHORITY,
        &format!("{server}.{tool}"),
        None,
        detail,
        correlation_id,
    )
    .map_err(|e| e.message)
}

/// Tests replace the call itself with this: `(server, tool, args)` → result.
#[cfg(test)]
pub(crate) type FakeWrite = Arc<dyn Fn(&str, &str, &Value) -> Result<Value, String> + Send + Sync>;
#[cfg(test)]
tokio::task_local! {
    pub(crate) static FAKE_WRITE: FakeWrite;
}

/// Run an approved write as `owner`. Callers check the approval first; this only runs it.
/// `Err` is the reason in plain words (the kernel's refusal JSON, or the server's error).
pub async fn run(
    st: &Arc<AppState>,
    owner: &str,
    server: &str,
    tool: &str,
    args: Value,
) -> Result<Value, String> {
    #[cfg(test)]
    if let Ok(r) = FAKE_WRITE.try_with(|f| f(server, tool, &args)) {
        return r;
    }
    let ctx = crate::authority::check::CheckCtx::new(st.db.clone(), owner, None);
    let name = format!("{server}.{tool}");
    let attached = st
        .mcp_dispatcher
        .list_servers()
        .await
        .iter()
        .any(|s| s.id == server);
    if attached {
        // The dispatcher runs the kernel check itself.
        return st.mcp_dispatcher.dispatch_call(&ctx, &name, args).await;
    }
    {
        use crate::authority::check::{check, Action, Source};
        check(&ctx, &Action::new(Source::Mcp, &name, &args))
            .await
            .into_tool_result()?;
    }
    run_on_connector(st, owner, server, tool, args).await
}

/// The owner's connected app `server` (its id or name id), called through the connector proxy
/// with the approval flag set: the owner approved this exact call.
async fn run_on_connector(
    st: &Arc<AppState>,
    owner: &str,
    server: &str,
    tool: &str,
    args: Value,
) -> Result<Value, String> {
    use crate::mcp_user_proxy::{self as proxy, APPROVED_META_KEY};
    let private = crate::mcp_apps::allow_private_hosts();
    let connectors = crate::mcp_apps::load_user_connectors(st, owner, private).await;
    let prefixes = proxy::connector_prefixes(&connectors);
    let prefix = connectors
        .iter()
        .zip(&prefixes)
        .find(|(c, _)| c.id == server || c.name_id == server)
        .map(|(_, p)| p.clone())
        .ok_or_else(|| format!("{server} is not connected"))?;
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": proxy::namespaced(&prefix, tool),
            "arguments": args,
            "_meta": { APPROVED_META_KEY: true },
        },
    });
    let caller = proxy::RpcCaller::Turn {
        session_id: CARD_WRITE_SESSION,
        actor: &proxy::TokenActor::Person,
    };
    let out = proxy::dispatch_rpc(st, owner, caller, &body, private)
        .await
        .ok_or("the connector gave no answer")?;
    rpc_outcome(out)
}

/// A JSON-RPC answer as `Ok(result)`, or `Err` with its message (an error, or a tool result
/// marked `isError`).
pub fn rpc_outcome(out: Value) -> Result<Value, String> {
    if let Some(e) = out.get("error").filter(|e| !e.is_null()) {
        return Err(e["message"]
            .as_str()
            .unwrap_or("the call failed")
            .to_string());
    }
    let result = out.get("result").cloned().unwrap_or(Value::Null);
    if result["isError"] == json!(true) {
        let text = result["content"]
            .as_array()
            .and_then(|c| c.iter().find_map(|p| p["text"].as_str()))
            .unwrap_or("the tool reported an error");
        return Err(text.to_string());
    }
    Ok(result)
}

/// The first line of an error, at most `max` characters: what a one-line result shows.
pub fn first_line(e: &str, max: usize) -> String {
    e.lines()
        .next()
        .unwrap_or("unknown error")
        .chars()
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rpc_errors_and_tool_errors_come_back_as_err() {
        assert_eq!(
            rpc_outcome(json!({ "error": { "code": -32001, "message": "no" } })),
            Err("no".into())
        );
        assert_eq!(
            rpc_outcome(
                json!({ "result": { "isError": true, "content": [{ "type": "text", "text": "bad id" }] } })
            ),
            Err("bad id".into())
        );
        assert_eq!(
            rpc_outcome(json!({ "result": { "content": [] } })),
            Ok(json!({ "content": [] }))
        );
        assert_eq!(first_line("a\nb", 160), "a");
        assert_eq!(first_line("abcdef", 3), "abc");
    }
}
