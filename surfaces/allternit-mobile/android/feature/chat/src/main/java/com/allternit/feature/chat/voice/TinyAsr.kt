package com.allternit.feature.chat.voice

import android.annotation.SuppressLint
import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.icu.util.ULocale
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.speech.SpeechRecognizer
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.feature.chat.BuildConfig
import com.allternit.tinyasr.TinyAsrException
import com.allternit.tinyasr.TinyAsrModels
import com.allternit.tinyasr.TinyAsrSession
import com.allternit.tinyasr.TinyAsrVad
import com.k2fsa.sherpa.onnx.Vad
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import java.util.Locale
import kotlin.concurrent.thread
import kotlin.math.sqrt

/*
 * TinyASR on Android (services/voice/tinyasr-ffi), for dictation and for the listening side of a conversation. Both run
 * a live session, so words show while the person talks. Nothing here runs until the Speech catalog's `light` selection
 * is "tinyasr" (BuildConfig.LIGHT_STT), nor on phones the library isn't built for (it has arm64-v8a and x86_64).
 */

private const val TAG = "TinyAsr"

object TinyAsr {
    /** TinyASR is this app's recognizer and its native library loads on this phone. */
    val enabled: Boolean by lazy { BuildConfig.LIGHT_STT == "tinyasr" && runCatching { System.loadLibrary("tinyasr_ffi") }.isSuccess }

    /** A language pack and the recognizer's own code in it. Codes are not locale tags ("no-Bokmål"): keep them strings. */
    class Choice(val pack: SpeechCatalog.TinyAsr.Pack, val code: String)

    /** The chosen speech language, else the phone's. toLanguageTag(), not getLanguage(), which still says "iw" and "in". */
    fun current(): Choice? = resolve(VoicePrefs.locale().toLanguageTag())

    /**
     * services/voice/spec/API.md, "TinyASR contract": a locale is reduced by the longest alias, else to its base code.
     * So "ar-EG" is Arabic, not the Egyptian variant, which is only for a person who asks for it. Null means no pack
     * has the language, or it is ambiguous ("ku"): say so, never listen in another language.
     */
    fun resolve(tag: String): Choice? {
        val t = tag.trim().replace('_', '-')
        val code = alias(t) ?: baseCode(t)
        val id = packId(code) ?: packId(baseCode(code)) ?: return null
        val pack = SpeechCatalog.TinyAsr.packs.firstOrNull { it.id == id } ?: return null
        val listed = pack.languages.firstOrNull { it.equals(code, ignoreCase = true) }
            ?: pack.languages.firstOrNull { baseCode(it).equals(code, ignoreCase = true) }
            ?: return null
        return Choice(pack, listed)
    }

    private fun alias(tag: String): String? {
        var prefix = tag
        while (true) {
            SpeechCatalog.TinyAsr.languageAliases.entries.firstOrNull { it.key.equals(prefix, ignoreCase = true) }?.let { return it.value }
            val cut = prefix.lastIndexOf('-')
            if (cut < 0) return null
            prefix = prefix.substring(0, cut)
        }
    }

    private fun packId(code: String): String? = SpeechCatalog.TinyAsr.languagePack.entries.firstOrNull { it.key.equals(code, ignoreCase = true) }?.value

    private fun baseCode(code: String): String = code.split('-', '_').first()

    /** The languages of every pack beyond the eight [SpeechLanguage] always had, each named in itself. */
    internal fun moreLanguages(): List<SpeechLanguage> {
        val known = setOf("en", "es", "fr", "de", "it", "pt", "ja")
        return SpeechCatalog.TinyAsr.languagePack.keys.filter { it !in known }.flatMap { code ->
            when (code) {
                "zh" -> listOf(SpeechLanguage("zh-CN", "中文（简体）"), SpeechLanguage("zh-TW", "中文（繁體）"))
                "no" -> listOf(SpeechLanguage("nb-NO", "Norsk bokmål"), SpeechLanguage("nn-NO", "Norsk nynorsk"))
                "ku-Kurmanji" -> listOf(SpeechLanguage("kmr-TR", "Kurmancî"))
                "ku-Sorani" -> listOf(SpeechLanguage("ckb-IQ", "کوردیی ناوەندی"))
                else -> {
                    // The phone's own recognizer wants a region too: "hi" is "hi-IN".
                    val region = ULocale.addLikelySubtags(ULocale.forLanguageTag(code)).country
                    listOf(SpeechLanguage(if (region.isEmpty()) code else "$code-$region", languageName(code)))
                }
            }
        }
    }

