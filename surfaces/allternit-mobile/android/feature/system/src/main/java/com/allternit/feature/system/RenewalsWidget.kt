package com.allternit.feature.system

import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.SharedPreferences
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.glance.GlanceId
import androidx.glance.GlanceModifier
import androidx.glance.Image
import androidx.glance.ImageProvider
import androidx.glance.LocalContext
import androidx.glance.action.clickable
import androidx.glance.appwidget.GlanceAppWidget
import androidx.glance.appwidget.GlanceAppWidgetReceiver
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.appwidget.cornerRadius
import androidx.glance.appwidget.provideContent
import androidx.glance.appwidget.updateAll
import androidx.glance.background
import androidx.glance.color.ColorProvider
import androidx.glance.layout.Column
import androidx.glance.layout.Spacer
import androidx.glance.layout.fillMaxSize
import androidx.glance.layout.height
import androidx.glance.layout.padding
import androidx.glance.layout.width
import androidx.glance.text.FontWeight
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import com.allternit.core.api.ApiClients
import com.allternit.core.api.ApiConfig
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitColors
import java.time.Instant
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Request
import org.json.JSONArray
import org.json.JSONObject

/**
 * One thing that renews. The stored shape is `{ items: [{id, name, on, state, amountCents?, currency?, source}] }`; today
 * the only item is the Allternit plan, and the server sends no price for it, so no amount is stored or drawn.
 */
internal data class RenewalItem(val id: String, val name: String, val on: String?, val state: String, val source: String?)

/** What the renewals widget draws. */
internal sealed interface RenewalsContent {
    data object SignedOut : RenewalsContent

    /** Signed in, and the plan has not been read yet. Never drawn as Free. */
    data object NotLoaded : RenewalsContent

    /** No items = the Free plan. */
    data class Loaded(val items: List<RenewalItem>) : RenewalsContent
}

/** Reads the plan for the renewals widget and keeps the last real answer. One account's plan is never shown to another. */
internal object RenewalsSync {
    private const val PREFS = "allternit_renewals"
    private const val KEY_DATA = "data"
    private const val KEY_USER = "user"
    private const val KEY_SIGNED_OUT = "signed-out"
    private const val KEY_TRIED = "tried-at"

    /** [StatusSync.refresh] runs on every push, and the server asks Stripe on every plan read. */
    private const val MIN_GAP_MS = 5 * 60 * 1000L

    /** The gap while no plan has been read yet, so a failed first read is tried again soon. */
    private const val RETRY_GAP_MS = 30 * 1000L

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    /** The widget collects this: Glance keeps a session open and does not run provideGlance again on an update. */
    val content = MutableStateFlow<RenewalsContent>(RenewalsContent.NotLoaded)

    private fun prefs(context: Context): SharedPreferences = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** Puts the stored plan in [content]. */
    @Synchronized
    fun load(context: Context) {
        val p = prefs(context)
        val raw = p.getString(KEY_DATA, null)
        content.value = when {
            p.getBoolean(KEY_SIGNED_OUT, false) -> RenewalsContent.SignedOut
            raw == null -> RenewalsContent.NotLoaded
            else -> runCatching { RenewalsContent.Loaded(decode(raw)) }.getOrDefault(RenewalsContent.NotLoaded)
        }
    }

    fun refreshAsync(context: Context) {
        val app = context.applicationContext
        scope.launch { refresh(app) }
    }

    /** `GET /api/v1/billing/subscription`, only while the widget is on the home screen. A failed read keeps the last plan. */
    private suspend fun refresh(app: Context) = withContext(Dispatchers.IO) {
        if (!isPlaced(app)) return@withContext
        AllternitAuth.start(app)
        withTimeoutOrNull(6_000) { AllternitAuth.state.first { it !is AuthState.Starting } }
        val user = when (val state = AllternitAuth.state.value) {
            is AuthState.SignedIn -> state.account.userId
            AuthState.SignedOut -> {
                // Only once: clear redraws the widget, and a redraw can come back here.
                if (!prefs(app).getBoolean(KEY_SIGNED_OUT, false)) clear(app)
                return@withContext
            }
            // Offline or still finishing: keep what is there.
            else -> return@withContext
        }
        if (!begin(app, user)) return@withContext
        val url = ApiConfig().cloudBaseUrl.newBuilder().encodedPath("/api/v1/billing/subscription").build()
        val items = runCatching {
            ApiClients.okHttp(bearer = AllternitAuth.tokenProvider).newCall(Request.Builder().url(url).get().build()).execute().use { r ->
                if (r.isSuccessful) r.body?.string()?.let { planItems(JSONObject(it)) } else null
            }
        }.getOrNull() ?: return@withContext
        if (save(app, user, items)) RenewalsWidget().updateAll(app)
    }

