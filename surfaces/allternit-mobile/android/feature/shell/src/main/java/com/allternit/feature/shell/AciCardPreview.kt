package com.allternit.feature.shell

import android.graphics.SurfaceTexture
import android.media.MediaPlayer
import android.view.Surface
import android.view.TextureView
import androidx.annotation.DrawableRes
import androidx.annotation.RawRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.lazy.LazyListLayoutInfo
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import com.allternit.core.design.AllternitColors
import com.allternit.core.design.AllternitTheme

/*
 * ACI rail Big card previews (Shell IA 3A1, M11 hybrid play policy; web AciCardPreview.tsx #1713). The card shows the
 * view's hero poster while the drawer list scrolls; the muted loop plays once the list has been still for
 * [ACI_CARD_STILL_MS], only for cards at least a quarter on screen and only while the drawer is open and the app is in
 * front; a tap opens the view (no hover on a phone). Animations off (animator duration scale 0) = poster only. The
 * light / graphite asset follows the theme. The player is released as soon as the card stops playing or leaves the
 * screen. Assets are the web's public/aci-previews hero loops (allternit-ai #1688), bundled as
 * res/raw/aci_preview_<view>_<theme>.mp4 and res/drawable-nodpi/aci_preview_<view>_<theme>.png (480x300, 16:10).
 */

/** How long the drawer list must be still before the in-view cards play (web STILL_MS). */
internal const val ACI_CARD_STILL_MS = 150L

/** A card plays when at least this share of its row is on screen (web IntersectionObserver threshold). */
private const val ON_SCREEN_SHARE = 0.25f

/** The previews' aspect ratio (480x300). */
internal const val ACI_CARD_PREVIEW_RATIO = 16f / 10f

private class AciPreviewAsset(@DrawableRes val posterLight: Int, @DrawableRes val posterGraphite: Int, @RawRes val loopLight: Int, @RawRes val loopGraphite: Int)

/** One entry per ACI view (AciViews.ids). Automation's files are named "automate", as on the web. */
private val ACI_PREVIEW_ASSETS: Map<String, AciPreviewAsset> = mapOf(
    "browser" to AciPreviewAsset(R.drawable.aci_preview_browser_light, R.drawable.aci_preview_browser_graphite, R.raw.aci_preview_browser_light, R.raw.aci_preview_browser_graphite),
    "computers" to AciPreviewAsset(R.drawable.aci_preview_computers_light, R.drawable.aci_preview_computers_graphite, R.raw.aci_preview_computers_light, R.raw.aci_preview_computers_graphite),
    "projects" to AciPreviewAsset(R.drawable.aci_preview_projects_light, R.drawable.aci_preview_projects_graphite, R.raw.aci_preview_projects_light, R.raw.aci_preview_projects_graphite),
    "artifacts" to AciPreviewAsset(R.drawable.aci_preview_artifacts_light, R.drawable.aci_preview_artifacts_graphite, R.raw.aci_preview_artifacts_light, R.raw.aci_preview_artifacts_graphite),
    "automation" to AciPreviewAsset(R.drawable.aci_preview_automate_light, R.drawable.aci_preview_automate_graphite, R.raw.aci_preview_automate_light, R.raw.aci_preview_automate_graphite),
    "catalog" to AciPreviewAsset(R.drawable.aci_preview_catalog_light, R.drawable.aci_preview_catalog_graphite, R.raw.aci_preview_catalog_light, R.raw.aci_preview_catalog_graphite),
    "files" to AciPreviewAsset(R.drawable.aci_preview_files_light, R.drawable.aci_preview_files_graphite, R.raw.aci_preview_files_light, R.raw.aci_preview_files_graphite),
    "freeweights" to AciPreviewAsset(R.drawable.aci_preview_freeweights_light, R.drawable.aci_preview_freeweights_graphite, R.raw.aci_preview_freeweights_light, R.raw.aci_preview_freeweights_graphite),
    "extensions" to AciPreviewAsset(R.drawable.aci_preview_extensions_light, R.drawable.aci_preview_extensions_graphite, R.raw.aci_preview_extensions_light, R.raw.aci_preview_extensions_graphite),
    "teach" to AciPreviewAsset(R.drawable.aci_preview_teach_light, R.drawable.aci_preview_teach_graphite, R.raw.aci_preview_teach_light, R.raw.aci_preview_teach_graphite),
    "meetings" to AciPreviewAsset(R.drawable.aci_preview_meetings_light, R.drawable.aci_preview_meetings_graphite, R.raw.aci_preview_meetings_light, R.raw.aci_preview_meetings_graphite),
    "phones" to AciPreviewAsset(R.drawable.aci_preview_phones_light, R.drawable.aci_preview_phones_graphite, R.raw.aci_preview_phones_light, R.raw.aci_preview_phones_graphite),
)

