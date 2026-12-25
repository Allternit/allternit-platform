package com.allternit.feature.shell.look

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.CustomizeRequest
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/** A screen and the name it goes by. */
internal data class NamedScreen(val screen: LookScreen, val title: String)

/** Which screen is on show: the latest one a page published, else the shell's own page. */
internal class LookScreens {
    private class Entry(val screen: LookScreen)

    private val published = mutableStateListOf<Entry>()
    /** The shell's page, under anything a page publishes itself. */
    var base: LookScreen by mutableStateOf(LookScreen(LookSurface.Home, "view:home"))
    var baseTitle: String by mutableStateOf("Home")
    val current: LookScreen get() = published.lastOrNull()?.screen ?: base
    /** The screen Settings was opened over, while Settings is on show: Customize there is about that one. */
    var behind: NamedScreen? by mutableStateOf(null)
    val front: NamedScreen get() = behind ?: NamedScreen(current, baseTitle)

    /** Returns what takes the screen back. */
    fun publish(screen: LookScreen): () -> Unit {
        val entry = Entry(screen)
        published.add(entry)
        return { published.remove(entry) }
    }
}

/** The one Look of this process: the store, its sync, the screen on show and the Customize sheet. */
internal class LookRuntime private constructor(context: Context) {
    private val app = context.applicationContext
    private val oldPrefs = app.getSharedPreferences("allternit_shell", Context.MODE_PRIVATE)
    private var legacy: Map<String, *> by mutableStateOf(readLegacy())
    // SharedPreferences keeps only a weak reference, so this one has to stay.
    private val legacyListener = SharedPreferences.OnSharedPreferenceChangeListener { _, key ->
        if (key == null || key.startsWith(LegacyLook.PREFIX)) legacy = readLegacy()
    }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    val store = LookStore(
        disk = object : LookDisk {
            private val prefs = app.getSharedPreferences("allternit_look", Context.MODE_PRIVATE)
            override fun read(): String? = prefs.getString("look", null)
            override fun write(text: String?) { prefs.edit().putString("look", text).apply() }
        },
        photos = LookPhotoFiles(File(app.noBackupFilesDir, "look-photos")),
        legacy = { legacy },
    )
    val sync = LookSync(store, scope)
    val screens = LookScreens()

    /** Set while the Customize sheet is open. */
    var customize: CustomizeRequest? by mutableStateOf(null)
    val openCustomize: (CustomizeRequest) -> Unit = { customize = it }
    val publish: (LookScreen) -> () -> Unit = screens::publish

    init {
        oldPrefs.registerOnSharedPreferenceChangeListener(legacyListener)
        store.onEdit = sync::edited
        // Before the first frame, so the look does not appear a moment late.
        personId(AllternitAuth.state.value)?.let(store::setUser)
    }

    private fun readLegacy(): Map<String, *> = oldPrefs.all.filterKeys { it.startsWith(LegacyLook.PREFIX) }
    /** Blank while Clerk is still loading the person. */
    private fun personId(state: AuthState): String? = (state as? AuthState.SignedIn)?.account?.userId?.takeIf { it.isNotBlank() }

    private var started = false

    /** Follow sign-in for the life of the process. The first sync comes from the app being in front (LookHost). */
    fun start() {
        if (started) return
        started = true
        scope.launch {
            AllternitAuth.state.collectLatest { state ->
                when (state) {
                    is AuthState.SignedIn -> personId(state)?.let(::setUser)
                    AuthState.SignedOut -> {
                        // Signing out wipes the look here, so a signed-out moment while the session loads must not count.
                        delay(SIGNED_OUT_FOR_REAL_MS)
                        setUser(null)
                    }
                    else -> Unit
                }
            }
        }
    }

    private fun setUser(id: String?) {
        if (store.user == LookStore.User.Known(id)) return
        store.setUser(id)
        sync.userChanged()
    }

    companion object {
        private const val SIGNED_OUT_FOR_REAL_MS = 1_500L

        @Volatile
        private var instance: LookRuntime? = null

        fun get(context: Context): LookRuntime = instance ?: synchronized(this) { instance ?: LookRuntime(context).also { instance = it } }
    }
}
