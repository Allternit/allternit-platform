package com.allternit.feature.bots

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt

/**
 * The bot accent palette (allternit-ai src/lib/bots/accent-palette.ts, iOS BotAccentPalette.swift,
 * Shell IA M3): 24 swatches, Graphite first, plus any custom colour. These hex values ARE the shared
 * product palette (one list on web, iOS and here). New bots start Graphite; Tan stays last because
 * existing bots keep it. A custom colour has to read on white and on graphite (3:1); when it does
 * not, the nearest shade that does is offered.
 */
object BotAccentPalette {
    /** The default for new bots. Mid-tone, reads on white and on graphite. */
    const val GRAPHITE = "#6B6B68"

    /** The old default. Kept so existing bots keep their colour; new bots never get it. */
    const val LEGACY_TAN = "#B08D6E"

    val swatches: List<Pair<String, String>> = listOf(
        GRAPHITE to "Graphite", "#475569" to "Slate", "#64748b" to "Steel", "#6366f1" to "Indigo",
        "#8b5cf6" to "Violet", "#a855f7" to "Purple", "#d946ef" to "Fuchsia", "#ec4899" to "Pink",
        "#f43f5e" to "Rose", "#ef4444" to "Red", "#f97316" to "Orange", "#f59e0b" to "Amber",
        "#eab308" to "Yellow", "#84cc16" to "Lime", "#22c55e" to "Green", "#10b981" to "Emerald",
        "#14b8a6" to "Teal", "#06b6d4" to "Cyan", "#0ea5e9" to "Sky", "#3b82f6" to "Blue",
        "#1d4ed8" to "Royal", "#9a3412" to "Rust", "#7c2d12" to "Umber", LEGACY_TAN to "Tan",
    )

    /** Accents that mean "no colour of its own" (the old workspace defaults and Graphite). */
    val neutralAccents: Set<String> = setOf("#b08d6e", "#d4b08c", GRAPHITE.lowercase())

    private const val STAGE_WHITE = "#ffffff"
    private const val STAGE_GRAPHITE = "#1f1f1e"
    const val MIN_CONTRAST = 3.0

    /** "abc" / "#ABC" / "aabbcc" to "#aabbcc"; null when it is not a colour yet. */
    fun normalize(input: String?): String? {
        var v = input?.trim() ?: return null
        if (v.startsWith("#")) v = v.drop(1)
        if (v.length == 3) v = v.map { "$it$it" }.joinToString("")
        if (v.length != 6 || !v.all { it.isDigit() || it.lowercaseChar() in 'a'..'f' }) return null
        return "#" + v.lowercase()
    }

    /** A hex as a Compose colour; [fallback] when it does not parse. */
    fun color(hex: String?, fallback: Color = Color.Gray): Color {
        val n = normalize(hex) ?: return fallback
        return Color(0xFF000000 or n.drop(1).toLong(16))
    }

    private fun channels(hex: String): List<Double> {
        val v = (normalize(hex) ?: "#000000").drop(1).toLong(16)
        return listOf(((v shr 16) and 0xFF).toDouble(), ((v shr 8) and 0xFF).toDouble(), (v and 0xFF).toDouble())
    }

    private fun luminance(hex: String): Double {
        val c = channels(hex).map { ch ->
            val v = ch / 255
            if (v <= 0.03928) v / 12.92 else ((v + 0.055) / 1.055).pow(2.4)
        }
        return 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
    }

