package com.allternit.feature.artifacts

import android.Manifest
import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Context
import android.net.Uri
import android.os.Process
import android.provider.DocumentsContract
import android.util.Base64
import android.webkit.MimeTypeMap
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.allternit.feature.chat.voice.hasMicPermission
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/*
 * What an app's own page can use on this phone: pick files, record with the microphone, and save files. The person
 * answers every time something leaves or enters the phone: the system picker for files, a question naming the site for the
 * microphone, and the system "save to" screen for downloads. No storage permission is used.
 */

/** `https://host[:port]`, or null for any other address. */
internal fun httpsOrigin(url: String?): String? {
    val uri = Uri.parse(url.orEmpty())
    val host = uri.host?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
    if (uri.scheme?.lowercase() != "https") return null
    return "https://$host" + if (uri.port == -1 || uri.port == 443) "" else ":${uri.port}"
}

/** What the system picker filters by. A page may ask by type ("image/png") or by ending (".pdf"); anything unknown means every file. */
internal fun pickerTypes(accept: List<String>, typeOf: (String) -> String?): Array<String> {
    val asked = accept.flatMap { it.split(',') }.map { it.trim().lowercase() }.filter { it.isNotEmpty() }
    val types = asked.map { if (it.startsWith(".")) typeOf(it.drop(1)) else it.takeIf { t -> '/' in t } }
    return if (types.isEmpty() || types.any { it == null }) arrayOf("*/*") else types.filterNotNull().distinct().toTypedArray()
}

internal class FileAsk(val callback: ValueCallback<Array<Uri>>, val types: Array<String>, val many: Boolean)

/** One page's use of the phone. Call [attach] when its web view is made, and [reset] when it loads a page or goes away. */
class WebAppDevice internal constructor(private val url: String) {
    internal var files by mutableStateOf<FileAsk?>(null)
    internal var picking by mutableStateOf(false)
    internal var mic by mutableStateOf<PermissionRequest?>(null)
    /** The site the person already let use the microphone while this page is open. */
    internal var micSite: String? = null
    internal var notice by mutableStateOf<String?>(null)
    internal var startMic: () -> Unit = {}
    internal var save: (String, ByteArray) -> Unit = { _, _ -> }

    internal fun answerFiles(uris: Array<Uri>?) {
        val ask = files
        files = null
        ask?.callback?.onReceiveValue(uris)
    }

    internal fun answerMic(allow: Boolean) {
        val ask = mic
        mic = null
        if (allow) ask?.grant(arrayOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE)) else ask?.deny()
    }

    fun reset() {
        answerFiles(null)
        answerMic(false)
    }

    @SuppressLint("RequiresFeature")
    fun attach(web: WebView) {
        web.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                val many = params.mode == FileChooserParams.MODE_OPEN_MULTIPLE
                if (files != null || picking || (!many && params.mode != FileChooserParams.MODE_OPEN)) return false
                files = FileAsk(callback, pickerTypes(params.acceptTypes.toList()) { MimeTypeMap.getSingleton().getMimeTypeFromExtension(it) }, many)
                return true
            }

            /** The microphone only, and only for the page itself: a frame from another site inside it is refused. */
            override fun onPermissionRequest(request: PermissionRequest) {
                val site = httpsOrigin(request.origin.toString())
                if (request.resources.toList() != listOf(PermissionRequest.RESOURCE_AUDIO_CAPTURE) || site == null || site != httpsOrigin(web.url) || mic != null) {
                    request.deny()
                    return
                }
                mic = request
                if (site == micSite) startMic()
            }

            override fun onPermissionRequestCanceled(request: PermissionRequest) { if (mic === request) mic = null }
        }
        val origins = setOfNotNull(ArtifactWeb.ORIGIN, "https://*.allternitusercontent.com", httpsOrigin(url))
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) && WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addWebMessageListener(web, "allternitDownload", origins) { view, msg, _, isMainFrame, _ ->
                if (isMainFrame) onDownload(view, LibraryJson.parse(msg.data ?: ""))
            }
            WebViewCompat.addDocumentStartJavaScript(web, "(function () { if (window.top !== window) return;\n$DOWNLOAD_HOOK\n})();", origins)
        }
        web.setDownloadListener { link, _, _, _, _ ->
            if (link.startsWith("https://")) openExternal(web.context, link)
            else notice = "This page can’t save files on this phone. Open it on Desktop or the web."
        }
    }

    private fun onDownload(view: WebView, message: kotlinx.serialization.json.JsonObject?) {
        when {
            message.str("kind") == "print" -> printPage(view.context, view, view.title?.takeIf { it.isNotBlank() } ?: "Allternit app")
            message.str("error") == "tooLarge" -> notice = "This file is too large to save on the phone. Download it on Desktop or the web."
            message.str("error") != null -> notice = "The file couldn’t be read. Try again."
            message.str("data") != null -> {
                val bytes = runCatching { Base64.decode(message.str("data"), Base64.DEFAULT) }.getOrNull()
                if (bytes == null) notice = "The file couldn’t be read. Try again." else save(safeFileName(message.str("name") ?: "download"), bytes)
            }
        }
    }
}

