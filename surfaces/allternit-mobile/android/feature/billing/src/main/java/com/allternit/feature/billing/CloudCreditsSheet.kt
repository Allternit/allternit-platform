package com.allternit.feature.billing

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.semantics.contentDescription
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.style.TextAlign
import android.content.Intent
import android.net.Uri
import android.provider.Settings
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** iOS CloudCreditsCopy (no web copy: the Play app has no web purchase link). */
object CloudCreditsCopy {
    const val TITLE_REQUIRED = "Allternit Cloud models need credits"
    const val TITLE_EXHAUSTED = "Your Cloud credits are used up"
    const val BODY_STORE = "Free accounts don't include Cloud usage. Credits work on all your devices. Plans and API keys you connect still work without credits."
    const val LINE_REQUIRED = "Free accounts don't include Cloud usage."
    const val LINE_EXHAUSTED = "Plans and API keys you connect still work without credits."
    const val PLAN = "Choose a plan"
    const val PLAN_NOTE = "Plus includes monthly credits."
    const val NOT_NOW = "Not now"
    const val OK = "OK"

    fun title(reason: String?): String = OpenModelsCopy.title(reason) ?: if (reason == "credits_exhausted") TITLE_EXHAUSTED else TITLE_REQUIRED
    fun line(reason: String?): String = OpenModelsCopy.message(reason) ?: if (reason == "credits_exhausted") LINE_EXHAUSTED else LINE_REQUIRED

    fun priceLine(model: String?, input: Double?, output: Double?): String? {
        if (model == null || input == null || output == null) return null
        return "$model: ${money(input)} per 1M input, ${money(output)} per 1M output"
    }

    private fun money(v: Double) = String.format(java.util.Locale.US, "$%.2f", v)

    /**
     * The reason in a relayed error, or null when it is not a credits error (iOS CloudCreditsGate.reason(inRelayedError:)).
     * The cloud answers 402 `credits_required` / `credits_exhausted`.
     */
    fun reason(text: String?): String? {
        val t = text?.lowercase()?.takeIf { it.isNotBlank() } ?: return null
        OpenModelsCopy.reason(t)?.let { return it }
        if ("credits_exhausted" in t || "credits are used up" in t) return "credits_exhausted"
        if ("credits_required" in t || "need credits" in t || "needs credits" in t || "payment required" in t || Regex("""\b402\b""").containsMatchIn(t)) {
            return "credits_required"
        }
        return null
    }
}

/** iOS CloudCreditsGate: a Cloud model the account can't run yet opens the credits sheet; null when it is open to them. */
object CloudCreditsGate {
    fun lockedRequest(modelName: String?, catalogProvider: String?, inputPer1mUsd: Double?, outputPer1mUsd: Double?): CloudCreditsRequest? {
        val e = AccountPlan.credits?.cloudModels ?: return null
        if (!e.isLocked(catalogProvider)) return null
        return CloudCreditsRequest(e.reason, modelName, inputPer1mUsd, outputPer1mUsd)
    }
}

/** What the sheet is about (iOS CloudCreditsRequest). */
data class CloudCreditsRequest(
    val reason: String?,
    val modelName: String? = null,
    val inputPer1mUsd: Double? = null,
    val outputPer1mUsd: Double? = null,
)

/** A pack or plan sold on allternit.com (the web catalog, not Play's). */
internal data class HostedOffer(val kind: StoreKind, val id: String, val label: String, val priceUsd: Double, val creditsUsd: Double)

private sealed interface BuyPhase {
    data object Idle : BuyPhase
    data class Preparing(val offer: HostedOffer) : BuyPhase
    data class Waiting(val offer: HostedOffer) : BuyPhase
    data class Done(val line: String) : BuyPhase
}

/** The page the hosted checkout returns to (an allowed return host; the app detects the change by polling). */
private const val RETURN_URL = "https://m.allternit.com/billing"

private fun usd(v: Double): String = if (v % 1.0 == 0.0) "$" + v.toInt() else String.format(java.util.Locale.US, "$%.2f", v)

private suspend fun loadHostedOffers(): List<HostedOffer> {
    val packs = (StoreBillingClient.get("billing/packs") as? StoreResult.Ok)?.value as? kotlinx.serialization.json.JsonObject
    val plans = (StoreBillingClient.get("billing/plans") as? StoreResult.Ok)?.value as? kotlinx.serialization.json.JsonObject
    val packItems = packs.list("packs").mapNotNull { raw ->
        val o = (raw["pack"] as? kotlinx.serialization.json.JsonObject) ?: raw
        val id = o.str("id") ?: return@mapNotNull null
        HostedOffer(StoreKind.Pack, id, o.str("label") ?: id, o.num("price_usd") ?: return@mapNotNull null, o.num("credits_usd") ?: 0.0)
    }
    val planItems = plans.list("plans").mapNotNull { raw ->
        val o = (raw["plan"] as? kotlinx.serialization.json.JsonObject) ?: raw
        val id = o.str("id") ?: return@mapNotNull null
        if (id == "free") return@mapNotNull null
        HostedOffer(StoreKind.Plan, id, o.str("label") ?: id, o.num("price_usd") ?: return@mapNotNull null, o.num("monthly_credits_usd") ?: 0.0)
    }
    return packItems + planItems
}

