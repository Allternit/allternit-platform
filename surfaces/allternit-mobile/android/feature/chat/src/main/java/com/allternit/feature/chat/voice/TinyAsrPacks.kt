package com.allternit.feature.chat.voice

import android.content.Context
import android.net.ConnectivityManager
import android.util.Log
import java.io.File
import kotlin.concurrent.thread

/** What a speech language's download is doing, for a settings row. */
sealed interface SpeechPackState {
    data object Missing : SpeechPackState
    /** Holding for Wi-Fi: the person has not allowed mobile data. */
    data object Waiting : SpeechPackState
    data class Downloading(val percent: Int) : SpeechPackState
    data object Ready : SpeechPackState
    data class Failed(val message: String) : SpeechPackState
}

/**
 * Everything one TinyASR language pack needs on this phone: TinyASR's own voice detector (`tinyasr-base`), the
 * detector that cuts turns in a conversation (a different file with the same name, so it has its own folder), and the
 * pack itself. The first two are shared by all packs.
 */
class TinyAsrPack internal constructor(val catalog: SpeechCatalog.TinyAsr.Pack) {
    private val model = VoicePackManager(gzipPack("tinyasr-${catalog.id}", catalog.model))
    private val parts = listOf(base, turnVad, model)
    private var worker: Thread? = null
    private var wanted = false
    /** Counts [pause] calls, so a download that was paused and picked again goes on instead of ending. */
    private var pauses = 0

    val id: String get() = catalog.id
    val totalBytes: Long get() = parts.sumOf { it.pack.totalBytes }

    /** What removing this pack frees; the shared detectors are not counted. */
    fun bytesOnDisk(context: Context): Long = model.bytesOnDisk(context)

    fun isInstalled(context: Context): Boolean = parts.all { it.isInstalled(context) }

    fun modelPath(context: Context): String = File(model.root(context), catalog.model.file).path

    /** Compose state: reads follow the downloads. */
    val state: SpeechPackState
        get() {
            val states = parts.map { it.state }
            return when {
                states.all { it is VoicePackState.Ready } -> SpeechPackState.Ready
                states.any { it is VoicePackState.Failed } -> SpeechPackState.Failed(states.filterIsInstance<VoicePackState.Failed>().first().message)
                parts.any { it.waitingForNetwork } -> SpeechPackState.Waiting
                states.any { it is VoicePackState.Downloading } -> SpeechPackState.Downloading(percent())
                else -> SpeechPackState.Missing
            }
        }

    private fun percent(): Int {
        val done = parts.sumOf { part ->
            val share = when (val s = part.state) {
                is VoicePackState.Ready -> 1.0
                is VoicePackState.Downloading -> s.progress
                is VoicePackState.Paused -> s.progress
                else -> 0.0
            }
            share * part.pack.totalBytes
        }
        return (done * 100 / totalBytes).toInt().coerceIn(0, 100)
    }

    /** Re-reads the disk. */
    fun refresh(context: Context) = parts.forEach { it.refresh(context) }

    /** Starts or resumes the download in the background; waits for Wi-Fi unless the person allowed mobile data for this pack. */
    internal fun install(context: Context) {
        val app = context.applicationContext
        val metered = VoicePrefs.speechOnMobileData(id) == true
        // Also takes back what another pack was allowed: the detectors are shared.
        parts.forEach { it.allowMetered(metered) }
        synchronized(this) {
            wanted = true
            if (worker != null || isInstalled(app)) return
            worker = thread(name = "speech-pack-${catalog.id}", isDaemon = true) { work(app, metered) }
        }
    }

    /** Stops the download and keeps what arrived. */
    fun pause() {
        synchronized(this) { if (worker == null) return; wanted = false; pauses++ }
        model.pause()
    }

    private fun work(app: Context, metered: Boolean) {
        while (true) {
            val before = synchronized(this) { pauses }
            val ok = runCatching { parts.all { part -> synchronized(this) { wanted } && part.installBlocking(app, cellular = metered) } }
                .onFailure { Log.w("TinyAsr", "pack download failed", it) }.getOrDefault(false)
            synchronized(this) {
                if (ok || !wanted || pauses == before) { worker = null; return }
            }
        }
    }

    /** A download runs or waits for its network. */
    internal val isWorking: Boolean get() = synchronized(this) { worker != null }

