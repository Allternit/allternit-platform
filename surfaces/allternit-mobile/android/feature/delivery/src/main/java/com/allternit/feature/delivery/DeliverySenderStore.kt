package com.allternit.feature.delivery

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Credential and content-free claim journal, atomically persisted before any claim or SMS invocation.
 * noBackupFilesDir + Keystore means neither cloud backup nor normal preferences contain sender secrets. */
internal class DeliverySenderStore(context: Context) {
    private val file = AtomicFile(File(context.noBackupFilesDir, "delivery-sender-v1"))
    private fun key(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey("delivery-sender-v1", null) as? SecretKey)?.let { return it }
        return KeyGenerator.getInstance("AES", "AndroidKeyStore").apply {
            init(KeyGenParameterSpec.Builder("delivery-sender-v1", KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM).setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE).setKeySize(256).build())
        }.generateKey()
    }
    @Synchronized fun read(): JSONObject {
        if (!file.baseFile.exists()) return JSONObject()
        val bytes = file.readFully()
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, bytes.copyOfRange(0, 12)))
        cipher.updateAAD("delivery-sender-v1".toByteArray())
        return JSONObject(String(cipher.doFinal(bytes.copyOfRange(12, bytes.size)), Charsets.UTF_8))
    }
    @Synchronized fun write(value: JSONObject) {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.updateAAD("delivery-sender-v1".toByteArray())
        val bytes = cipher.iv + cipher.doFinal(value.toString().toByteArray())
        val out = file.startWrite()
        try { out.write(bytes); file.finishWrite(out) } catch (e: Exception) { file.failWrite(out); throw e }
    }
    @Synchronized fun clear() { file.delete() }
}

/** Journal is write-ahead: even a dropped CLAIM response can never cause a second claim/send. */
internal object DeliveryJournal {
    fun reserve(journal: JSONObject, id: String): Boolean {
        if (journal.has(id) || journal.length() >= 5000) return false // fail closed; never evict a live claim
        journal.put(id, "unknown")
        return true
    }
    fun outcome(journal: JSONObject, id: String): String = journal.optString(id, "unknown")
    fun retireAcknowledged(journal: JSONObject, now: Long) {
        journal.keys().asSequence().toList().forEach { id ->
            val value = journal.optString(id)
            val at = value.takeIf { it.startsWith("done:") }?.substringAfter(':')?.toLongOrNull()
            if (at != null && now - at > 86_400_000L) journal.remove(id)
        }
    }
}
internal fun classifyDeliveryReply(body: String): String = when (body.trim().uppercase(java.util.Locale.ROOT)) {
    "STOP", "STOPALL", "UNSUBSCRIBE", "CANCEL", "END", "QUIT" -> "stop"
    "START", "UNSTOP" -> "start"
    else -> "other"
}
internal fun selectedSimExists(selected: Int, available: List<Int>) = selected >= 0 && selected in available

internal fun deliveryDraftLink(orderId: String) = "allternit://delivery?intake=" + java.net.URLEncoder.encode(orderId, "UTF-8")
