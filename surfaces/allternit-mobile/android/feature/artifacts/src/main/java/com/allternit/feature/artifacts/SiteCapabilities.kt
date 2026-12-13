package com.allternit.feature.artifacts

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import java.util.concurrent.TimeUnit
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import okhttp3.OkHttpClient

internal data class SiteCapability(
    val id: String, val title: String, val description: String,
    val requires: List<String>, val operations: List<String>, val example: String,
)

// A malformed catalog must never turn into an empty list of requirements.
internal fun decodeSiteCapabilities(root: JsonElement): List<SiteCapability> {
    fun text(value: JsonElement?): String {
        require(value is JsonPrimitive && value.isString && value.content.isNotBlank())
        return value.content
    }
    fun array(value: JsonElement?): JsonArray = requireNotNull(value as? JsonArray)
    val rows = array((root as? JsonObject)?.get("capabilities")).map { item ->
        require(item is JsonObject)
        SiteCapability(
            text(item["id"]), text(item["title"]), text(item["description"]),
            array(item["requires"]).map(::text), array(item["operations"]).map(::text), text(item["example"]),
        )
    }
    require(rows.distinctBy { it.id }.size == rows.size)
    return rows
}

// Public discovery never uses LibraryNet's bearer interceptor.
private val catalogClient by lazy { OkHttpClient.Builder().callTimeout(20, TimeUnit.SECONDS).build() }

@Composable
fun SiteCapabilitiesButton() {
    var open by remember { mutableStateOf(false) }
    TextButton(onClick = { open = true }, modifier = Modifier.testTag("siteCapabilities")) {
        Text("Public site capabilities", color = AllternitTheme.colors.textPrimary)
    }
    if (open) SiteCapabilitiesSheet { open = false }
}

@Composable
private fun SiteCapabilitiesSheet(close: () -> Unit) {
    val colors = AllternitTheme.colors
    val clipboard = LocalClipboardManager.current
    val browser = LocalUriHandler.current
    var attempt by remember { mutableStateOf(0) }
    var rows by remember { mutableStateOf<List<SiteCapability>?>(null) }
    var failed by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf<String?>(null) }
    var copyFailure by remember { mutableStateOf<String?>(null) }
    var browserFailed by remember { mutableStateOf(false) }
    LaunchedEffect(attempt) {
        failed = false
        val url = LibraryNet.config.cloudBaseUrl.newBuilder()
            .encodedPath("/api/v2/public/site-capabilities").query(null).build()
        val result = ApiCall.executeJson(catalogClient, ApiCall.request("GET", url, null))
        rows = if (result is ApiResult.Ok) runCatching { decodeSiteCapabilities(result.value) }.getOrNull() else null
        failed = rows == null
    }
    LibrarySheet("Site capabilities", "siteCatalog", close, trailing = LibrarySheetAction("Done", onClick = close)) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("Copy an example into your HTML. Access stays off until the owner connects and enables the capability in Make App.", color = colors.textSecondary)
            TextButton(onClick = { browserFailed = runCatching { browser.openUri("${ArtifactWeb.ORIGIN}/?view=library") }.isFailure }) {
                Text("Open Artifacts in the workspace", color = colors.textPrimary)
            }
            if (browserFailed) Text("Visit ${ArtifactWeb.ORIGIN} in your browser.", color = colors.textSecondary)
            Text("Sign in and open your HTML artifact in Artifacts → Make App.", color = colors.textSecondary)
            when {
                failed -> {
                    Text("Couldn’t load the catalog. Check your connection.", color = colors.textSecondary)
                    TextButton(onClick = { attempt++ }) { Text("Try again", color = colors.textPrimary) }
                }
                rows == null -> Text("Loading capabilities…", color = colors.textSecondary)
                rows.isNullOrEmpty() -> Text("No public site capabilities are available.", color = colors.textSecondary)
                else -> rows.orEmpty().forEach { row ->
                    Text("${row.title} · ${row.id}", fontWeight = FontWeight.SemiBold, color = colors.textPrimary)
                    Text(row.description, color = colors.textPrimary)
                    Text("Requires: " + row.requires.joinToString().ifEmpty { "none listed" }, color = colors.textSecondary)
                    Text("Service operations: " + row.operations.joinToString().ifEmpty { "none" }, color = colors.textSecondary)
                    SelectionContainer { Text(row.example, fontFamily = FontFamily.Monospace, color = colors.textPrimary) }
                    TextButton(onClick = {
                        val success = runCatching { clipboard.setText(AnnotatedString(row.example)) }.isSuccess
                        copied = if (success) row.id else null
                        copyFailure = if (success) null else row.id
                    }) { Text(if (copied == row.id) "Copied" else "Copy example", color = colors.textPrimary) }
                    if (copyFailure == row.id) Text("Select the example above to copy it manually.", color = colors.textSecondary)
                }
            }
        }
    }
}