    /**
     * Frees the pack's space. It stays off this phone until the person picks it again ([TinyAsrPacks.download]). The
     * shared detectors go with the last pack.
     */
    fun remove(context: Context) {
        val app = context.applicationContext
        VoicePrefs.setSpeechRemoved(app, id, true)
        pause()
        thread(name = "speech-pack-remove", isDaemon = true) {
            TinyAsrEngine.release(this)
            model.remove(app)
            if (!TinyAsrPacks.othersNeedShared(app, this)) { base.remove(app); turnVad.remove(app) }
        }
    }

    /** Drops the file the recognizer refused: the shared detector when that is the damaged one, else the pack. */
    internal fun discard(context: Context, detector: Boolean) { (if (detector) base else model).remove(context) }

    companion object {
        private val base = VoicePackManager(gzipPack("tinyasr-base", SpeechCatalog.TinyAsr.base.single()))
        private val turnVad = VoicePackManager(VoicePack("vad", listOf(VoicePack.vad), listOf("silero_vad.onnx"), meteredNeedsConsent = true))

        fun vadPath(context: Context): String = File(base.root(context), SpeechCatalog.TinyAsr.base.single().file).path
        fun turnVadPath(context: Context): String = File(turnVad.root(context), "silero_vad.onnx").path

        private fun gzipPack(dir: String, f: SpeechCatalog.TinyAsr.ModelFile) = VoicePack(
            dir, listOf(VoicePackFile(f.asset, f.sha256, f.bytes, mirrorPath = f.asset, upstream = f.upstream, unpacked = f.file)),
            listOf(f.file), meteredNeedsConsent = true,
        )
    }
}

/** The speech language downloads of this phone. */
object TinyAsrPacks {
    private val packs = SpeechCatalog.TinyAsr.packs.associate { it.id to lazy { TinyAsrPack(it) } }

    /** Every pack there is, on this phone or not. */
    fun all(): List<TinyAsrPack> = packs.values.map { it.value }

    fun of(choice: TinyAsr.Choice): TinyAsrPack = packs.getValue(choice.pack.id).value

    /** The pack of the chosen speech language, or null when none covers it. */
    fun current(): TinyAsrPack? = TinyAsr.current()?.let { of(it) }

    /** Another pack is on the phone, or on its way. */
    internal fun othersNeedShared(context: Context, pack: TinyAsrPack): Boolean =
        all().any { it !== pack && (it.isWorking || it.isInstalled(context)) }

    /** The person asked for the chosen language: get it, also when they removed it before. */
    fun download(context: Context) {
        current()?.let { VoicePrefs.setSpeechRemoved(context, it.id, false) }
        prepare(context)
    }

    /** Gets the chosen language's pack onto the phone by itself, unless the person removed it. Safe to call often. */
    fun prepare(context: Context) {
        if (!TinyAsr.enabled) return
        VoicePrefs.load(context)
        val pack = current()
        packs.values.forEach { if (it.isInitialized() && it.value !== pack) it.value.pause() }
        if (pack == null || TinyAsrEngine.refused(pack)) return
        if (pack.isInstalled(context)) pack.refresh(context) else if (!VoicePrefs.isSpeechRemoved(pack.id)) pack.install(context)
    }

    /**
     * Ask "download over mobile data?" now: the chosen language needs it, and this pack was never asked about. [again]
     * is for a person who picked the language: they are asked even if they chose to wait before.
     */
    fun mustAskAboutMobileData(context: Context, again: Boolean = false): Boolean {
        if (!TinyAsr.enabled) return false
        VoicePrefs.load(context)
        val pack = current() ?: return false
        val answer = VoicePrefs.speechOnMobileData(pack.id)
        if (answer == true || (answer == false && !again) || VoicePrefs.isSpeechRemoved(pack.id)) return false
        return !pack.isInstalled(context) && network(context) == Network.Metered
    }

    /** Languages that can be switched to without a download, one entry per recognizer language. */
    fun installedLanguages(context: Context): List<SpeechLanguage> =
        SpeechLanguage.available.mapNotNull { l -> TinyAsr.resolve(l.tag)?.takeIf { of(it).isInstalled(context) }?.let { it.code to l } }
            .distinctBy { it.first }.map { it.second }

    internal enum class Network { None, Metered, Free }

    internal fun network(context: Context): Network {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return Network.Free
        return if (cm.activeNetwork == null) Network.None else if (cm.isActiveNetworkMetered) Network.Metered else Network.Free
    }
}