    /** "Français": a language's own name for itself. */
    fun languageName(tag: String): String {
        val locale = Locale.forLanguageTag(tag)
        return locale.getDisplayLanguage(locale).replaceFirstChar { it.titlecase(locale) }
    }

    /** The name of the chosen speech language, for a line of text. */
    fun currentName(): String = languageName(VoicePrefs.locale().toLanguageTag())
}

/**
 * The words of one live session (events in tinyasr_ffi.h): "commit" adds final words, "partial" replaces the ones that
 * may still change.
 */
internal class LiveWords {
    @Serializable private class Event(val type: String, val words: List<Word> = emptyList(), val open: List<Word> = emptyList(), val tail: List<Word> = emptyList())
    @Serializable private class Word(val text: String, val join: Boolean = false)

    private val settled = StringBuilder()
    private var changing = emptyList<Word>()

    val text: String get() = StringBuilder(settled).also { add(it, changing) }.toString()

    fun apply(events: String) {
        if (events == "[]") return
        for (e in json.decodeFromString<List<Event>>(events)) when (e.type) {
            "commit" -> { add(settled, e.words); changing = emptyList() }
            "partial" -> changing = e.open + e.tail
        }
    }

    private fun add(to: StringBuilder, words: List<Word>) = words.forEach { w ->
        if (to.isNotEmpty() && !w.join) to.append(' ')
        to.append(w.text)
    }

    private companion object { val json = Json { ignoreUnknownKeys = true } }
}

/** The one loaded language pack (about 110 MB in memory). Its handle never leaves this lock, so it is closed once. */
internal object TinyAsrEngine {
    private var models: TinyAsrModels? = null
    private var loaded: String? = null
    private var callbacksRegistered = false
    private val refused = java.util.Collections.synchronizedSet(HashSet<String>())

    /** The recognizer rejected this pack's files since the app started: use something else, and don't download in a loop. */
    fun refused(pack: TinyAsrPack): Boolean = pack.id in refused

    /** A new live session; the caller closes it. Loads the pack first, so never call it on the main thread. */
    @Synchronized
    fun open(context: Context, choice: TinyAsr.Choice): TinyAsrSession {
        val app = context.applicationContext
        val pack = TinyAsrPacks.of(choice)
        val path = pack.modelPath(app)
        if (loaded != path) {
            release()
            models = try {
                TinyAsrModels(path, TinyAsrPack.vadPath(app), 2)
            } catch (e: TinyAsrException) {
                if (e.status == TinyAsrException.LOAD_FAILED) {
                    refused.add(pack.id)
                    pack.discard(app, detector = runCatching { TinyAsrVad(TinyAsrPack.vadPath(app)).close() }.isFailure)
                }
                throw e
            }
            loaded = path
            registerTrim(app)
        }
        val session = checkNotNull(models).newSession(choice.code, 0, slow(app))
        // The pack is checked, loaded and listening: for English that is when Moonshine is no longer needed.
        if ("en" in choice.pack.languages) retireMoonshine(app)
        return session
    }

    /** Sessions keep their own hold on the pack, so one that is running goes on. */
    @Synchronized
    fun release() {
        models?.close()
        models = null
        loaded = null
    }

    /** The same, if [pack] is the loaded one. */
    @Synchronized
    fun release(pack: TinyAsrPack) { if (loaded?.contains("/tinyasr-${pack.id}/") == true) release() }

    private fun retireMoonshine(app: Context) {
        val old = VoicePackManager.listening
        if (!old.root(app).exists()) return
        LocalModels.releaseRecognizer()
        old.remove(app)
    }

    private fun slow(app: Context): Boolean =
        Runtime.getRuntime().availableProcessors() <= 4 || app.getSystemService(ActivityManager::class.java)?.isLowRamDevice == true

    private fun registerTrim(app: Context) {
        if (callbacksRegistered) return
        callbacksRegistered = true
        app.registerComponentCallbacks(object : ComponentCallbacks2 {
            override fun onTrimMemory(level: Int) {
                @Suppress("DEPRECATION")
                if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW) thread(isDaemon = true) { release() }
            }
            override fun onConfigurationChanged(newConfig: Configuration) {}
            @Deprecated("Deprecated in Java")
            override fun onLowMemory() { thread(isDaemon = true) { release() } }
        })
    }
}

