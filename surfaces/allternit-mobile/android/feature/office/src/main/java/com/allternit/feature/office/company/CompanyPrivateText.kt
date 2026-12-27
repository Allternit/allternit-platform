package com.allternit.feature.office.company

import com.allternit.feature.artifacts.num
import java.math.BigDecimal
import java.text.BreakIterator
import java.util.Locale
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/**
 * Takes private words out of a line before it leaves the app for the 3D office (web `private-text.ts`, iOS CompanyScrubber).
 * Quotes from documents, facts and mail go, with renewal amounts, passwords, numbers of accounts and people, addresses and
 * links. A paraphrase can't be seen. The same texts must come out as on the web: `office-scrub.cases.json`, made by the web's
 * own scrubber, tests this one and iOS's.
 *
 * [mail]: the words of every mail and draft that waits for an answer.
 */
internal class CompanyScrubber(company: JsonObject, mail: List<String>) {
    private val runs = HashSet<String>()
    private val paid: List<Pair<String, Regex>>
    private val seen = HashMap<String, String>()

    init {
        for (doc in company.items("docs")) for (part in (doc as? JsonObject)?.items("b").orEmpty()) hide((part as? JsonArray)?.getOrNull(2))
        // Every brain, not only the one the pages show.
        for (b in company.section("brains").values) {
            val brain = b as? JsonObject ?: continue
            for (thing in brain.section("n").values) hideFacts(((thing as? JsonArray)?.getOrNull(3) as? JsonArray).orEmpty())
            val before = brain.section("before")
            for (key in before.keys) hideFacts(before.items(key))
            for (answered in brain.items("qa")) hide((answered as? JsonArray)?.getOrNull(2))
        }
        for (text in mail) hide(text)
        paid = company.renewals().mapNotNull { r ->
            val name = r.name.trim().lowercase(Locale.ROOT)
            val price = r.raw.num("a")
            if (name.isEmpty() || price == null) null else amountOf(price)?.let { name to it }
        }
    }

    /** The text without its private words, at most [max] long. [or] stands in when there is none. */
    operator fun invoke(text: String?, max: Int, or: String = ""): String {
        if (text.isNullOrBlank()) return or
        val t = seen.getOrPut(text) { strip(text) }
        // Nothing readable is left: say something plain in its place.
        if (!READABLE.containsMatchIn(t.replace(OUT, ""))) return or.ifEmpty { "Private" }
        if (t.length <= max) return t
        // Never through the middle of an emoji.
        val at = BreakIterator.getCharacterInstance(Locale.ROOT).apply { setText(t) }
        val cut = if (at.isBoundary(max - 1)) max - 1 else at.preceding(max - 1).coerceAtLeast(0)
        return t.substring(0, cut).trimEnd() + "…"
    }

    /** For names and rules, which never carry an amount or a street address, whatever they are about. */
    fun strictly(text: String?, max: Int, or: String = ""): String = invoke(text?.replace(ANY_AMOUNT, OUT)?.replace(STREET, OUT), max, or)

    // MARK: Quotes

    private class Word(val word: String, val from: Int, val to: Int)

    private fun wordsOf(text: String): List<Word> = WORD.findAll(text).map { Word(it.value.lowercase(Locale.ROOT).replace('’', '\''), it.range.first, it.range.last + 1) }.toList()

    private fun hideFacts(facts: List<JsonElement>) = facts.forEach { hide((it as? JsonArray)?.getOrNull(0)) }
    private fun hide(text: JsonElement?) = hide(text.textOrNull().orEmpty())
    private fun hide(text: String) {
        val w = wordsOf(text).map { it.word }
        // One plain word is a name or a yes, not a fact anyone could read back.
        if (w.size == 1 && w[0].none { it.isDigit() }) return
        if (w.isNotEmpty() && w.size < RUN) runs.add(w.joinToString(" "))
        for (i in 0..w.size - RUN) runs.add(w.subList(i, i + RUN).joinToString(" "))
    }

