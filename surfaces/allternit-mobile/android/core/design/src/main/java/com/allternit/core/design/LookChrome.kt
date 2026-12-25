package com.allternit.core.design

import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.graphics.Color

/**
 * What a screen needs from the Look (wallpaper, glass, logo) without knowing :feature:shell, which
 * owns the look itself (shell/look). The default changes nothing: every fill comes back as given,
 * the wordmark is Original and nothing opens or publishes.
 */
val LocalLookChrome = compositionLocalOf { LookChrome() }

/** The parts with their own glass amount. [raw] is the key in the Look document. */
enum class LookPart(val raw: String) {
    Rail("rail"), Main("main"), Side("side"), Composer("composer"), Cards("cards"), Menus("menus")
}

/** What kind of screen this is, for "Show on". */
enum class LookSurface(val raw: String) {
    Home("home"), Bot("bot"), Group("group"), Project("project"), Code("code"), Other("other")
}

enum class LookLogoStyle(val raw: String) {
    Original("original"), Ink("ink"), Ghost("ghost"), Golden("golden"), Terminal("terminal"), Coral("coral")
}

/** The wordmark. [color] is the person's own colour (null: the style's); [opacity] is 0-1. */
@Immutable
data class LookLogo(val style: LookLogoStyle = LookLogoStyle.Original, val color: Color? = null, val opacity: Float = 1f)

enum class LookPanelTab { Wallpaper, Glass, Logo }
enum class LookPanelTarget { All, Screen }

/**
 * A screen as it publishes itself.
 *
 * - [scope] is its key in the Look document (`bot:<id>`, `group:<id>`, `code:<workspace or default>`,
 *   `project:<chat|code>:<id>`, `view:<id>`); null when it only follows All screens.
 * - [colors] are its own colours (hex), for the drawn looks.
 * - [botVariant] and [botColor] are a bot's synced look (`botProfile.stage`).
 * - [opaque] screens (meetings, terminals, artifacts, hosted apps) stay exactly as they are today.
 */
@Immutable
data class LookScreen(
    val surface: LookSurface,
    val scope: String?,
    val colors: List<String?> = emptyList(),
    val botVariant: String? = null,
    val botColor: String? = null,
    val opaque: Boolean = false,
)

/**
 * The look of the screen on show.
 *
 * [active]: the Look draws the wallpaper here, so a screen must hide its own backdrop.
 * [glass]: how solid each part's veil is, 0-1. A part that is not listed is solid.
 * [greeting]: the person's own greeting; empty keeps the normal one.
 * [openPanel] opens the Look panel.
 * [publish] says which screen is on show and returns what takes it back:
 * `DisposableEffect(screen) { val undo = look.publish(screen); onDispose { undo() } }`
 */
@Immutable
data class LookChrome(
    val active: Boolean = false,
    val glass: Map<LookPart, Float> = emptyMap(),
    val logo: LookLogo = LookLogo(),
    val greeting: String = "",
    val openPanel: (LookPanelTab, LookPanelTarget) -> Unit = { _, _ -> },
    val publish: (LookScreen) -> () -> Unit = { {} },
) {
    /** The fill of a part: [solid] made see-through, or [solid] itself while the Look is off. */
    fun fill(part: LookPart, solid: Color): Color =
        if (active) solid.copy(alpha = solid.alpha * (glass[part] ?: 1f)) else solid

    /** The fill of a tab's root page. The shell already veils the page, so it is clear while the Look is on. */
    fun pageFill(solid: Color): Color = if (active) Color.Transparent else solid
}
