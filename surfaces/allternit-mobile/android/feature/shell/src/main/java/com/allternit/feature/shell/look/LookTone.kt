package com.allternit.feature.shell.look

import com.allternit.feature.shell.backdrop.AsciiScenes
import kotlin.math.pow

/** A colour as 0-255 channels, for the contrast maths. */
internal data class Rgb(val r: Double, val g: Double, val b: Double) {
    constructor(r: Int, g: Int, b: Int) : this(r.toDouble(), g.toDouble(), b.toDouble())

    /** WCAG relative luminance, 0-1. */
    val luminance: Double get() = 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)

    fun mix(to: Rgb, amount: Double) =
        Rgb(r * (1 - amount) + to.r * amount, g * (1 - amount) + to.g * amount, b * (1 - amount) + to.b * amount)

    fun dimmed(amount: Double) = Rgb(r * (1 - amount), g * (1 - amount), b * (1 - amount))

    companion object {
        val White = Rgb(255, 255, 255)
        val Black = Rgb(0, 0, 0)

        private fun linear(v: Double): Double {
            val s = v / 255
            return if (s <= 0.03928) s / 12.92 else ((s + 0.055) / 1.055).pow(2.4)
        }

        /** `#rrggbb`, already checked. */
        fun of(hex: String): Rgb = of(hex.drop(1).toInt(16))
        fun of(argb: Int) = Rgb((argb shr 16) and 0xFF, (argb shr 8) and 0xFF, argb and 0xFF)
    }
}

/** How light a wallpaper is: [avg] luminance 0-1, [lo] and [hi] the 5th and 95th percentile colours. */
internal data class LookTone(val avg: Double, val lo: Rgb, val hi: Rgb)

/** The two themes' page and text colours (AllternitColors bgPrimary and textPrimary). */
internal object LookTheme {
    fun base(dark: Boolean) = if (dark) Rgb(31, 31, 30) else Rgb.White
    fun text(dark: Boolean) = if (dark) Rgb(236, 236, 236) else Rgb(31, 30, 29)
}

/** Tones of photos and drawn looks (allternit-ai look-tone.ts). */
internal object LookTones {
    /** Below this average luminance, Auto text goes light. */
    const val DARK_LUMINANCE = 0.32

    private fun of(colours: List<Rgb>): LookTone {
        val sorted = colours.sortedBy { it.luminance }
        fun at(p: Double) = sorted[((sorted.size - 1) * p).toInt()]
        return LookTone(sorted.sumOf { it.luminance } / sorted.size, at(0.05), at(0.95))
    }

    /** From the pixels of a small copy, about 48 x 30. */
    fun ofPixels(argb: IntArray): LookTone = of(if (argb.isEmpty()) listOf(Rgb(128, 128, 128)) else argb.map { Rgb.of(it) })

    /** ASCII looks paint their own sky; the characters push the far end of the range 30% toward their side. */
    private val ascii: Map<String, LookTone> by lazy {
        AsciiScenes.all.associate { scene ->
            val tone = of(scene.bg.map { Rgb.of(it) })
            scene.id to if (tone.avg < DARK_LUMINANCE) tone.copy(hi = tone.hi.mix(Rgb.White, 0.3)) else tone.copy(lo = tone.lo.mix(Rgb.Black, 0.3))
        }
    }

    /** The two Classic looks that are dark in both themes. */
    private val alwaysDark = mapOf(
        "night" to LookTone(0.01, Rgb(3, 3, 8), Rgb(96, 96, 112)),
        "rain" to LookTone(0.012, Rgb(18, 23, 34), Rgb(72, 78, 94)),
    )

    /** Tone of a drawn look. The other Classic looks are faint colour over the page, or over [baseColor]. */
    fun ofLook(variant: String, baseColor: String?, themeDark: Boolean): LookTone {
        (ascii[variant] ?: alwaysDark[variant])?.let { return it }
        val base = baseColor?.let { Rgb.of(it) } ?: LookTheme.base(themeDark)
        val far = if (variant == "plain") base else base.mix(Rgb(128, 128, 128), 0.35)
        val farDarker = far.luminance < base.luminance
        return LookTone(base.luminance, lo = if (farDarker) far else base, hi = if (farDarker) base else far)
    }

    /** Whether the app should be dark here: a fixed text choice, else the wallpaper decides. */
    fun usesDarkTheme(text: LookText, tone: LookTone): Boolean = when (text) {
        LookText.Light -> true
        LookText.Dark -> false
        LookText.Auto -> tone.avg < DARK_LUMINANCE
    }
}
