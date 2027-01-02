package com.allternit.feature.chat.voice

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.util.Locale
import java.util.zip.GZIPOutputStream

class TinyAsrTest {
    private fun got(tag: String) = TinyAsr.resolve(tag)?.let { it.pack.id to it.code }

    /** The cases of contracts/speech/mod.rs, and a phone locale that only names a region of Arabic. */
    @Test fun aLocaleBecomesOneRecognizerCode() {
        mapOf(
            "en-US" to ("en-es-it-pt" to "en"),
            "fa_IR" to ("fa" to "fa"),
            "km" to ("en-km" to "km"),
            "uz" to ("uz" to "uz-Latn"),
            "uz-Cyrl-UZ" to ("uz" to "uz-Cyrl"),
            "zh-CN" to ("zh" to "zh-Hans"),
            "zh-Hant-TW" to ("zh" to "zh-Hant"),
            "zh-HK" to ("zh" to "zh-Hant"),
            "sr-Latn-RS" to ("bg-sr-hr-bs-sl-mk" to "sr_latn"),
            "nb-NO" to ("nl-sv-no-da-is-af" to "no-Bokmål"),
            "nn-NO" to ("nl-sv-no-da-is-af" to "no-Nynorsk"),
            "ckb-IQ" to ("ku" to "ku-Sorani"),
            "ar-EG" to ("ar" to "ar"),
            "en-US-u-hc-h12" to ("en-es-it-pt" to "en"),
        ).forEach { (tag, want) -> assertEquals(tag, want, got(tag)) }
    }

    @Test fun aLanguageWithoutAPackIsNeverAnotherLanguage() {
        listOf("so-SO", "om-ET", "ku", "und", "").forEach { assertNull(it, got(it)) }
    }

    /** Locale.getLanguage() may still say "iw" and "in"; the tag says "he" and "id". */
    @Test fun oldJavaLanguageCodesResolve() {
        assertEquals("he" to "he", got(Locale.forLanguageTag("he-IL").toLanguageTag()))
        assertEquals("id-ms" to "id", got(Locale.forLanguageTag("id-ID").toLanguageTag()))
    }

    @Test fun wordsSettleAndChange() {
        val words = LiveWords()
        words.apply("""[{"type":"partial","open":[{"text":"Hello","start":0.1,"end":0.4}],"tail":[{"text":"word","start":0.5,"end":0.7}]}]""")
        assertEquals("Hello word", words.text)
        words.apply("""[{"type":"commit","words":[{"text":"Hello","start":0.1,"end":0.4},{"text":"world","start":0.5,"end":0.8}]},{"type":"eou","at":0.9,"p":0.93}]""")
        assertEquals("Hello world", words.text)
        words.apply("""[{"type":"partial","open":[],"tail":[{"text":"!","start":0.8,"end":0.9,"join":true}]}]""")
        assertEquals("Hello world!", words.text)
        words.apply("[]")
        assertEquals("Hello world!", words.text)
    }

    @Test fun aCutGzipLeavesNothingBehind() {
        val dir = Files.createTempDirectory("tinyasr").toFile()
        try {
            val plain = ByteArray(200_000) { (it * 31 % 251).toByte() }
            val gz = ByteArrayOutputStream().also { out -> GZIPOutputStream(out).use { it.write(plain) } }.toByteArray()
            val source = File(dir, "a.tzf.gz.part")
            val target = File(dir, "a.tzf")

            source.writeBytes(gz.copyOf(gz.size / 2))
            assertThrows(IOException::class.java) { gunzip(source, target) }
            assertFalse(target.exists())
            assertFalse(File(dir, "a.tzf.part").exists())

            source.writeBytes(gz)
            gunzip(source, target)
            assertArrayEquals(plain, target.readBytes())
        } finally {
            dir.deleteRecursively()
        }
    }
}