    /** Sign-in and account change: another account's plan goes away before the new one is read. */
    fun verifyAccount(context: Context, user: String) {
        val app = context.applicationContext
        val changed = synchronized(this) {
            val p = prefs(app)
            val other = p.getBoolean(KEY_SIGNED_OUT, false) || p.getString(KEY_USER, null) != user
            if (other) {
                p.edit().clear().putString(KEY_USER, user).commit()
                load(app)
            }
            other
        }
        if (changed) scope.launch {
            RenewalsWidget().updateAll(app)
            refresh(app)
        }
    }

    /** Sign-out. Nothing is read again until [verifyAccount] sees a sign-in. */
    fun clear(context: Context) {
        val app = context.applicationContext
        synchronized(this) {
            prefs(app).edit().clear().putBoolean(KEY_SIGNED_OUT, true).commit()
            load(app)
        }
        scope.launch { RenewalsWidget().updateAll(app) }
    }

    /** True when [user]'s plan may be read now. */
    @Synchronized
    private fun begin(app: Context, user: String): Boolean {
        val p = prefs(app)
        if (p.getBoolean(KEY_SIGNED_OUT, false)) return false
        val now = System.currentTimeMillis()
        val same = p.getString(KEY_USER, null) == user
        val gap = if (p.contains(KEY_DATA)) MIN_GAP_MS else RETRY_GAP_MS
        if (same && now - p.getLong(KEY_TRIED, 0L) in 0L until gap) return false
        val edit = p.edit()
        if (!same) edit.clear().putString(KEY_USER, user)
        edit.putLong(KEY_TRIED, now).commit()
        load(app)
        return true
    }

    /** False when the person signed out or changed accounts while the plan was being read. */
    @Synchronized
    private fun save(app: Context, user: String, items: List<RenewalItem>): Boolean {
        val p = prefs(app)
        if (p.getBoolean(KEY_SIGNED_OUT, false) || p.getString(KEY_USER, null) != user) return false
        p.edit().putString(KEY_DATA, encode(items)).commit()
        load(app)
        return true
    }

    private fun isPlaced(app: Context): Boolean =
        AppWidgetManager.getInstance(app)?.getAppWidgetIds(ComponentName(app, RenewalsWidgetReceiver::class.java))?.isNotEmpty() == true

    /** Null when the answer names no plan, so it is never read as Free. */
    private fun planItems(o: JSONObject): List<RenewalItem>? {
        val planId = o.text("plan_id") ?: return null
        val status = o.text("status")
        // Same rule as BillingSubscription.isPaid.
        if (planId == "free" || status !in setOf("active", "trialing", "past_due", "unpaid")) return emptyList()
        val provider = o.text("billing_provider")
        val state = when {
            status == "unpaid" -> "unpaid"
            status == "past_due" -> "past_due"
            o.optBoolean("cancel_at_period_end", false) -> "ends"
            status == "trialing" -> "trial"
            provider == "stripe" -> "renews"
            // The server does not know whether an App Store or Google Play plan was cancelled, only how long it is paid for.
            else -> "paid"
        }
        return listOf(RenewalItem("allternit", o.text("label") ?: planId, o.text("renews_at"), state, provider))
    }

    private fun encode(items: List<RenewalItem>): String = JSONObject().put(
        "items",
        JSONArray().apply {
            items.forEach { put(JSONObject().put("id", it.id).put("name", it.name).put("on", it.on).put("state", it.state).put("source", it.source)) }
        },
    ).toString()

