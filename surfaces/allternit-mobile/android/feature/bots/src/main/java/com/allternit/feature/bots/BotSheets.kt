package com.allternit.feature.bots

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameMillis
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.drawscope.translate
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import com.allternit.feature.artifacts.parseTime
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.net.URI
import kotlin.math.PI
import kotlin.math.roundToInt
import kotlin.math.sin

// The living bot faces: a pet sheet's row for what the bot is doing (iOS BotAvatarState,
// PetSheet and SpriteAvatar; web src/lib/agents/pet-sheet.ts, keep them in step).

/** The bot store whose threads say what each bot is doing; set by the workspace shell. */
object BotLive {
    var store: BotModeStore? by mutableStateOf(null)
}

/** What a bot is doing, as far as its face shows it. */
enum class BotAvatarState {
    Idle, Working, Thinking, Waiting, Done, Error, Asleep;

    companion object {
        /** How long a finished run is celebrated, and a failed one shown. */
        const val DONE_MS = 30_000L
        const val ERROR_MS = 600_000L

        /** A question to the person first, then work in hand, then how the newest thread ended. */
        fun resolve(
            waitingThreads: Int, workingThreads: Int, working: Boolean,
            latestStatus: String?, latestAgeMs: Long, botStatus: String,
        ): BotAvatarState = when {
            waitingThreads > 0 -> Waiting
            working || workingThreads > 0 -> Working
            latestStatus == "failed" && latestAgeMs < ERROR_MS -> Error
            latestStatus == "done" && latestAgeMs < DONE_MS -> Done
            botStatus == "paused" -> Asleep
            else -> Idle
        }
    }
}

/** Pet sheets: 8 columns of 192×208 cells, one animation per row. */
object PetSheet {
    const val COLUMNS = 8

    /** PetdexV2: 11 drawn rows. Legacy layouts: older 8×9 pack and Gizzi Brawl sheets. */
    enum class Layout { PetdexV2, LegacyPack, LegacyBrawl }

    /** [ms] are frame durations (their count is the columns used); [hop]: no locomotion frames, so the character hops. */
    data class Row(val row: Int, val ms: List<Int>, val hop: Boolean = false)

    fun layout(url: String, rows: Int): Layout = when {
        rows >= 11 -> Layout.PetdexV2
        "/gizzi-brawl/" in url -> Layout.LegacyBrawl
        else -> Layout.LegacyPack
    }

    private fun uniform(n: Int, ms: Int, last: Int) = List(n) { if (it == n - 1) last else ms }

    fun row(layout: Layout, state: BotAvatarState): Row {
        val v2 = when (state) {
            BotAvatarState.Idle -> Row(0, listOf(280, 110, 110, 140, 140, 320))
            BotAvatarState.Working -> Row(7, uniform(6, 120, 220))
            BotAvatarState.Thinking -> Row(8, uniform(6, 150, 280))
            BotAvatarState.Waiting -> Row(6, uniform(6, 150, 260))
            BotAvatarState.Done -> Row(3, uniform(4, 140, 280))
            BotAvatarState.Error -> Row(5, uniform(8, 140, 240))
            BotAvatarState.Asleep -> Row(9, uniform(8, 160, 260))
        }
        if (layout == Layout.PetdexV2) return v2
        val brawl = layout == Layout.LegacyBrawl
        val legacy = when (state) {
            BotAvatarState.Idle, BotAvatarState.Working -> 0
            BotAvatarState.Thinking -> if (brawl) 5 else 1
            BotAvatarState.Waiting -> 7
            BotAvatarState.Done -> if (brawl) 2 else 8
            BotAvatarState.Error -> if (brawl) 8 else 5
            BotAvatarState.Asleep -> 6
        }
        val hop = state == BotAvatarState.Working
        return Row(legacy, uniform(COLUMNS, if (hop) 140 else v2.ms.first(), if (hop) 140 else v2.ms.last()), hop)
    }

    /** `/avatar-packs/<pack>/<id>.(webp|png|svg)` → `<id>-sheet.webp`; null for anything else (uploads), which stays a picture. */
    fun sheetUrl(portrait: String): String? {
        val uri = runCatching { URI(portrait) }.getOrNull() ?: return null
        if (uri.scheme != "https" && uri.scheme != "http") return null
        val path = uri.path?.split('/')?.filter { it.isNotEmpty() } ?: return null
        if (path.size != 3 || path[0] != "avatar-packs") return null
        val name = path[2].substringBeforeLast('.')
        val ext = path[2].substringAfterLast('.', "").lowercase()
        if (ext !in listOf("webp", "png", "svg") || name.isEmpty() || name.endsWith("-sheet")) return null
        return "${uri.scheme}://${uri.rawAuthority}/avatar-packs/${path[1]}/$name-sheet.webp"
    }

