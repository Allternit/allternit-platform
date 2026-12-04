package com.allternit.feature.chat.runtimes

/*
 * The runtime entry and its look tokens. They live in :feature:chat (moved from :feature:bots, runtime views everywhere,
 * step 18) so the shared runtime view and the session host can be used by chat, Code and bot chats alike; the registry
 * client that fetches and parses them stays in :feature:bots.
 */


/** One segment of a look line: text with {a} (argument), {r} (result) and {name} slots, and a role. */
data class LineSeg(val text: String, val role: String)
typealias LookLine = List<LineSeg>

/** Look tokens (contract "Tokens" + "Token fields added in P1"). Colors are hex strings. */
data class LookTokens(
    val kind: String,
    val bg: String, val fg: String, val mu: String, val ac: String,
    val ac2: String?, val ok: String?, val err: String?,
    val light: Map<String, String>,
    /** `dark: true` marks a native-dark look; an object gives the dark palette of a light look. */
    val darkFlag: Boolean?,
    val darkPalette: Map<String, String>,
    val banner: List<LookLine>,
    val bigText: String?, val bigGrad: List<String>, val bigParts: LookLine,
    val bannerBox: Boolean, val boxRole: String?,
    val userStyle: String, val userFill: String?,
    val prompt: String,
    val steps: Map<String, List<LookLine>>,
    val pre: List<LookLine>,
    val stepBox: Boolean,
    val answerGlyph: String?, val answerGlyphRole: String?, val answerRole: String?,
    val input: String, val inputGlyph: String?, val inputGlyphRole: String?, val inputBorderRole: String?,
    val placeholder: String,
    val footerL: LookLine?, val footerM: LookLine?, val footerR: LookLine?,
    val pillRole: String?,
    val header: String?, val status: String?,
    val radius: Int?, val sendSquare: Boolean,
) {
    val isApp: Boolean get() = kind == "app"
}

data class LiveUi(val label: String, val port: Int?)

data class RuntimeEntry(
    val id: String,
    val name: String,
    val vendor: String,
    val category: String,
    val tool: String?,
    val aliases: List<String>,
    /** Aliases of the runtime's CLI tool when the body carries them (the registry body has no `tools[]`). */
    val toolAliases: List<String>,
    val adapterKind: String,
    /** null = "any" brain. */
    val brains: List<String>?,
    val access: List<String>,
    val more: Boolean,
    val statusLabel: String?,
    val statusTone: String?,
    val lookDefault: String,
    val terminal: LookTokens?,
    val desktop: LookTokens?,
    val liveUi: LiveUi?,
    val legacyHarness: String?,
    val legacyUhp: List<String>,
    val docs: String?,
    /** Subscription plans allowed inside this runtime (registry `plans`); null on an older server, see [plansOf]. */
    val plans: List<String>? = null,
    /** A vendor bot's pack (`openai`, `xai`, ...) from the registry's `gateway.pack`; null for a CLI runtime. */
    val gatewayPack: String? = null,
) {
    /** A vendor bot (a gateway lane), not a CLI runtime. */
    val isVendorBot: Boolean get() = adapterKind == "gateway"

    /** The tokens for [look] (falls back to the other look, like web `runtimeTokens`). */
    fun tokens(look: String? = null): LookTokens? {
        val want = look ?: lookDefault
        return (if (want == "desktop") desktop else terminal) ?: (if (want == "desktop") terminal else desktop)
    }
}

