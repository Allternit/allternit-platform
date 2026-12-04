package com.allternit.core.design

import androidx.annotation.DrawableRes

/**
 * The official runtime / provider / model-vendor logos (`rl_*.png`, rendered from allternit-ai
 * `public/assets/runtime-logos/<name>.svg`). Mirrors the web mapping in `src/lib/providers/provider-registry.ts`
 * (provider and runtime ids) and `src/dev/fixtures/runtimes-catalog.json` (tool ids), plus the choice ids
 * (`cloud`, `plan:<vendor>`, `cli:<runtime>`) and model-vendor prefixes. Null = no official logo; callers
 * draw the neutral glyph, never a letter.
 */
private val byId: Map<String, Int> by lazy {
    mapOf(
        "anthropic" to R.drawable.rl_anthropic_logo,
        "claude" to R.drawable.rl_claude_logo, "claude-cli" to R.drawable.rl_claude_logo, "claude-code" to R.drawable.rl_claude_logo, "claude-org" to R.drawable.rl_claude_logo,
        "openai" to R.drawable.rl_openai_logo, "codex" to R.drawable.rl_openai_logo, "codex-cli" to R.drawable.rl_openai_logo, "chatgpt" to R.drawable.rl_openai_logo,
        "google" to R.drawable.rl_google_logo,
        "gemini" to R.drawable.rl_gemini_logo, "gemini-cli" to R.drawable.rl_gemini_logo,
        "ollama" to R.drawable.rl_ollama_logo, "omlx" to R.drawable.rl_ollama_logo, "local-brain" to R.drawable.rl_ollama_logo, "allternit-sidecar" to R.drawable.rl_ollama_logo,
        "kimi" to R.drawable.rl_kimi_logo, "moonshot" to R.drawable.rl_kimi_logo, "kimi-cli" to R.drawable.rl_kimi_cli,
        "zai" to R.drawable.rl_zai_logo, "z-ai" to R.drawable.rl_zai_logo, "z.ai" to R.drawable.rl_zai_logo,
        "qwen" to R.drawable.rl_qwen_logo, "qwen-cli" to R.drawable.rl_qwen_cli,
        "xai" to R.drawable.rl_xai_logo, "grok" to R.drawable.rl_grok_logo, "grok-cli" to R.drawable.rl_grok_logo,
        "deepseek" to R.drawable.rl_deepseek_logo,
        "groq" to R.drawable.rl_groq_logo,
        "mistral" to R.drawable.rl_mistral_logo, "minstral" to R.drawable.rl_minstral_logo,
        "cohere" to R.drawable.rl_cohere_logo,
        "togetherai" to R.drawable.rl_togetherai_logo, "together" to R.drawable.rl_togetherai_logo,
        "perplexity" to R.drawable.rl_perplexity_logo,
        "amazon-bedrock" to R.drawable.rl_amazon_bedrock_logo, "bedrock" to R.drawable.rl_amazon_bedrock_logo,
        "alibaba" to R.drawable.rl_alibaba_logo,
        "antigravity" to R.drawable.rl_antigravity, "agy" to R.drawable.rl_agy,
        "openrouter" to R.drawable.rl_openrouter,
        "cursor-agent" to R.drawable.rl_cursor_agent, "cursor" to R.drawable.rl_cursor_agent,
        "copilot" to R.drawable.rl_copilot, "githubcopilot" to R.drawable.rl_copilot,
        "opencode" to R.drawable.rl_opencode, "openclaw" to R.drawable.rl_openclaw, "hermes" to R.drawable.rl_hermes,
        "pi" to R.drawable.rl_pi, "codebuddy" to R.drawable.rl_codebuddy, "deveco" to R.drawable.rl_deveco,
        "kiro-cli" to R.drawable.rl_kiro_cli, "kiro" to R.drawable.rl_kiro_cli,
        "qodercli" to R.drawable.rl_qodercli, "qoder" to R.drawable.rl_qodercli, "qoderclicn" to R.drawable.rl_qoderclicn,
        "qwenpaw" to R.drawable.rl_qwenpaw, "reasonix" to R.drawable.rl_reasonix, "traecli" to R.drawable.rl_traecli,
        "dsh" to R.drawable.rl_dsh_logo, "omp" to R.drawable.rl_omp, "mcode" to R.drawable.rl_mcode, "dim" to R.drawable.rl_dim,
        "aider" to R.drawable.rl_aider_logo, "amp" to R.drawable.rl_amp_logo, "goose" to R.drawable.rl_goose_logo,
        // Gizzi Code: the compact mark (Brand/Gizzi/mark/gizzi-mark-compact.svg), never the mascot. gizzi-tui = a Gizzi terminal session.
        "gizzi" to R.drawable.gizzi_mark_compact, "gizzi-code" to R.drawable.gizzi_mark_compact, "gizzi-tui" to R.drawable.gizzi_mark_compact,
        "allternit" to R.drawable.rl_allternit_logo, "allternit-local-engine" to R.drawable.rl_allternit_logo, "allternit-devices" to R.drawable.rl_allternit_logo,
        "cloud" to R.drawable.rl_allternit_logo,
        "llm-cli" to R.drawable.rl_llm_cli, "aichat-cli" to R.drawable.rl_aichat_cli, "ollama-cli" to R.drawable.rl_ollama_logo, "qwen-code" to R.drawable.rl_qwen_cli,
        "crush" to R.drawable.rl_crush, "cline" to R.drawable.rl_cline, "kilo" to R.drawable.rl_kilo, "droid" to R.drawable.rl_droid,
        "auggie" to R.drawable.rl_auggie, "openhands" to R.drawable.rl_openhands, "continue-cli" to R.drawable.rl_continue, "warp-oz" to R.drawable.rl_warp,
    )
}