/** A plan's price and monthly credits as the API lists them (billing/plans), for the Billing member card's back. */
data class HostedPlanInfo(val priceUsd: Double, val monthlyCreditsUsd: Double)

suspend fun hostedPlanInfo(planId: String): HostedPlanInfo? =
    loadHostedOffers().firstOrNull { it.kind == StoreKind.Plan && it.id == planId }?.let { HostedPlanInfo(it.priceUsd, it.creditsUsd) }

/** POST the hosted checkout (packs) or subscribe (plans) as the signed-in user; the URL to open, or null. */
private suspend fun hostedCheckoutUrl(offer: HostedOffer): String? {
    val body = buildJsonObject {
        if (offer.kind == StoreKind.Pack) put("pack_id", offer.id) else put("plan_id", offer.id)
        put("ui_mode", "hosted")
    }
    val path = (if (offer.kind == StoreKind.Pack) "billing/checkout" else "billing/subscribe") + "?return_url=" + Uri.encode(RETURN_URL)
    val r = StoreBillingClient.post(path, body) as? StoreResult.Ok ?: return null
    return (r.value as? kotlinx.serialization.json.JsonObject).str("checkout_url")
}

private fun reduceMotion(context: android.content.Context): Boolean =
    runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)

/** Five coins stacked; [fill] (0..1) says how many are lit. Static when [fill] does not animate. */
@Composable
private fun CoinStackMeter(fill: Float) {
    val c = AllternitTheme.colors
    val on = c.textPrimary
    val off = c.borderSubtle
    Canvas(Modifier.width(56.dp).height(46.dp).semantics { contentDescription = "Credit balance meter" }) {
        val coins = 5
        val coinH = 6.dp.toPx()
        val gap = 2.dp.toPx()
        for (i in 0 until coins) {
            val lit = fill * coins - i
            val a = lit.coerceIn(0f, 1f)
            val y = size.height - (i + 1) * (coinH + gap) + gap
            val w = size.width - (if (i % 2 == 0) 0f else 4.dp.toPx())
            drawRoundRect(off, Offset((size.width - w) / 2, y), Size(w, coinH), CornerRadius(coinH / 2))
            if (a > 0f) drawRoundRect(on.copy(alpha = a), Offset((size.width - w) / 2, y), Size(w, coinH), CornerRadius(coinH / 2))
        }
    }
}

