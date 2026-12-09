package com.allternit.feature.chat

import java.security.MessageDigest

/** Virtual mount reference, never an ordinary Files engine ID, URL or capability. */
data class DriveCitation(val runtimeId: String, val mountId: String, val fileId: String, val sha256: String, val firstLine: Int, val lastLine: Int) {
    val target get() = "file:gdrive:$runtimeId:$mountId:$fileId:$sha256#L$firstLine-$lastLine"
    companion object {
        fun parse(target: String): DriveCitation? {
            if (target.length > 2048) return null
            val parts = target.substringBefore('#').split(':')
            if (parts.size != 6 || parts[0] != "file" || parts[1] != "gdrive") return null
            if (parts.slice(2..4).any { it.isBlank() || it.length > 512 || it.any { c -> c.isISOControl() || c in "[]#" } }) return null
            if (!Regex("[a-f0-9]{64}").matches(parts[5])) return null
            val range = Regex("L([1-9][0-9]{0,6})-([1-9][0-9]{0,6})").matchEntire(target.substringAfter('#', "")) ?: return null
            val first = range.groupValues[1].toIntOrNull() ?: return null
            val last = range.groupValues[2].toIntOrNull() ?: return null
            if (last < first) return null
            return DriveCitation(parts[2], parts[3], parts[4], parts[5], first, last)
        }
        /** Called on prose blocks, not fenced code. Inline code is also left inert. */
        fun inProse(text: String): List<DriveCitation> {
            val refs = mutableListOf<DriveCitation>()
            var i = 0
            while (i < text.length) {
                if (text[i] == '`') {
                    val end = text.indexOf('`', i + 1)
                    if (end < 0) break
                    i = end + 1; continue
                }
                if (text.startsWith("[[cite:file:gdrive:", i)) {
                    val end = text.indexOf("]]", i + 7)
                    if (end < 0) break
                    parse(text.substring(i + 7, end))?.let { refs += it }
                    i = end + 2
                } else i++
            }
            return refs.distinct()
        }
    }
}

sealed interface DriveCitationResult {
    data class Verified(val name: String, val firstLine: Int, val lines: List<String>, val truncated: Boolean, val requestedLineCount: Int, val fullReturnedText: String) : DriveCitationResult
    data class Changed(val name: String, val latestText: String, val truncated: Boolean) : DriveCitationResult
    data class Unavailable(val message: String) : DriveCitationResult
}

object DriveCitationVerifier {
    private val readableExtensions = setOf("txt", "md", "markdown", "csv", "tsv", "log", "json", "jsonl", "xml", "html", "htm", "css", "js", "ts", "tsx", "jsx", "rs", "py", "swift", "kt", "java", "c", "h", "cpp", "toml", "yaml", "yml", "sh", "sql")
    fun isDocumentText(name: String, mime: String, text: String): Boolean =
        !mime.startsWith("application/vnd.google-apps.") && name.substringAfterLast('.', "").lowercase() in readableExtensions &&
            !text.contains("metadata-only here. No document content was read.") &&
            !(text.startsWith("\"$name\"") && (text.contains("too large to read here.") || text.contains("Its text is not on this computer; export")))

    fun sha256(text: String): String = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
        .joinToString("") { (it.toInt() and 255).toString(16).padStart(2, '0') }

    fun verify(ref: DriveCitation, name: String, mime: String, exactReturnedText: String, truncated: Boolean): DriveCitationResult {
        if (exactReturnedText.codePointCount(0, exactReturnedText.length) > 200_000) return DriveCitationResult.Unavailable("This runtime returned more text than the supported preview. Update it and retry.")
        if (!isDocumentText(name, mime, exactReturnedText)) return DriveCitationResult.Unavailable("This source contains metadata or an unreadable document notice, not document text. Export a readable file on the original computer.")
        // Compare exact UTF-8 before normalizing line endings or extracting lines.
        if (sha256(exactReturnedText) != ref.sha256) return DriveCitationResult.Changed(name, exactReturnedText, truncated)
        val lineCount = exactReturnedText.count { it == '\n' } + if (exactReturnedText.endsWith('\n')) 0 else 1
        if (exactReturnedText.isEmpty() || ref.firstLine < 1 || ref.lastLine < ref.firstLine || ref.lastLine > lineCount) return DriveCitationResult.Unavailable("The cited line range is outside the returned text. No different lines have been substituted.")
        val requested = ref.lastLine - ref.firstLine + 1
        val preview = exactReturnedText.splitToSequence('\n').drop(ref.firstLine - 1).take(minOf(40, requested)).map { it.removeSuffix("\r") }.toList()
        return DriveCitationResult.Verified(name, ref.firstLine, preview, truncated, requested, exactReturnedText)
    }
}
