package com.allternit.feature.delivery

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.provider.Telephony
import android.telephony.SmsManager
import android.telephony.SubscriptionManager
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.File
import kotlin.concurrent.thread

/**
 * Messages access: a task may send a text from this phone's own number, each one after the person read it and said
 * yes on the review screen. Off until the person turns it on here. No call can turn it on.
 */
object OwnTexts {
    private const val STORE = "own-texts-v1"
    /** Allows sending; without it the switch does nothing. */
    const val SEND = Manifest.permission.SEND_SMS
    /** Lets a task see the reply to a text it sent. */
    const val REPLIES = Manifest.permission.RECEIVE_SMS

    /** Not in a backup, so a new phone starts with it off. */
    private fun flag(context: Context) = File(context.noBackupFilesDir, "own-texts-on")

    fun isOn(context: Context): Boolean = flag(context).exists()

    fun allowed(context: Context, permission: String): Boolean = DeliverySender.permitted(context, permission)

    /** The SIM Android itself uses for texts, or null when there is none or Android asks each time. */
    fun sim(context: Context): Int? {
        val feature = if (Build.VERSION.SDK_INT >= 33) PackageManager.FEATURE_TELEPHONY_MESSAGING else PackageManager.FEATURE_TELEPHONY
        if (!context.packageManager.hasSystemFeature(feature)) return null
        return SubscriptionManager.getDefaultSmsSubscriptionId().takeIf { it != SubscriptionManager.INVALID_SUBSCRIPTION_ID }
    }

    /** The helper that links this phone to the computer is installed. */
    fun helperInstalled(context: Context): Boolean = helper(context)?.let { id ->
        runCatching { context.packageManager.getPackageInfo(id, 0) }.isSuccess
    } ?: false

    fun turnOn(context: Context) {
        val app = context.applicationContext
        runCatching { flag(app).createNewFile() }
        thread {
            // Kept notes this phone can no longer open would block every text. An old job is refused by its own end time.
            val store = DeliverySenderStore(app, STORE)
            if (runCatching { store.read() }.isFailure) runCatching { store.clear() }
            tellHelper(app)
        }
    }

    fun turnOff(context: Context) {
        val app = context.applicationContext
        val was = isOn(app)
        flag(app).delete()
        if (was) thread {
            runCatching { jobs(app).forgetPeople() }
            tellHelper(app)
        }
    }

    @Volatile private var made: OwnTextJobs? = null

    /** One for the whole app, so two calls can't write over each other. */
    @Synchronized
    internal fun jobs(context: Context): OwnTextJobs = made ?: context.applicationContext.let { app ->
        val store = DeliverySenderStore(app, STORE)
        val book = object : TextBook {
            override fun read() = store.read()
            override fun write(book: JSONObject) = store.write(book)
        }
        OwnTextJobs(book, PhoneTextSender(app), account = { account(app) }).also { made = it }
    }

    /**
     * The id of the Allternit account signed in to this app, or null. The helper's call may have started the app, so this
     * waits for the stored sign-in. Never on the main thread. Never log it.
     */
    private fun account(app: Context): String? {
        AllternitAuth.start(app)
        val state = runBlocking {
            withTimeoutOrNull(SIGN_IN_MS) { AllternitAuth.state.first { it !is AuthState.Starting } }
        }
        return (state as? AuthState.SignedIn)?.account?.userId?.takeIf { it.isNotBlank() }
    }

    private fun helper(context: Context): String? {
        val id = context.resources.getIdentifier("live_helper_package", "string", context.packageName)
        return if (id == 0) null else context.getString(id)
    }

    /** The helper tells the computer whether Messages is on. Strings match LivePhoneBridgeService. */
    private fun tellHelper(app: Context) {
        val to = helper(app) ?: return
        val conn = object : ServiceConnection {
            override fun onServiceConnected(name: ComponentName, binder: IBinder) {
                runCatching { Messenger(binder).send(Message.obtain(null, MSG_TEXTS)) }
                runCatching { app.unbindService(this) }
            }
            override fun onServiceDisconnected(name: ComponentName) {}
        }
        val bound = runCatching { app.bindService(Intent("com.allternit.phonelink.LIVE_PHONE").setPackage(to), conn, Context.BIND_AUTO_CREATE) }
        // A refused bind still has to be let go.
        if (bound.getOrDefault(false) != true) runCatching { app.unbindService(conn) }
    }