/**
 * iOS CloudCreditsSheet: a Cloud model needs credits. Packs and plans render natively from the web catalog; a tap
 * prepares a hosted Stripe checkout as the signed-in user and opens it in a Custom Tab. The sheet polls the balance and
 * plan every 2 s (10 min max); on a change it brings the app forward, fills the meter and says what was added.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CloudCreditsSheet(request: CloudCreditsRequest, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    var offers by remember { mutableStateOf<List<HostedOffer>?>(null) }
    var phase by remember { mutableStateOf<BuyPhase>(BuyPhase.Idle) }
    var error by remember { mutableStateOf<String?>(null) }
    var baseCredits by remember { mutableStateOf(0.0) }
    var basePlan by remember { mutableStateOf<String?>(null) }
    val signedIn = AllternitAuth.state.value is AuthState.SignedIn
    val still = remember { reduceMotion(context) }
    val meter = remember { Animatable(0f) }

    LaunchedEffect(Unit) {
        AccountPlan.load()
        baseCredits = AccountPlan.credits?.balanceUsd ?: 0.0
        basePlan = AccountPlan.subscription?.planId
        meter.snapTo(((AccountPlan.credits?.balanceUsd ?: 0.0) / 100.0).toFloat().coerceIn(0f, 1f))
        offers = loadHostedOffers()
    }

    // Poll while the checkout is open: every 2 s, 10 min at most.
    val waiting = phase as? BuyPhase.Waiting
    LaunchedEffect(waiting?.offer) {
        val offer = waiting?.offer ?: return@LaunchedEffect
        val deadline = System.currentTimeMillis() + 10 * 60_000L
        while (System.currentTimeMillis() < deadline) {
            delay(2_000)
            val credits = StoreBillingClient.credits()
            val sub = StoreBillingClient.subscription()
            val creditsUp = credits != null && credits.balanceUsd > baseCredits + 0.0001
            val planChanged = offer.kind == StoreKind.Plan && sub != null && sub.isPaid && sub.planId != basePlan
            if (creditsUp || planChanged) {
                // Close the Custom Tab by bringing the app forward.
                context.packageManager.getLaunchIntentForPackage(context.packageName)?.let {
                    runCatching { context.startActivity(it.addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT or Intent.FLAG_ACTIVITY_SINGLE_TOP)) }
                }
                AccountPlan.refresh()
                val target = ((credits?.balanceUsd ?: baseCredits) / 100.0).toFloat().coerceIn(0f, 1f)
                if (still) meter.snapTo(target) else meter.animateTo(target, tween(700))
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                phase = BuyPhase.Done(
                    if (planChanged) "You're on ${sub?.label ?: offer.label}"
                    else "${usd((credits?.balanceUsd ?: baseCredits) - baseCredits)} credits added",
                )
                return@LaunchedEffect
            }
        }
        phase = BuyPhase.Idle
    }

    fun buy(offer: HostedOffer) {
        if (!signedIn) { error = "Sign in to buy credits."; return }
        error = null
        phase = BuyPhase.Preparing(offer)
        scope.launch {
            val url = hostedCheckoutUrl(offer)
            if (url == null) {
                phase = BuyPhase.Idle
                error = "Couldn't start checkout. Try again."
                return@launch
            }
            baseCredits = StoreBillingClient.credits()?.balanceUsd ?: baseCredits
            basePlan = StoreBillingClient.subscription()?.planId ?: basePlan
            phase = BuyPhase.Waiting(offer)
            runCatching { CustomTabsIntent.Builder().setShowTitle(true).build().launchUrl(context, Uri.parse(url)) }
                .onFailure { openStoreLink(context, url) }
        }
    }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.fillNeutral) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp).padding(top = 4.dp, bottom = 12.dp)
                .testTag("cloudCreditsSheet"),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)).padding(18.dp),
                verticalArrangement = Arrangement.spacedBy(14.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                CoinStackMeter(meter.value)
                Text(
                    (phase as? BuyPhase.Done)?.line ?: CloudCreditsCopy.title(request.reason),
                    color = c.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center,
                    modifier = Modifier.semantics { heading() },
                )
                if (phase !is BuyPhase.Done) {
                    Text(OpenModelsCopy.message(request.reason) ?: CloudCreditsCopy.BODY_STORE, color = c.textSecondary, fontSize = 15.sp, textAlign = TextAlign.Center)
                    CloudCreditsCopy.priceLine(request.modelName, request.inputPer1mUsd, request.outputPer1mUsd)?.let {
                        Text(it, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                    }
                }
            }
            val list = offers
            val p = phase
            when {
                p is BuyPhase.Done -> PrimaryButton("Done", "cloudCreditsDone", onClick = onDismiss)
                p is BuyPhase.Preparing -> StatusRow("Preparing checkout\u2026", spinner = true)
                p is BuyPhase.Waiting -> {
                    StatusRow("Waiting for checkout to finish\u2026", spinner = true)
                    GhostButton("Back", "cloudCreditsBack") { phase = BuyPhase.Idle }
                }
                list == null -> StatusRow("Loading\u2026", spinner = true)
                list.isEmpty() -> {
                    Text(CloudCreditsCopy.line(request.reason), color = c.textSecondary, fontSize = 15.sp)
                    PrimaryButton(CloudCreditsCopy.OK, "cloudCreditsOk", onClick = onDismiss)
                }
                else -> {
                    val packs = list.filter { it.kind == StoreKind.Pack }
                    val plans = list.filter { it.kind == StoreKind.Plan }
                    var picked by remember(list) { mutableStateOf(packs.firstOrNull() ?: plans.firstOrNull()) }
                    if (packs.isNotEmpty()) {
                        Text("Credit packs", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                        OfferRows(packs, picked) { picked = it }
                    }
                    if (plans.isNotEmpty() && PlayPurchases.planPurchaseAllowed(AccountPlan.subscription)) {
                        Text(CloudCreditsCopy.PLAN, color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                        OfferRows(plans, picked) { picked = it }
                        Text(CloudCreditsCopy.PLAN_NOTE, color = c.textTertiary, fontSize = 12.sp)
                    }
                    error?.let { Text(it, color = c.textPrimary, fontSize = 13.sp) }
                    picked?.let { o ->
                        PrimaryButton(if (o.kind == StoreKind.Pack) "Buy ${o.label} for ${usd(o.priceUsd)}" else "Get ${o.label} for ${usd(o.priceUsd)}/mo", "cloudCreditsBuy") { buy(o) }
                    }
                    Text("Secure checkout by Stripe", color = c.textTertiary, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth())
                    GhostButton(CloudCreditsCopy.NOT_NOW, "cloudCreditsNotNow", onClick = onDismiss)
                }
            }
        }
    }
}

@Composable
private fun StatusRow(text: String, spinner: Boolean) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
        if (spinner) CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = c.textSecondary)
        Text(text, color = c.textSecondary, fontSize = 15.sp, modifier = Modifier.padding(start = 10.dp))
    }
}

@Composable
private fun OfferRows(items: List<HostedOffer>, picked: HostedOffer?, onPick: (HostedOffer) -> Unit) {
    val c = AllternitTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        for (o in items) {
            val on = picked?.kind == o.kind && picked.id == o.id
            Row(
                Modifier.fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).background(c.bgPrimary)
                    .border(if (on) 2.dp else 1.dp, if (on) c.textPrimary else c.borderSubtle, RoundedCornerShape(12.dp))
                    .testTag("creditsOffer_${o.id}").clickable { onPick(o) }.padding(horizontal = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(o.label, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                Text(if (o.kind == StoreKind.Pack) usd(o.priceUsd) else usd(o.priceUsd) + "/mo", color = c.textSecondary, fontSize = 14.sp)
            }
        }
    }
}
