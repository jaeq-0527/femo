package io.github.jaeq0527.femo

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import android.provider.MediaStore
import java.io.File

private const val EXTERNAL = "com.android.externalstorage.documents"
const val BACKUPS_FOLDER = "FEMO backups"

private val ABOUT = """
    FEMO backups
    ============

    FEMO (Frontend Media Optimizer) saves a full copy of your media folder here
    before shrinking anything. Each backup is in a folder named
    FEMO-original-<yymmddHHMM> (year, month, day, hour, minute).

    To undo a run: delete the shrunk media folder and move the backup folder
    inside FEMO-original-... into its place. No renaming needed.

    Once you're happy with the shrunk art, you can delete old backups to free space.
""".trimIndent()

/**
 * Where the backup folder picker opens.
 *
 * Since Android 11 the picker won't accept Download itself, but a folder inside it
 * is fine. Apps can create files in Download without any permission, so FEMO makes
 * Download/FEMO backups (with a short note inside) and opens the picker there:
 * the user only has to tap "Use this folder".
 */
fun backupPickerStart(context: Context): Uri {
    val download = DocumentsContract.buildDocumentUri(EXTERNAL, "primary:${Environment.DIRECTORY_DOWNLOADS}")
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return download // Download itself is allowed before Android 11.

    val dir = File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), BACKUPS_FOLDER)
    if (!dir.exists()) {
        runCatching {
            val values = ContentValues().apply {
                put(MediaStore.MediaColumns.DISPLAY_NAME, "About FEMO backups.txt")
                put(MediaStore.MediaColumns.MIME_TYPE, "text/plain")
                put(MediaStore.MediaColumns.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/$BACKUPS_FOLDER/")
            }
            val resolver = context.contentResolver
            resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)?.let { uri ->
                resolver.openOutputStream(uri)?.use { it.write(ABOUT.toByteArray()) }
            }
        }
    }
    return if (dir.exists()) {
        DocumentsContract.buildDocumentUri(EXTERNAL, "primary:${Environment.DIRECTORY_DOWNLOADS}/$BACKUPS_FOLDER")
    } else {
        download
    }
}