    /** Index of the frame showing [elapsed] ms into a looping row. */
    fun frame(ms: List<Int>, elapsed: Long): Int {
        val total = ms.sum()
        if (total <= 0) return 0
        var t = Math.floorMod(elapsed, total.toLong())
        ms.forEachIndexed { i, d ->
            if (t < d) return i
            t -= d
        }
        return ms.size - 1
    }

    /** A stable per-bot time offset, so a list never moves in step. */
    fun phase(seed: String): Long = (fnv1a(seed) % 60_000uL).toLong()
}

/** One state's cropped cells; [rest] is the idle resting box inside them (it sets size and place). */
internal class SheetFrames(val images: List<ImageBitmap>, val ms: List<Int>, val hop: Boolean, val rest: android.graphics.Rect) {
    val bytes: Int get() = images.sumOf { it.width * it.height * 4 }
}

/** Crops only, capped by bytes; full sheets (about 14 MB decoded) are never held. */
internal object SheetCache {
    private val http by lazy { OkHttpClient() }
    private val cache = object : LruCache<String, SheetFrames>(24 * 1024 * 1024) {
        override fun sizeOf(key: String, value: SheetFrames) = value.bytes
    }
    private val missing = java.util.Collections.synchronizedSet(mutableSetOf<String>())
    private val decoding = Semaphore(2)

    fun cached(url: String, state: BotAvatarState): SheetFrames? = cache.get("$state $url")
    fun isMissing(url: String) = url in missing

    /** Null when there is no sheet (remembered) or the load failed (tried again next time). */
    suspend fun load(url: String, state: BotAvatarState): SheetFrames? {
        cached(url, state)?.let { return it }
        if (url in missing) return null
        return decoding.withPermit {
            cached(url, state) ?: withContext(Dispatchers.IO) {
                runCatching {
                    http.newCall(Request.Builder().url(url).build()).execute().use { r ->
                        if (r.code == 404) { missing.add(url); return@use null }
                        if (!r.isSuccessful) return@use null
                        val bytes = r.body?.bytes() ?: return@use null
                        val frames = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.let { cut(it, url, state) }
                        if (frames == null) missing.add(url) else cache.put("$state $url", frames)
                        frames
                    }
                }.getOrNull()
            }
        }
    }

    /**
     * The state's row: cells are 192×208 (×k on a 2× sheet), blank cells are skipped, and every
     * frame is cut to the union of the row's drawn boxes and the idle resting box.
     */
    private fun cut(sheet: Bitmap, url: String, state: BotAvatarState): SheetFrames? {
        val k = maxOf(1, sheet.width / (PetSheet.COLUMNS * 192))
        val cellW = 192 * k
        val cellH = 208 * k
        if (sheet.width < cellW * PetSheet.COLUMNS || sheet.height < cellH) return null
        val layout = PetSheet.layout(url, sheet.height / cellH)
        val pixels = IntArray(cellW * cellH)

        fun boxes(row: PetSheet.Row): List<Pair<Int, android.graphics.Rect>> {
            if ((row.row + 1) * cellH > sheet.height) return emptyList()
            return (0 until minOf(PetSheet.COLUMNS, row.ms.size)).mapNotNull { column ->
                sheet.getPixels(pixels, 0, cellW, column * cellW, row.row * cellH, cellW, cellH)
                contentBounds(pixels, cellW, cellH)?.let { column to it }
            }
        }
        val idle = PetSheet.row(layout, BotAvatarState.Idle)
        val resting = boxes(idle)
        val rest = resting.firstOrNull()?.second ?: return null
        var row = PetSheet.row(layout, state)
        var cells = if (state == BotAvatarState.Idle) resting else boxes(row)
        if (cells.isEmpty()) { row = idle; cells = resting }
        val union = android.graphics.Rect(rest)
        cells.forEach { union.union(it.second) }
        val images = cells.map { (column, _) ->
            Bitmap.createBitmap(sheet, column * cellW + union.left, row.row * cellH + union.top, union.width(), union.height()).asImageBitmap()
        }
        val restInside = android.graphics.Rect(rest).apply { offset(-union.left, -union.top) }
        return SheetFrames(images, cells.map { row.ms[it.first] }, row.hop, restInside)
    }