/** True when [id] has a hero preview (all 12 ACI views do; a new view without one keeps the plain card). */
internal fun hasAciCardPreview(id: String): Boolean = id in ACI_PREVIEW_ASSETS

/** The keys of the list rows at least [ON_SCREEN_SHARE] on screen (read inside derivedStateOf). */
internal fun aciRowsOnScreen(info: LazyListLayoutInfo): Set<Any> {
    val top = info.viewportStartOffset
    val bottom = info.viewportEndOffset
    return info.visibleItemsInfo.filter { item ->
        val shown = minOf(item.offset + item.size, bottom) - maxOf(item.offset, top)
        item.size > 0 && shown >= item.size * ON_SCREEN_SHARE
    }.mapTo(HashSet()) { it.key }
}

/** True while the screen's lifecycle is resumed (the app is in front): nothing plays behind another app. */
@Composable
private fun rememberResumed(): Boolean {
    val owner = androidx.lifecycle.compose.LocalLifecycleOwner.current
    var resumed by remember(owner) { mutableStateOf(owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) }
    DisposableEffect(owner) {
        val obs = LifecycleEventObserver { _, _ -> resumed = owner.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) }
        owner.lifecycle.addObserver(obs)
        onDispose { owner.lifecycle.removeObserver(obs) }
    }
    return resumed
}

/**
 * A Big card's preview: the poster, with the muted loop on top while [play]. The caller decides [play] (drawer open,
 * list still, card on screen, animations on). The poster stays on top until the loop's first frame, so a card never
 * flashes empty. Decorative: the card carries the label.
 */
@Composable
internal fun AciCardPreview(id: String, play: Boolean, modifier: Modifier = Modifier) {
    val asset = ACI_PREVIEW_ASSETS[id] ?: return
    val c = AllternitTheme.colors
    val graphite = c == AllternitColors.Dark
    val poster = if (graphite) asset.posterGraphite else asset.posterLight
    val loop = if (graphite) asset.loopGraphite else asset.loopLight
    val resumed = rememberResumed()
    Box(modifier.clipToBounds().background(c.fillNeutral)) {
        var firstFrame by remember(loop, play) { mutableStateOf(false) }
        if (play && resumed) {
            key(loop) {
                AndroidView(
                    factory = { ctx -> TextureView(ctx).apply { surfaceTextureListener = AciLoopPlayer(ctx, loop) { firstFrame = true } } },
                    onRelease = { view -> (view.surfaceTextureListener as? AciLoopPlayer)?.release() },
                    modifier = Modifier.matchParentSize(),
                )
            }
        }
        if (!(play && resumed && firstFrame)) {
            Image(painterResource(poster), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.matchParentSize())
        }
    }
}

/**
 * A muted, looping MediaPlayer on a TextureView (a TextureView, not VideoView's SurfaceView, so the card's rounded clip
 * applies and nothing punches through while the drawer slides). Released when the surface goes or the card stops.
 */
private class AciLoopPlayer(
    private val context: android.content.Context,
    @RawRes private val loop: Int,
    private val onFirstFrame: () -> Unit,
) : TextureView.SurfaceTextureListener {
    private var player: MediaPlayer? = null
    private var surface: Surface? = null

    override fun onSurfaceTextureAvailable(texture: SurfaceTexture, width: Int, height: Int) {
        release()
        val s = Surface(texture)
        surface = s
        player = runCatching {
            MediaPlayer().apply {
                context.resources.openRawResourceFd(loop).use { setDataSource(it) }
                setSurface(s)
                isLooping = true
                setVolume(0f, 0f)
                setOnInfoListener { _, what, _ ->
                    if (what == MediaPlayer.MEDIA_INFO_VIDEO_RENDERING_START) onFirstFrame()
                    false
                }
                // A failed decode keeps the poster (the first-frame flag never sets).
                setOnErrorListener { _, _, _ -> true }
                setOnPreparedListener { it.start() }
                prepareAsync()
            }
        }.getOrNull()
    }

    override fun onSurfaceTextureSizeChanged(texture: SurfaceTexture, width: Int, height: Int) = Unit

    override fun onSurfaceTextureDestroyed(texture: SurfaceTexture): Boolean {
        release()
        return true
    }

    override fun onSurfaceTextureUpdated(texture: SurfaceTexture) = Unit

    fun release() {
        player?.let { p -> runCatching { p.setSurface(null) }; p.release() }
        player = null
        surface?.release()
        surface = null
    }
}