    fun contrast(a: String, b: String): Double {
        val x = luminance(a)
        val y = luminance(b)
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    private fun mix(hex: String, target: Double, amount: Double): String =
        "#" + channels(hex).joinToString("") { "%02x".format((it * (1 - amount) + target * amount).roundToInt().coerceIn(0, 255)) }

    /** [failsOn] is "white" when too light, "graphite" when too dark, null when fine; [fix] is the nearest passing shade. */
    data class Check(val ok: Boolean, val onWhite: Double, val onGraphite: Double, val failsOn: String?, val fix: String?)

    private fun passes(hex: String): Boolean = contrast(hex, STAGE_WHITE) >= MIN_CONTRAST && contrast(hex, STAGE_GRAPHITE) >= MIN_CONTRAST

    fun check(hex: String): Check {
        val onWhite = contrast(hex, STAGE_WHITE)
        val onGraphite = contrast(hex, STAGE_GRAPHITE)
        val ok = onWhite >= MIN_CONTRAST && onGraphite >= MIN_CONTRAST
        val failsOn = if (ok) null else if (onWhite < MIN_CONTRAST) "white" else "graphite"
        var fix: String? = if (ok) hex else null
        if (!ok) {
            val target = if (failsOn == "white") 0.0 else 255.0
            var c = hex
            for (i in 0 until 24) {
                c = mix(c, target, 0.06)
                if (passes(c)) { fix = c; break }
            }
        }
        return Check(ok, onWhite, onGraphite, failsOn, fix)
    }
}

/**
 * 24 swatches as one even grid (6 × 4) and a custom colour (hex), with the 3:1 guard and
 * "Use nearest shade" (web AccentPicker.tsx, iOS BotAccentPicker).
 */
@Composable
fun BotAccentPicker(accent: String, onPick: (String) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    var hex by remember { mutableStateOf(BotAccentPalette.normalize(accent)?.takeIf { s -> BotAccentPalette.swatches.none { it.first.equals(s, true) } } ?: "") }
    var warning by remember { mutableStateOf<BotAccentPalette.Check?>(null) }
    Column(modifier, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BotAccentPalette.swatches.chunked(6).forEach { row ->
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                row.forEach { (swatch, name) ->
                    val on = accent.equals(swatch, ignoreCase = true)
                    Box(
                        Modifier.weight(1f).heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp))
                            .testTag("botAccent$name")
                            .clickable(role = Role.RadioButton) { warning = null; hex = ""; onPick(swatch) }
                            .semantics { contentDescription = name; selected = on },
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(
                            Modifier.size(30.dp).clip(CircleShape).background(BotAccentPalette.color(swatch))
                                .border(if (on) 2.dp else 0.dp, c.textPrimary, CircleShape),
                        )
                    }
                }
            }
        }
        // Custom colour: type a hex; it is checked against white and graphite before it is used.
        Row(
            Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val typed = BotAccentPalette.normalize(hex)
            Box(Modifier.size(20.dp).clip(CircleShape).background(typed?.let { BotAccentPalette.color(it) } ?: c.borderStrong))
            Text("Custom colour", color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
            BasicTextField(
                value = hex,
                onValueChange = { v ->
                    hex = v.take(7)
                    val n = BotAccentPalette.normalize(v)
                    if (n == null) { warning = null; return@BasicTextField }
                    if (n.equals(accent, true)) return@BasicTextField
                    val result = BotAccentPalette.check(n)
                    if (result.ok) { warning = null; onPick(n) } else warning = result
                },
                singleLine = true,
                textStyle = TextStyle(color = c.textSecondary, fontSize = 13.sp, fontFamily = FontFamily.Monospace),
                cursorBrush = SolidColor(c.textPrimary),
                modifier = Modifier.size(width = 84.dp, height = 24.dp).testTag("botAccentCustomHex").semantics { contentDescription = "Custom colour hex" },
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterEnd) {
                        if (hex.isEmpty()) Text("#RRGGBB", color = c.textTertiary, fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                        inner()
                    }
                },
            )
        }
        warning?.let { w ->
            Text(
                if (w.failsOn == "white") "That colour is too light to read on white (${"%.1f".format(w.onWhite)} to 1; it needs 3 to 1)."
                else "That colour is too dark to read on graphite (${"%.1f".format(w.onGraphite)} to 1; it needs 3 to 1).",
                color = c.textSecondary, fontSize = 12.5.sp,
            )
            w.fix?.let { fix ->
                Row(
                    Modifier.heightIn(min = 44.dp).clip(CircleShape).background(c.fillNeutral).testTag("botAccentNearest")
                        .clickable(role = Role.Button) { warning = null; hex = fix; onPick(fix) }
                        .semantics { contentDescription = "Use nearest shade $fix" }.padding(horizontal = 12.dp),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Box(Modifier.size(16.dp).aspectRatio(1f).clip(CircleShape).background(BotAccentPalette.color(fix)))
                    Text("Use nearest shade", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                }
            }
        }
    }
}