    private fun strip(raw: String): String {
        var t = clean(raw.replace(PICTURE, OUT).replace(LINK, "a link").replace(ADDRESS, OUT), EVERYTHING)
        val low = t.lowercase(Locale.ROOT)
        for ((name, amount) in paid) if (name in low) t = t.replace(MONEY, OUT).replace(amount, OUT)
        val w = wordsOf(t)
        val out = StringBuilder()
        var from = 0
        var i = 0
        while (i < w.size) {
            // The end of the longest private stretch that starts here, following quotes that run on.
            var to = -1
            var j = i
            while (j < w.size && (if (to < 0) j == i else j <= to)) {
                for (n in RUN downTo 1) if (j + n <= w.size && j + n - 1 > to && w.subList(j, j + n).joinToString(" ") { it.word } in runs) to = j + n - 1
                j++
            }
            if (to < 0) { i++; continue }
            out.append(t, from, w[i].from).append(OUT)
            from = w[to].to
            i = to + 1
        }
        return out.append(t, from, t.length).toString().replace(SPACES, " ").trim()
    }

    private companion object {
        /** A quote this long from a document or fact is taken out. Shorter facts are matched whole. */
        const val RUN = 6
        val EVERYTHING = mapOf("bank" to true, "id" to true, "pay" to true, "health" to true)

        val WORD = webRegex("""[\p{L}\p{N}]+(?:['’.,][\p{L}\p{N}]+)*""", anyCase = false)
        val READABLE = webRegex("""[\p{L}\p{N}]""", anyCase = false)
        val PICTURE = webRegex("""data:[\w/+.-]+[;,]\S+""")
        val LINK = webRegex("""\bhttps?://\S+""")
        // Every letter counts here, so an address that starts with an accented one goes whole.
        val ADDRESS = webRegex("""[\p{L}\p{M}\p{N}_.+-]+@[\p{L}\p{M}\p{N}_-]+(?:\.[\p{L}\p{M}\p{N}_-]+)+""")
        val MONEY = webRegex("""(?:[$€£]|\b(?:usd|eur|gbp)\s?)\s?\d[\d,.]*\d?|\b\d[\d,.]*\s?(?:usd|eur|gbp|dollars|euros|pounds)\b""")
        /** Any amount of money, with its thousands or millions. */
        val ANY_AMOUNT = webRegex("""(?:[$€£¥₹]|\b(?:usd|eur|gbp)\s?)\s?\d(?:[\d,.]*\d)?(?:\s?(?:k|m|bn|thousand|million|billion)\b)?|\b\d(?:[\d,.]*\d)?\s?(?:(?:k|m|bn|thousand|million|billion)\s)?(?:usd|eur|gbp|dollars?|euros?|pounds?)\b""")
        /** A street address, by its number and its capitals. */
        val STREET = webRegex("""\b\d{1,5}[A-Za-z]?\s+(?:(?:\p{Lu}[\p{L}.'’-]*|\d+(?:st|nd|rd|th))\s+){1,4}(?:Street|St|Avenue|Ave|Road|Rd|Lane|Ln|Drive|Dr|Boulevard|Blvd|Highway|Hwy)\b\.?""", anyCase = false)
        val SPACES = webRegex("""\s+""", anyCase = false)

        /** What a renewal costs, also as `14.50` and `1,200`. */
        fun amountOf(price: Double): Regex? {
            if (price.isNaN() || Math.abs(price) >= 1e15) return null
            val parts = (if (price == Math.floor(price)) price.toLong().toString() else BigDecimal(price.toString()).toPlainString()).split('.')
            val whole = buildString {
                parts[0].forEachIndexed { i, digit ->
                    if (i > 0 && (parts[0].length - i) % 3 == 0) append(",?")
                    append(digit)
                }
            }
            val cents = if (parts.size > 1) "\\.${parts[1]}0*" else "(?:\\.0+)?"
            return webRegex("(?<![\\d.,])$whole$cents(?![\\d,]|\\.\\d)", anyCase = false)
        }
    }
}
