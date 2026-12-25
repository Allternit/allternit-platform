package com.allternit.feature.shell.look

import java.io.File
import java.security.MessageDigest

/**
 * Whether wallpaper photos are copied to the account (Eoj has not decided). false: photos stay on
 * the phone they were added on, nothing is uploaded, downloaded or deleted on the account, and the
 * rest of the look still syncs.
 */
internal const val LOOK_PHOTOS_SYNC = true

private val PLAIN_ID = Regex("^[A-Za-z0-9_-]{1,128}$")
/** Ids come from a document, so only a plain one may name a file or a web address. */
internal fun isPlainPhotoId(id: String): Boolean = PLAIN_ID.matches(id)

/**
 * The photo copies on this phone. Every owner has a folder of their own and a photo is only read
 * back from it, so it can never show in another account even if clearing it failed.
 */
internal class LookPhotoFiles(private val root: File) {
    @Synchronized
    fun put(owner: String?, id: String, jpeg: ByteArray): Boolean {
        val file = file(owner, id) ?: return false
        return runCatching {
            file.parentFile?.mkdirs()
            // Written beside and moved, so a half-written photo is never read.
            val part = File(file.path + ".part")
            part.writeBytes(jpeg)
            part.renameTo(file)
        }.getOrDefault(false)
    }

    @Synchronized
    fun get(owner: String?, id: String): ByteArray? = runCatching { file(owner, id)?.takeIf { it.isFile }?.readBytes() }.getOrNull()

    @Synchronized
    fun delete(owner: String?, ids: Collection<String>) { for (id in ids) file(owner, id)?.delete() }

    /** Give a photo the id the account stored it under. */
    @Synchronized
    fun rename(owner: String?, from: String, to: String) {
        val source = file(owner, from) ?: return
        file(owner, to)?.let { source.renameTo(it) }
    }

    /** Keep only this owner's photos. With [adopt], photos added while signed out become the owner's first. */
    @Synchronized
    fun keepOnly(owner: String?, adopt: Boolean) {
        val keep = folder(owner)
        if (adopt) for (photo in folder(null).listFiles().orEmpty()) {
            keep.mkdirs()
            photo.renameTo(File(keep, photo.name))
        }
        for (other in root.listFiles().orEmpty()) if (other != keep) other.deleteRecursively()
    }

    @Synchronized
    fun clear() { root.deleteRecursively() }

    private fun folder(owner: String?): File = File(root, if (owner == null) "signed-out" else "user-" + sha256(owner))
    private fun file(owner: String?, id: String): File? = if (isPlainPhotoId(id)) File(folder(owner), "$id.jpg") else null

    private companion object {
        fun sha256(text: String): String =
            MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
    }
}