/** The page's [WebAppDevice], with its questions and the system screens it opens. */
@Composable
fun rememberWebAppDevice(url: String): WebAppDevice {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val device = remember { WebAppDevice(url) }

    fun picked(uris: List<Uri>) {
        device.picking = false
        val safe = uris.filter { shareable(context, it) }
        if (safe.size < uris.size) device.notice = "Some files can’t be shared from there. Save them to this phone first, then choose them."
        device.answerFiles(safe.toTypedArray().takeIf { it.isNotEmpty() })
    }
    val one = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { picked(listOfNotNull(it)) }
    val many = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { picked(it) }
    device.files?.takeIf { !device.picking }?.let { ask ->
        AlertDialog(
            onDismissRequest = { device.answerFiles(null) },
            title = { Text(if (ask.many) "Share files with this page?" else "Share one file with this page?") },
            text = { Text("The page or embedded content can read and upload what you select. Only continue if you trust it.") },
            dismissButton = { TextButton(onClick = { device.answerFiles(null) }) { Text("Cancel") } },
            confirmButton = {
                TextButton(modifier = Modifier.testTag("webAppChooseFile"), onClick = {
                    device.picking = true
                    try {
                        if (ask.many) many.launch(ask.types) else one.launch(ask.types)
                    } catch (_: ActivityNotFoundException) {
                        picked(emptyList())
                        device.notice = "This phone has no file picker."
                    }
                }) { Text(if (ask.many) "Choose files" else "Choose file") }
            },
        )
    }

    val phoneMic = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (!granted) {
            device.micSite = null
            device.notice = "The microphone is off for Allternit. Turn it on in the phone’s Settings, then try again."
        }
        device.answerMic(granted)
    }
    device.startMic = { if (hasMicPermission(context)) device.answerMic(true) else phoneMic.launch(Manifest.permission.RECORD_AUDIO) }
    device.mic?.let { ask ->
        val site = httpsOrigin(ask.origin.toString())
        if (site != device.micSite) AlertDialog(
            onDismissRequest = { device.answerMic(false) },
            title = { Text("Let this page use the microphone?") },
            text = { Text("${site?.removePrefix("https://")} can record sound until you close the page.") },
            dismissButton = { TextButton(onClick = { device.answerMic(false) }) { Text("Don’t allow") } },
            confirmButton = { TextButton(modifier = Modifier.testTag("webAppAllowMic"), onClick = { device.micSite = site; device.startMic() }) { Text("Allow") } },
        )
    }

    // Saves run one after another: a page may hand over several files at once, and only one "save to" screen can be open.
    val queue = remember { ArrayDeque<Pair<String, ByteArray>>() }
    val saveNext = remember { arrayOf<() -> Unit>({}) }
    val saver = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("*/*")) { uri ->
        val file = queue.removeFirstOrNull()
        if (uri != null && file != null) scope.launch {
            val ok = withContext(Dispatchers.IO) {
                runCatching { context.contentResolver.openOutputStream(uri)?.use { it.write(file.second) } != null }.getOrDefault(false)
            }
            if (!ok) device.notice = "The file couldn’t be saved on this phone."
        }
        saveNext[0]()
    }
    saveNext[0] = {
        queue.firstOrNull()?.let { next ->
            try {
                saver.launch(next.first)
            } catch (_: ActivityNotFoundException) {
                queue.clear()
                device.notice = "This phone has no place to save files."
            }
        }
    }
    device.save = { name, bytes ->
        queue.addLast(name to bytes)
        if (queue.size == 1) saveNext[0]()
    }

    device.notice?.let { text ->
        AlertDialog(
            onDismissRequest = { device.notice = null },
            text = { Text(text) },
            confirmButton = { TextButton(onClick = { device.notice = null }) { Text("OK") } },
        )
    }
    return device
}

/** Only a document another app offers through the system picker, never one of this app's own private files. */
private fun shareable(context: Context, uri: Uri): Boolean =
    uri.scheme == "content" && DocumentsContract.isDocumentUri(context, uri) &&
        context.packageManager.resolveContentProvider(uri.authority.orEmpty(), 0)?.applicationInfo?.uid?.let { it != Process.myUid() } == true