/** Model-id prefixes to their vendor's logo (first match wins). */
private val vendorPrefixes: List<Pair<String, String>> = listOf(
    "claude" to "claude", "gpt" to "openai", "o1" to "openai", "o3" to "openai", "o4" to "openai", "chatgpt" to "openai",
    "gemini" to "gemini", "gemma" to "google", "grok" to "grok", "kimi" to "kimi", "qwen" to "qwen", "qwq" to "qwen",
    "deepseek" to "deepseek", "mistral" to "mistral", "ministral" to "minstral", "codestral" to "mistral",
    "glm" to "zai", "command" to "cohere", "sonar" to "perplexity", "nova" to "amazon-bedrock",
)

/**
 * The official logo drawable for a provider id, runtime id, choice id (`cloud`, `plan:<vendor>`, `cli:<runtime>`,
 * `subs-<vendor>`), a `vendor/model` id or a bare model id; null when there is none.
 */
@DrawableRes
fun runtimeLogo(id: String?): Int? {
    var key = id?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
    for (prefix in listOf("subs-", "plan:", "plan-", "cli:", "runtime:", "provider:")) key = key.removePrefix(prefix)
    byId[key]?.let { return it }
    byId[key.removeSuffix("-cli")]?.let { return it }
    key.substringBefore('/', "").takeIf { it.isNotEmpty() }?.let { vendor -> byId[vendor]?.let { return it } }
    val model = key.substringAfterLast('/')
    return vendorPrefixes.firstOrNull { model.startsWith(it.first) }?.let { byId[it.second] }
}

/**
 * The key [ProviderLogoMark] draws for a vendor bot (Grok Bot, dots, Claude Duet, Muse, ...): the bot's own id when it has
 * an official logo, else its vendor pack (`openai`, `xai`, ...), else its vendor name, else the id. The vendor's official
 * icon identifies who runs the bot, so it always shows on the To: chip and the card header.
 */
fun vendorBotLogoKey(runtimeId: String, pack: String? = null, vendor: String? = null): String {
    if (runtimeLogo(runtimeId) != null) return runtimeId
    for (candidate in listOf(pack, vendor)) {
        val key = candidate?.trim()?.lowercase()?.takeIf { it.isNotEmpty() } ?: continue
        if (runtimeLogo(key) != null) return key
    }
    return runtimeId
}