    private const val MSG_TEXTS = 5
    private const val SIGN_IN_MS = 10_000L
}

private class PhoneTextSender(private val app: Context) : TextSender {
    override fun ready() = OwnTexts.isOn(app) && OwnTexts.allowed(app, OwnTexts.SEND) && OwnTexts.sim(app) != null

    @Suppress("DEPRECATION")
    private fun manager(): SmsManager = SmsManager.getSmsManagerForSubscriptionId(OwnTexts.sim(app) ?: error("no SIM"))

    override fun split(body: String): List<String> = manager().divideMessage(body)

    @SuppressLint("MissingPermission")
    override fun hand(job: String, to: String, parts: List<String>) {
        val sent = parts.indices.mapTo(ArrayList<PendingIntent>()) { i ->
            // The address makes each part's intent its own.
            val intent = Intent(app, OwnTextSentReceiver::class.java)
                .setData(Uri.Builder().scheme("allternit-text").authority("sent").appendPath(job).appendPath("$i").build())
            PendingIntent.getBroadcast(app, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_ONE_SHOT)
        }
        manager().sendMultipartTextMessage(to, null, ArrayList(parts), sent, null)
    }
}

/** What became of one part of a text. */
class OwnTextSentReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val path = intent.data?.pathSegments.orEmpty()
        val job = path.getOrNull(0) ?: return
        val part = path.getOrNull(1)?.toIntOrNull() ?: return
        val sent = resultCode == Activity.RESULT_OK
        val pending = goAsync()
        thread { try { OwnTexts.jobs(context).part(job, part, sent) } finally { pending.finish() } }
    }
}

/** Replies to a task's text. Anything from another number is dropped here and never kept. */
class OwnTextReplyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION || !OwnTexts.isOn(context)) return
        val parts = Telephony.Sms.Intents.getMessagesFromIntent(intent) ?: return
        val raw = parts.firstOrNull()?.originatingAddress ?: return
        if (parts.any { it.originatingAddress != raw }) return
        val sim = intent.getIntExtra("android.telephony.extra.SUBSCRIPTION_INDEX", intent.getIntExtra("subscription", SubscriptionManager.INVALID_SUBSCRIPTION_ID))
        val body = parts.joinToString("") { it.messageBody.orEmpty() }
        val at = parts.first().timestampMillis
        val pending = goAsync()
        thread {
            try {
                DeliverySender.inboundNumber(context, raw, sim)?.let { OwnTexts.jobs(context).received(it, body, at) }
            } finally { pending.finish() }
        }
    }
}

/**
 * Where the Allternit helper on this phone hands over the computer's `device.messages.*` calls. The helper has the link
 * to the computer, this app has the permission to text. The two are signed in apart, so [OwnTextJobs] serves only calls
 * for the account signed in here.
 */
class OwnTextService : Service() {
    private val messenger by lazy {
        Messenger(Handler(Looper.getMainLooper()) { msg ->
            val reply = msg.replyTo
            // Only our own signing key. Messages are read on this thread, so sendingUid is the real sender.
            val ours = packageManager.checkSignatures(msg.sendingUid, android.os.Process.myUid()) == PackageManager.SIGNATURE_MATCH
            if (msg.what == MSG_CALL && reply != null && ours) {
                val method = msg.data.getString("method").orEmpty()
                val params = msg.data.getString("params").orEmpty()
                thread {
                    val answer = answer(method, params)
                    runCatching { reply.send(Message.obtain(null, MSG_ANSWER).apply { data = Bundle().apply { putString("answer", answer.toString()) } }) }
                }
            }
            true
        })
    }

    private fun answer(method: String, params: String): JSONObject = try {
        JSONObject().put("result", OwnTexts.jobs(applicationContext).handle(method, JSONObject(params)))
    } catch (e: TextRefused) {
        JSONObject().put("error", JSONObject().put("code", e.code).put("message", e.message))
    } catch (_: Exception) {
        // An error means nothing went out, and that isn't known here.
        if (method == "device.messages.send.execute") JSONObject().put("result", JSONObject().put("outcome", "unknown").put("evidence", JSONObject().put("found_outgoing", false)))
        else JSONObject().put("error", JSONObject().put("code", "internal").put("message", "This phone couldn't do that."))
    }

    override fun onBind(intent: Intent?): IBinder = messenger.binder

    companion object {
        const val MSG_CALL = 1
        const val MSG_ANSWER = 2
    }
}