/**
 * One listen on a TinyASR live session. Downloads the language first when it isn't on the phone ([status] says how
 * far). Dictation ends on [stop], or 2.5 s after the last new word; [conversation] ends by [LocalListener]'s turn rule.
 * One worker thread owns the microphone, the detector and the session, and closes them.
 */
class TinyAsrListener(private val context: Context, choice: TinyAsr.Choice, private val conversation: Boolean) : VoiceListener {
    override var transcript by mutableStateOf("")
        private set
    override var isRecording by mutableStateOf(false)
        private set
    override var isFinishing by mutableStateOf(false)
        private set
    override var errorMessage by mutableStateOf<String?>(null)
    override var micLevel by mutableFloatStateOf(0f)
        private set
    override var status by mutableStateOf<String?>(null)
        private set
    override var onStopped: (() -> Unit)? = null

    private val main = Handler(Looper.getMainLooper())
    @Volatile private var language = choice
    @Volatile private var capturing = false
    @Volatile private var stopping = false
    /** Goes up when a listen ends; a worker whose number is old stops and changes nothing. */
    @Volatile private var session = 0

    override fun start() {
        if (isRecording) return
        errorMessage = null
        transcript = ""
        if (!hasMicPermission(context)) {
            errorMessage = "Microphone access is off. Enable it in Settings to dictate messages."
            return
        }
        val mine = ++session
        capturing = false
        stopping = false
        isRecording = true
        thread(name = "tinyasr-listen", isDaemon = true) {
            try {
                if (ready(mine)) listen(mine)
            } catch (t: Throwable) {
                Log.w(TAG, "listening failed", t)
                fail(mine, if (t is TinyAsrException && t.status == TinyAsrException.LOAD_FAILED) "The ${TinyAsr.languageName(baseTag())} download was damaged. Try again."
                    else "On-device listening stopped. Try again.")
            }
        }
    }

    override fun stop() {
        if (!isRecording || isFinishing) return
        // A conversation's turn ends by itself; stop() there means mute, hang up or an interruption.
        if (conversation || !capturing) { cancel(); return }
        isFinishing = true
        stopping = true
        micLevel = 0f
    }

    override fun cancel() {
        session++
        end()
    }

    /** Goes on in another language that is already on the phone. What was said so far stays. */
    fun switchTo(next: TinyAsr.Choice) { language = next }

    private fun end() {
        status = null
        micLevel = 0f
        isFinishing = false
        if (isRecording) {
            isRecording = false
            onStopped?.invoke()
        }
    }

    private fun live(mine: Int) = session == mine

    private fun post(mine: Int, change: () -> Unit) { main.post { if (live(mine)) change() } }

    private fun fail(mine: Int, message: String) = post(mine) {
        session++
        errorMessage = message
        end()
    }

    private fun baseTag() = language.code.substringBefore('_').substringBefore('-')

    /** Waits for the language's download; false when the listen ended or failed meanwhile. */
    private fun ready(mine: Int): Boolean {
        val pack = TinyAsrPacks.of(language)
        if (pack.isInstalled(context)) return true
        val name = TinyAsr.currentName()
        val size = VoicePackManager.megabytes(pack.totalBytes)
        if (VoicePrefs.isSpeechRemoved(pack.id)) {
            fail(mine, "You removed $name speech. Download it again in Settings › Speech ($size).")
            return false
        }
        when (TinyAsrPacks.network(context)) {
            TinyAsrPacks.Network.None -> { fail(mine, "Connect once to get $name. It's a $size download. After that, dictation works offline."); return false }
            TinyAsrPacks.Network.Metered -> if (VoicePrefs.speechOnMobileData(pack.id) != true) {
                fail(mine, "$name speech is waiting for Wi-Fi ($size). You can allow mobile data in Settings › Speech.")
                return false
            }
            TinyAsrPacks.Network.Free -> {}
        }
        pack.install(context)
        while (live(mine) && !pack.isInstalled(context)) {
            post(mine) {
                when (val s = pack.state) {
                    is SpeechPackState.Downloading -> status = "Getting $name speech… ${s.percent}%"
                    is SpeechPackState.Waiting -> status = "Waiting for Wi-Fi to get $name speech…"
                    else -> status = status ?: "Getting $name speech…"
                }
            }
            Thread.sleep(300)
            if (!pack.isWorking && !pack.isInstalled(context)) {
                // Posted after the pack's own state change, so it is there to read.
                post(mine) { fail(mine, (pack.state as? SpeechPackState.Failed)?.message ?: "The $name download stopped. Try again.") }
                return false
            }
        }
        post(mine) { status = null }
        return live(mine)
    }