    /** The box of the drawn pixels, ignoring transparent padding and, when a corner is opaque, light neutral paper (iOS contentBounds); null for a blank cell. */
    private fun contentBounds(px: IntArray, w: Int, h: Int): android.graphics.Rect? {
        val paper = intArrayOf(0, w - 1, (h - 1) * w, h * w - 1).any { (px[it] ushr 24) >= 40 }
        var left = w
        var top = h
        var right = -1
        var bottom = -1
        for (y in 0 until h) for (x in 0 until w) {
            val p = px[y * w + x]
            if ((p ushr 24) < 40) continue
            val r = (p shr 16) and 0xff
            val g = (p shr 8) and 0xff
            val b = p and 0xff
            val lo = minOf(r, g, b)
            if (paper && lo > 205 && maxOf(r, g, b) - lo < 28) continue
            if (x < left) left = x
            if (x > right) right = x
            if (y < top) top = y
            if (y > bottom) bottom = y
        }
        if (right < left || bottom < top) return null
        val pad = kotlin.math.ceil(maxOf(w, h) * 0.015).toInt()
        return android.graphics.Rect(maxOf(0, left - pad), maxOf(0, top - pad), minOf(w, right + pad + 1), minOf(h, bottom + pad + 1))
    }
}

/** What [bot] is doing now, from its threads and record. Re-read when a "done" or "failed" has run its time. */
@Composable
internal fun rememberBotAvatarState(bot: BotRecord, working: Boolean): BotAvatarState {
    val mine = BotLive.store?.threads.orEmpty().filter { it.botId == bot.id }
    val latest = mine.maxByOrNull { it.lastActivityAt }
    val at = parseTime(latest?.lastActivityAt)
    var now by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(latest?.id, latest?.status, at) {
        now = System.currentTimeMillis()
        val window = when (latest?.status) {
            "done" -> BotAvatarState.DONE_MS
            "failed" -> BotAvatarState.ERROR_MS
            else -> return@LaunchedEffect
        }
        val left = at + window - now
        if (left > 0) { delay(left + 500); now = System.currentTimeMillis() }
    }
    return BotAvatarState.resolve(
        waitingThreads = mine.count { it.group == "waiting" },
        workingThreads = mine.count { it.group == "working" },
        working = working, latestStatus = latest?.status,
        latestAgeMs = if (at > 0) now - at else Long.MAX_VALUE, botStatus = bot.status,
    )
}

/**
 * A sheet's row for [state], still under Reduce Motion and paused off screen. [fallback] draws
 * until the sheet loads, and for good when there is none.
 */
@Composable
internal fun SheetFace(url: String, state: BotAvatarState, seed: String, size: Dp, modifier: Modifier = Modifier, fallback: @Composable () -> Unit) {
    // Keeps the last row on screen while the next one loads.
    val loaded by key(url) { produceState(SheetCache.cached(url, state), state) { SheetCache.load(url, state)?.let { value = it } } }
    val frames = loaded
    if (frames == null) {
        fallback()
        return
    }
    val reduce = rememberReduceMotion()
    var visible by remember { mutableStateOf(true) }
    var time by remember { mutableLongStateOf(0L) }
    var index by remember(frames) { mutableStateOf(0) }
    val phase = remember(seed) { PetSheet.phase(seed) }
    val moving = !reduce && visible && (frames.images.size > 1 || frames.hop)
    LaunchedEffect(frames, moving) {
        while (moving) withFrameMillis { ms ->
            index = PetSheet.frame(frames.ms, ms + phase)
            if (frames.hop) time = ms + phase
        }
    }
    Canvas(
        modifier.size(size).onGloballyPositioned { val b = it.boundsInWindow(); visible = b.width > 0f && b.height > 0f },
    ) {
        val image = frames.images[if (reduce) 0 else index.coerceIn(0, frames.images.size - 1)]
        val box = this.size.width
        val rest = frames.rest
        // The resting frame fills 88% of the box, centred; the row is drawn around it, shrunk only if it would leave the box.
        val k = minOf(box * 0.88f / maxOf(rest.width(), rest.height(), 1), box / image.width, box / image.height)
        val width = image.width * k
        val height = image.height * k
        val x = ((box - rest.width() * k) / 2 - rest.left * k).coerceIn(0f, maxOf(0f, box - width))
        val y = ((box - rest.height() * k) / 2 - rest.top * k).coerceIn(0f, maxOf(0f, box - height))
        var lift = 0f
        var sx = 1f
        var sy = 1f
        if (frames.hop && !reduce) {
            // One hop every 420 ms (web petHopAt).
            val p = (time % 420) / 420f
            lift = (sin(p * PI) * 0.1).toFloat()
            val squash = if (p < 0.12f) 1 - p / 0.12f else if (p > 0.88f) (p - 0.88f) / 0.12f else 0f
            sx = 1 + squash * 0.1f
            sy = 1 - squash * 0.1f + (1 - squash) * lift * 0.4f
        }
        translate(top = -lift * box) {
            scale(sx, sy, pivot = androidx.compose.ui.geometry.Offset(box / 2, this.size.height)) {
                drawImage(image, dstOffset = IntOffset(x.roundToInt(), y.roundToInt()), dstSize = IntSize(width.roundToInt(), height.roundToInt()))
            }
        }
    }
}
