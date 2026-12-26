package com.allternit.feature.office.company

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Xml
import com.tom_roush.pdfbox.android.PDFBoxResourceLoader
import com.tom_roush.pdfbox.pdmodel.PDDocument
import com.tom_roush.pdfbox.text.PDFTextStripper
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.InputStream
import java.util.Locale
import java.util.zip.ZipInputStream
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.xmlpull.v1.XmlPullParser

/** The words of a picked file. Pictures, sound and video are not read. */
internal object CompanyFiles {
    private const val MAX_FILE = 25 * 1024 * 1024
    private const val MAX_UNPACKED = 40 * 1024 * 1024
    private val PLAIN = setOf(
        "txt", "text", "md", "markdown", "csv", "tsv", "json", "xml", "yaml", "yml", "html", "htm", "css", "js", "jsx", "ts", "tsx", "py", "rb", "go", "rs", "java", "kt", "swift", "c", "h", "cpp", "cs", "php", "sql", "sh", "toml", "ini", "log", "rtf",
    )

    fun nameOf(context: Context, uri: Uri): String {
        val shown = runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull()
        return shown?.takeIf { it.isNotBlank() } ?: uri.lastPathSegment?.substringAfterLast('/') ?: "File"
    }

    /** Null when the file has no words this app can read. */
    suspend fun textOf(context: Context, uri: Uri, name: String): String? = withContext(Dispatchers.IO) {
        runCatching {
            val bytes = context.contentResolver.openInputStream(uri)?.use { limited(it, MAX_FILE) } ?: return@runCatching null
            val type = context.contentResolver.getType(uri).orEmpty()
            when (name.substringAfterLast('.', "").lowercase(Locale.ROOT)) {
                "pdf" -> pdf(context, bytes)
                "docx" -> office(bytes) { it == "word/document.xml" }
                "pptx" -> office(bytes) { it.startsWith("ppt/slides/slide") && it.endsWith(".xml") }
                "xlsx" -> sheet(bytes)
                in PLAIN -> bytes.toString(Charsets.UTF_8)
                else -> when {
                    type == "application/pdf" -> pdf(context, bytes)
                    type.startsWith("text/") -> bytes.toString(Charsets.UTF_8)
                    else -> null
                }
            }?.trim()?.takeIf { it.isNotEmpty() }
        }.getOrNull()
    }

    /** Null past [max], so a huge file never fills the phone's memory. */
    private fun limited(input: InputStream, max: Int): ByteArray? {
        val out = ByteArrayOutputStream()
        val buffer = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buffer)
            if (n < 0) return out.toByteArray()
            if (out.size() + n > max) return null
            out.write(buffer, 0, n)
        }
    }

    private fun pdf(context: Context, bytes: ByteArray): String {
        PDFBoxResourceLoader.init(context.applicationContext)
        return PDDocument.load(bytes).use { PDFTextStripper().getText(it) }
    }

    private fun unzip(bytes: ByteArray, wanted: (String) -> Boolean): Map<String, ByteArray> {
        val out = LinkedHashMap<String, ByteArray>()
        var room = MAX_UNPACKED
        ZipInputStream(ByteArrayInputStream(bytes)).use { zip ->
            while (true) {
                val entry = zip.nextEntry ?: break
                if (entry.isDirectory || !wanted(entry.name)) continue
                val part = limited(zip, room) ?: break
                room -= part.size
                out[entry.name] = part
            }
        }
        return out
    }

    private fun parser(xml: ByteArray): XmlPullParser = Xml.newPullParser().apply {
        setFeature(XmlPullParser.FEATURE_PROCESS_NAMESPACES, true)
        setInput(ByteArrayInputStream(xml), "UTF-8")
    }

    private fun numberIn(name: String) = name.filter { it.isDigit() }.toIntOrNull() ?: 0

    /** Word and PowerPoint: the text runs (`t`), a line per paragraph (`p`). */
    private fun office(bytes: ByteArray, wanted: (String) -> Boolean): String =
        unzip(bytes, wanted).entries.sortedBy { numberIn(it.key) }.joinToString("\n\n") { (_, xml) ->
            val out = StringBuilder()
            val x = parser(xml)
            var inText = false
            while (x.next() != XmlPullParser.END_DOCUMENT) when (x.eventType) {
                XmlPullParser.START_TAG -> when (x.name) { "t" -> inText = true; "tab" -> out.append('\t'); "br" -> out.append('\n') }
                XmlPullParser.TEXT -> if (inText) out.append(x.text)
                XmlPullParser.END_TAG -> when (x.name) { "t" -> inText = false; "p" -> out.append('\n') }
            }
            out.toString()
        }

    /** Excel: every sheet's rows, cells split by tabs. */
    private fun sheet(bytes: ByteArray): String {
        val parts = unzip(bytes) { it == "xl/sharedStrings.xml" || (it.startsWith("xl/worksheets/sheet") && it.endsWith(".xml")) }
        val shared = parts["xl/sharedStrings.xml"]?.let { xml ->
            val list = mutableListOf<String>()
            val x = parser(xml)
            val one = StringBuilder()
            var inText = false
            while (x.next() != XmlPullParser.END_DOCUMENT) when (x.eventType) {
                XmlPullParser.START_TAG -> when (x.name) { "si" -> one.setLength(0); "t" -> inText = true }
                XmlPullParser.TEXT -> if (inText) one.append(x.text)
                XmlPullParser.END_TAG -> when (x.name) { "t" -> inText = false; "si" -> list.add(one.toString()) }
            }
            list
        }.orEmpty()
        return parts.filterKeys { it != "xl/sharedStrings.xml" }.entries.sortedBy { numberIn(it.key) }.joinToString("\n\n") { (_, xml) ->
            val out = StringBuilder()
            val x = parser(xml)
            var kind: String? = null
            var inValue = false
            val value = StringBuilder()
            val row = mutableListOf<String>()
            while (x.next() != XmlPullParser.END_DOCUMENT) when (x.eventType) {
                XmlPullParser.START_TAG -> when (x.name) {
                    "row" -> row.clear()
                    "c" -> { kind = x.getAttributeValue(null, "t"); value.setLength(0) }
                    "v", "t" -> inValue = true
                }
                XmlPullParser.TEXT -> if (inValue) value.append(x.text)
                XmlPullParser.END_TAG -> when (x.name) {
                    "v", "t" -> inValue = false
                    "c" -> row.add(if (kind == "s") shared.getOrNull(value.toString().trim().toIntOrNull() ?: -1).orEmpty() else value.toString())
                    "row" -> if (row.any { it.isNotBlank() }) out.append(row.joinToString("\t")).append('\n')
                }
            }
            out.toString()
        }
    }
}