    @SuppressLint("MissingPermission")
    private fun listen(mine: Int) {
        val min = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        // 8 s of room: what is said while a pack loads, or while a slow phone catches up, is kept.
        // VOICE_COMMUNICATION turns on the echo canceller, so a reply still playing isn't heard as the person.
        val source = if (conversation) MediaRecorder.AudioSource.VOICE_COMMUNICATION else MediaRecorder.AudioSource.VOICE_RECOGNITION
        val rec = runCatching {
            AudioRecord(source, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(min, RATE * 2 * 8))
        }.getOrNull()
        if (rec == null || rec.state != AudioRecord.STATE_INITIALIZED) { rec?.release(); return fail(mine, "The microphone could not start.") }
        var asr: TinyAsrSession? = null
        var vad: Vad? = null
        try {
            rec.startRecording()
            capturing = true
            if (conversation) vad = LocalModels.newVad(TinyAsrPack.turnVadPath(context))
            var spoken = language
            asr = TinyAsrEngine.open(context, spoken)
            val before = StringBuilder()
            var words = LiveWords()
            var shown = ""
            fun show() {
                val now = listOf(before.toString(), words.text).filter { it.isNotEmpty() }.joinToString(" ")
                if (now != shown) { shown = now; post(mine) { transcript = now } }
            }

            val pcm = ShortArray(WINDOW)
            val window = FloatArray(WINDOW)
            var samples = 0L
            var changedAt = 0L
            var inSpeech = false
            var heard = false
            var segmentEnd = 0L
            while (live(mine)) {
                // After stop() only what the microphone already holds is read, then the loop ends.
                val last = stopping
                if (last) runCatching { rec.stop() }
                var filled = 0
                while (filled < WINDOW) {
                    val n = rec.read(pcm, filled, WINDOW - filled, if (last) AudioRecord.READ_NON_BLOCKING else AudioRecord.READ_BLOCKING)
                    if (n < 0 && !last) return fail(mine, "The microphone stopped.")
                    if (n <= 0) break
                    filled += n
                }
                if (filled == 0) { if (last) break else continue }
                var sum = 0.0
                for (i in 0 until filled) { val f = pcm[i] / 32768f; window[i] = f; sum += f * f }
                samples += filled
                if (!last) {
                    val level = (sqrt(sum / filled) * 6).toFloat().coerceIn(0f, 1f)
                    post(mine) { if (!isFinishing) micLevel = level }
                }

                val next = language
                if (next !== spoken) {
                    words.apply(asr!!.finish())
                    asr.close()
                    asr = null
                    show()
                    before.setLength(0)
                    before.append(shown)
                    words = LiveWords()
                    spoken = next
                    asr = TinyAsrEngine.open(context, spoken)
                }
                val had = shown
                words.apply(asr!!.push(window, 0, filled))
                show()
                if (shown != had) changedAt = samples
                if (last) continue

                val v = vad
                if (v == null) {
                    if (ms(samples - changedAt) >= if (shown.isEmpty()) NOTHING_SAID_MS else DICTATION_SILENCE_MS) break
                    continue
                }
                if (filled < WINDOW) continue
                v.acceptWaveform(window.copyOf())
                inSpeech = v.isSpeechDetected()
                if (inSpeech) heard = true
                while (!v.empty()) { v.pop(); segmentEnd = samples }
                val silent = ms(samples - segmentEnd)
                if (shown.isNotEmpty() && segmentEnd > 0 && !inSpeech && silent >= LocalListener.TURN_SILENCE_MS - LocalListener.VAD_SILENCE_MS) break
                if (!heard && ms(samples) >= 10_000) break
                if (heard && shown.isEmpty() && !inSpeech && silent >= 3_000) break
            }
            if (!live(mine)) return
            post(mine) { isFinishing = true; micLevel = 0f }
            runCatching { rec.stop() }
            words.apply(asr!!.finish())
            show()
        } finally {
            runCatching { rec.stop() }
            rec.release()
            vad?.release()
            asr?.close()
        }
        post(mine) { session++; end() }
    }

