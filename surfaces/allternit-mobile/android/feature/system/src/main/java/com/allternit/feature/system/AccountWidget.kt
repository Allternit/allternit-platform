package com.allternit.feature.system

import android.content.Context
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.glance.*
import androidx.glance.action.ActionParameters
import androidx.glance.action.actionParametersOf
import androidx.glance.action.clickable
import androidx.glance.appwidget.*
import androidx.glance.appwidget.action.ActionCallback
import androidx.glance.appwidget.action.actionRunCallback
import androidx.glance.appwidget.action.actionStartActivity
import androidx.glance.layout.*
import androidx.glance.text.Text
import androidx.glance.text.TextStyle
import androidx.glance.unit.ColorProvider
import com.allternit.core.api.ApiConfig
import com.allternit.core.files.AppWidgetSecret
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.util.UUID
import java.util.concurrent.TimeUnit

private val accountId = ActionParameters.Key<String>("account-widget-id")
private val accountRevision = ActionParameters.Key<Long>("account-widget-revision")
private val transport by lazy {
    OkHttpClient.Builder().followRedirects(false).callTimeout(10, TimeUnit.SECONDS).build()
}

private suspend fun fetchAccountWidget(context: Context, target: String? = null, revision: Long = 0): JSONObject? =
    withContext(Dispatchers.IO) {
        runCatching {
            val guard = context.getSystemService(android.app.KeyguardManager::class.java)
            if (guard?.isDeviceLocked != false) return@withContext null
            val raw = AppWidgetSecret.read(context) ?: return@withContext null
            val grant = JSONObject(raw)
            val id = grant.getString("id")
            if (target != null && target != id) return@withContext null
            val path = if (target == null) "snapshot" else "actions/change"
            val url = ApiConfig().cloudBaseUrl.newBuilder().encodedPath("/api/v1/widgets/$id/$path").query(null).build()
            check(url.isHttps)
            val request = Request.Builder().url(url)
                .header("Authorization", "Bearer " + grant.getString("token"))
                .header("X-Widget-Device", grant.getString("device"))
            if (target != null) {
                request.header("Idempotency-Key", UUID.randomUUID().toString())
                request.post(JSONObject().put("state_version", revision).toString().toRequestBody("application/json".toMediaType()))
            }
            transport.newCall(request.build()).execute().use { result ->
                if (!result.isSuccessful || AppWidgetSecret.read(context) != raw) return@withContext null
                val json = JSONObject(result.body?.string() ?: return@withContext null)
                (json.optJSONObject("snapshot") ?: json).getJSONObject("summary")
            }
        }.getOrNull()
    }

class AccountWidgetAction : ActionCallback {
    override suspend fun onAction(context: Context, glanceId: GlanceId, parameters: ActionParameters) {
        val id = parameters[accountId] ?: return
        val revision = parameters[accountRevision] ?: return
        fetchAccountWidget(context, id, revision)
        AccountWidget().updateAll(context)
    }
}

class AccountWidget : GlanceAppWidget() {
    override suspend fun provideGlance(context: Context, id: GlanceId) {
        val data = fetchAccountWidget(context)
        provideContent {
            val ink = TextStyle(color = ColorProvider(Color(0xFF242424)))
            val open = if (data != null) SystemLinks.intent(context,"allternit://account-app/" + android.net.Uri.encode(data.getString("app_artifact_id")))
                else context.packageManager.getLaunchIntentForPackage(context.packageName)
            val base = GlanceModifier.fillMaxSize().background(ColorProvider(Color.White)).padding(14.dp)
            Column(modifier = if (open == null) base else base.clickable(actionStartActivity(open))) {
                if (data == null) {
                    Text("Unlock or reconnect in App settings", style = ink)
                } else {
                    Text(data.getString("name"), style = ink, maxLines = 2)
                    val kind = data.getString("kind")
                    val status = data.optString("status")
                    if (status.isNotEmpty()) Text(status, style = ink, maxLines = 1)
                    val metric = data.optJSONObject("metric")
                    if (metric != null) {
                        Text(metric.optString("display"), style = ink, maxLines = 1)
                        if (metric.has("chart")) Text(metric.optString("chart"), style = ink, maxLines = 1)
                    }
                    val lines = data.optJSONArray("lines")
                    val limit = if (LocalSize.current.height < 180.dp) 1 else 4
                    for (i in 0 until minOf(lines?.length() ?: 0, limit)) {
                        Text(lines?.optString(i).orEmpty(), style = ink, maxLines = 1)
                    }
                    if (!data.isNull("progress")) {
                        LinearProgressIndicator(progress = data.getDouble("progress").toFloat(), modifier = GlanceModifier.fillMaxWidth())
                    }
                    if (kind != "shortcut") {
                        val title = data.optString("button", "Change")
                        Button(text = title, onClick = actionRunCallback<AccountWidgetAction>(actionParametersOf(
                            accountId to data.getString("id"), accountRevision to data.getLong("state_version"))))
                    }
                }
            }
        }
    }
}

class AccountWidgetReceiver : GlanceAppWidgetReceiver() {
    override val glanceAppWidget: GlanceAppWidget = AccountWidget()
}