    private fun decode(raw: String): List<RenewalItem> {
        val items = JSONObject(raw).getJSONArray("items")
        return (0 until items.length()).map { i ->
            val o = items.getJSONObject(i)
            RenewalItem(o.getString("id"), o.getString("name"), o.text("on"), o.getString("state"), o.text("source"))
        }
    }

    private fun JSONObject.text(key: String): String? = if (isNull(key)) null else optString(key).takeIf { it.isNotBlank() }
}

/** The renewals home-screen widget: the Allternit plan and the day it renews or ends. A tap opens Settings > Billing. */
class RenewalsWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        RenewalsSync.load(context)
        RenewalsSync.refreshAsync(context)
        provideContent {
            val content by RenewalsSync.content.collectAsState()
            RenewalsWidgetBody(content)
        }
    }
}

class RenewalsWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = RenewalsWidget()
}

private val Ink = ColorProvider(day = AllternitColors.Light.textPrimary, night = AllternitColors.Dark.textPrimary)
private val Soft = ColorProvider(day = AllternitColors.Light.textSecondary, night = AllternitColors.Dark.textSecondary)
private val Surface = ColorProvider(day = AllternitColors.Light.bgPanel, night = AllternitColors.Dark.bgPanel)

@Composable
private fun RenewalsWidgetBody(content: RenewalsContent) {
    val context = LocalContext.current
    Column(
        modifier = GlanceModifier.fillMaxSize().background(Surface).cornerRadius(22.dp).padding(12.dp)
            .clickable(actionStartActivity(SystemLinks.intent(context, SystemLinks.BILLING))),
    ) {
        Image(
            provider = ImageProvider(R.drawable.widget_wordmark),
            contentDescription = "Allternit",
            modifier = GlanceModifier.height(10.dp).width(102.dp),
        )
        Spacer(GlanceModifier.height(6.dp))
        when (content) {
            RenewalsContent.SignedOut -> Message("Sign in to Allternit", "Your plan shows here.")
            RenewalsContent.NotLoaded -> Message("Your plan", "Not loaded yet. Tap to open Billing.")
            is RenewalsContent.Loaded -> {
                val plan = content.items.firstOrNull()
                if (plan == null) Message("Free plan", "Nothing to renew.") else Plan(plan)
            }
        }
    }
}

@Composable
private fun Message(title: String, detail: String) {
    Text(title, style = TextStyle(color = Ink, fontSize = 15.sp, fontWeight = FontWeight.Medium), maxLines = 2)
    Text(detail, style = TextStyle(color = Soft, fontSize = 11.sp), maxLines = 3)
}

@Composable
private fun Plan(plan: RenewalItem) {
    val name = "${plan.name} plan"
    val day = plan.on?.let(::localDay)
    val today = LocalDate.now()
    when {
        plan.state == "unpaid" -> Message(name, "Payment failed. Your plan is paused.")
        plan.state == "past_due" -> Message(name, "Payment past due.")
        day == null -> Message(name, "Active")
        // The stored day has passed and no newer answer came in.
        day < today -> Message(name, "Open Allternit to update the date.")
        else -> {
            Text(name, style = TextStyle(color = Ink, fontSize = 13.sp, fontWeight = FontWeight.Medium), maxLines = 1)
            Text(
                when (plan.state) {
                    "ends" -> "Ends"
                    "trial" -> "Free trial until"
                    "renews" -> "Renews"
                    else -> "Paid until"
                },
                style = TextStyle(color = Soft, fontSize = 11.sp), maxLines = 1,
            )
            Text(
                day.format(DateTimeFormatter.ofPattern(if (day.year == today.year) "MMM d" else "MMM d, yyyy", Locale.US)),
                style = TextStyle(color = Ink, fontSize = if (day.year == today.year) 24.sp else 16.sp, fontWeight = FontWeight.Medium), maxLines = 1,
            )
        }
    }
}

private fun localDay(raw: String): LocalDate? {
    val at = raw.toLongOrNull()?.let { Instant.ofEpochSecond(it) } ?: runCatching { OffsetDateTime.parse(raw).toInstant() }.getOrNull()
    return at?.atZone(ZoneId.systemDefault())?.toLocalDate()
}