    private fun ms(n: Long) = n * 1000 / RATE

    private companion object {
        const val RATE = LocalListener.SAMPLE_RATE
        const val WINDOW = LocalListener.WINDOW
        /** As the phone's own recognizer is asked to do (Dictation). */
        const val DICTATION_SILENCE_MS = 2_500
        const val NOTHING_SAID_MS = 6_500
    }
}

/**
 * Who listens, decided at each [start] so a download that finished in between counts:
 *  1. TinyASR, when the speech language is on the phone;
 *  2. with "Automatic", the phone's own recognizer while it downloads;
 *  3. for English, Moonshine if an earlier version of the app installed it;
 *  4. TinyASR once its download is done.
 * A language TinyASR doesn't have goes to the phone's recognizer, in that language, or gets a plain error.
 */
class SpeechListener(private val context: Context, private val conversation: Boolean) : VoiceListener {
    private var active by mutableStateOf<VoiceListener?>(null)
    private var ownError by mutableStateOf<String?>(null)
    /** The phone's recognizer failed in this language: try the next in line. */
    private var phoneFailedFor: String? = null

    override val transcript: String get() = active?.transcript.orEmpty()
    override val isRecording: Boolean get() = active?.isRecording == true
    override val isFinishing: Boolean get() = active?.isFinishing == true
    override val micLevel: Float get() = active?.micLevel ?: 0f
    override val status: String? get() = active?.status
    override var errorMessage: String?
        get() = ownError ?: active?.errorMessage
        set(value) { ownError = value; if (value == null) active?.errorMessage = null }
    override var onStopped: (() -> Unit)? = null

    /** The Moonshine listener, which keeps a phrase it could not transcribe for a retry. */
    val moonshine: LocalListener? get() = active as? LocalListener

    /** The language can be changed without stopping. */
    val canSwitchLanguage: Boolean get() = (active as? TinyAsrListener)?.let { it.isRecording && !it.isFinishing && it.status == null } == true

    override fun start() {
        if (isRecording) return
        VoicePrefs.load(context)
        ownError = null
        val tag = VoicePrefs.locale().toLanguageTag()
        val next = pick(tag) ?: return
        next.onStopped = {
            if (next is Dictation) phoneFailedFor = if (next.errorMessage != null) tag else null
            onStopped?.invoke()
        }
        active = next
        next.start()
    }

    override fun stop() { active?.stop() }
    override fun cancel() { active?.cancel() }

    fun switchLanguage(to: SpeechLanguage) {
        val next = TinyAsr.resolve(to.tag) ?: return
        // Keep "English (UK)" when English is picked again.
        if (next.code == TinyAsr.current()?.code) return
        VoicePrefs.setLanguage(context, to)
        (active as? TinyAsrListener)?.switchTo(next)
    }

    private fun pick(tag: String): VoiceListener? {
        val automatic = VoicePrefs.listening == VoicePrefs.LISTENING_AUTOMATIC
        val phone = automatic && Build.VERSION.SDK_INT >= 31 &&
            runCatching { SpeechRecognizer.isOnDeviceRecognitionAvailable(context) }.getOrDefault(false)
        val choice = TinyAsr.resolve(tag)
        if (choice == null) {
            if (phone) return Dictation(context, onDevice = true)
            ownError = "${TinyAsr.languageName(tag)} speech doesn't work on this phone yet. Pick another language in Settings › Speech."
            return null
        }
        // Turn taking needs the sherpa-onnx detector.
        val able = !conversation || DeviceVoice.linked
        val pack = TinyAsrPacks.of(choice)
        val refused = TinyAsrEngine.refused(pack)
        if (able && !refused && pack.isInstalled(context)) return TinyAsrListener(context, choice, conversation)
        TinyAsrPacks.prepare(context)
        if (phone && phoneFailedFor != tag) return Dictation(context, onDevice = true)
        if (choice.code == "en" && DeviceVoice.linked && VoicePackManager.listening.isInstalled(context)) return LocalListener(context, draft = !conversation)
        if (able && !refused) return TinyAsrListener(context, choice, conversation)
        ownError = "On-device listening couldn't start on this phone."
        return null
    }
}
