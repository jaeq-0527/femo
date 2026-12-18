package io.github.jaeq0527.femo

import android.content.ContentResolver
import android.content.Context
import android.database.Cursor
import android.net.Uri
import android.os.Environment
import android.os.StatFs
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import android.system.Os
import java.util.concurrent.ConcurrentHashMap
import uniffi.femo_ffi.FemoFfiException
import uniffi.femo_ffi.Tree
import uniffi.femo_ffi.TreeFile
import uniffi.femo_ffi.TreeListing

/**
 * A folder the user picked with Android's folder picker (Storage Access Framework),
 * exposed to the Rust engine as a [Tree].
 *
 * This class only finds files and opens them. All reading, writing, checking and
 * image work happens in Rust on the file descriptors handed over here.
 *
 * Rules the engine relies on (see femo-ffi's `Tree` docs):
 * - [createFile] and [rename] never silently pick another name ("photo (1).png").
 * - Descriptors are detached: Rust owns and closes them.
 * - Called from several threads at once.
 */
class SafTree(context: Context, val treeUri: Uri) : Tree {
    private val resolver: ContentResolver = context.contentResolver
    private val rootId: String = DocumentsContract.getTreeDocumentId(treeUri)

    /** Phone storage and SD cards: document IDs are "volume:path/to/file", so a
     *  file's ID can be worked out from its path without asking Android. */
    private val pathIds = treeUri.authority == "com.android.externalstorage.documents"

    /** rel path -> document ID, filled by [list] and by anything we create. */
    private val ids = ConcurrentHashMap<String, String>()
    private val fileIds = ConcurrentHashMap.newKeySet<String>()

    private fun uri(id: String): Uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, id)

    private fun join(a: String, b: String) = if (a.isEmpty()) b else "$a/$b"
    private fun parentOf(rel: String) = rel.substringBeforeLast('/', "")
    private fun nameOf(rel: String) = rel.substringAfterLast('/')

    private fun fail(msg: String): Nothing = throw FemoFfiException.Failed(msg)

    private fun <T> queryDoc(id: String, cols: Array<String>, read: (Cursor) -> T): T? = try {
        resolver.query(uri(id), cols, null, null, null)?.use { c -> if (c.moveToFirst()) read(c) else null }
    } catch (e: Exception) {
        null // Android throws for documents that don't exist.
    }

    /** Document ID for a relative path (may point at nothing; check with [exists]). */
    private fun idOf(rel: String): String? {
        if (rel.isEmpty()) return rootId
        ids[rel]?.let { return it }
        if (pathIds) return if (rootId.endsWith(":")) rootId + rel else "$rootId/$rel"
        val parentId = idOf(parentOf(rel)) ?: return null
        return findChild(parentId, nameOf(rel))?.also { ids[rel] = it }
    }

    private fun findChild(parentId: String, name: String): String? {
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentId)
        resolver.query(children, arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME), null, null, null)?.use { c ->
            while (c.moveToNext()) if (c.getString(1) == name) return c.getString(0)
        }
        return null
    }

    private fun displayName(id: String): String? = queryDoc(id, arrayOf(Document.COLUMN_DISPLAY_NAME)) { it.getString(0) }

    /** Forget cached IDs for a path and everything under it (after delete/rename). */
    private fun forget(rel: String) {
        ids.keys.removeIf { it == rel || it.startsWith("$rel/") }
        fileIds.removeIf { it == rel || it.startsWith("$rel/") }
    }

    override fun name(): String = displayName(rootId) ?: nameOf(rootId.substringAfter(':')).ifEmpty { rootId }

    override fun location(): String {
        if (pathIds) {
            val volume = rootId.substringBefore(':')
            val path = rootId.substringAfter(':', "")
            val vol = if (volume == "primary") "Internal storage" else "SD card ($volume)"
            return if (path.isEmpty()) vol else "$vol/$path"
        }
        return "${treeUri.authority}/$rootId"
    }

    override fun list(): TreeListing {
        val files = ArrayList<TreeFile>()
        val dirs = ArrayList<String>()
        val queue = ArrayDeque<Pair<String, String>>()
        queue.add("" to rootId)
        val cols = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE)
        while (queue.isNotEmpty()) {
            val (rel, id) = queue.removeFirst()
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, id)
            val cursor = resolver.query(children, cols, null, null, null)
                ?: fail("Couldn't read the folder ${join(location(), rel)}")
            cursor.use { c ->
                while (c.moveToNext()) {
                    val childId = c.getString(0)
                    val childRel = join(rel, c.getString(1))
                    ids[childRel] = childId
                    if (c.getString(2) == Document.MIME_TYPE_DIR) {
                        dirs.add(childRel)
                        queue.add(childRel to childId)
                    } else {
                        fileIds.add(childRel)
                        files.add(TreeFile(childRel, (if (c.isNull(3)) 0L else c.getLong(3)).toULong()))
                    }
                }
            }
        }
        return TreeListing(files, dirs)
    }

    override fun exists(rel: String): Boolean {
        val id = idOf(rel) ?: return false
        return queryDoc(id, arrayOf(Document.COLUMN_DOCUMENT_ID)) { true } ?: false
    }

    override fun size(rel: String): ULong {
        val id = idOf(rel) ?: fail("$rel not found")
        val bytes = queryDoc(id, arrayOf(Document.COLUMN_SIZE)) { if (it.isNull(0)) 0L else it.getLong(0) }
            ?: fail("$rel not found")
        return bytes.toULong()
    }

    override fun openRead(rel: String): Int {
        val id = idOf(rel) ?: fail("$rel not found")
        val pfd = resolver.openFileDescriptor(uri(id), "r") ?: fail("Couldn't open $rel")
        return pfd.detachFd()
    }

    override fun createFile(rel: String): Int {
        val name = nameOf(rel)
        if (exists(rel)) fail("$rel already exists")
        val parentId = idOf(parentOf(rel)) ?: fail("Folder for $rel not found")
        val created = DocumentsContract.createDocument(resolver, uri(parentId), "application/octet-stream", name)
            ?: fail("Couldn't create $rel")
        val id = DocumentsContract.getDocumentId(created)
        val actual = displayName(id)
        if (actual != name) {
            DocumentsContract.deleteDocument(resolver, created)
            fail("Android saved \"$name\" as \"$actual\"")
        }
        ids[rel] = id
        fileIds.add(rel)
        val pfd = resolver.openFileDescriptor(created, "w") ?: fail("Couldn't open $rel for writing")
        return pfd.detachFd()
    }

    override fun createDirAll(rel: String) {
        var cur = ""
        for (part in rel.split('/').filter { it.isNotEmpty() }) {
            val next = join(cur, part)
            if (!exists(next)) {
                val parentId = idOf(cur) ?: fail("Folder $cur not found")
                val created = DocumentsContract.createDocument(resolver, uri(parentId), Document.MIME_TYPE_DIR, part)
                    ?: fail("Couldn't create folder $next")
                val id = DocumentsContract.getDocumentId(created)
                if (displayName(id) != part) {
                    DocumentsContract.deleteDocument(resolver, created)
                    fail("Couldn't create folder $next (name taken)")
                }
                ids[next] = id
            }
            cur = next
        }
    }

    override fun delete(rel: String) {
        val id = idOf(rel) ?: fail("$rel not found")
        if (!DocumentsContract.deleteDocument(resolver, uri(id))) fail("Couldn't delete $rel")
        forget(rel)
    }

    override fun rename(rel: String, newName: String) {
        val target = join(parentOf(rel), newName)
        if (exists(target)) fail("$target already exists")
        val id = idOf(rel) ?: fail("$rel not found")
        val wasFile = fileIds.contains(rel)
        val renamed = DocumentsContract.renameDocument(resolver, uri(id), newName)
        val newId = renamed?.let { DocumentsContract.getDocumentId(it) } ?: id
        val actual = displayName(newId)
        forget(rel)
        if (actual != newName) fail("Android renamed \"$rel\" to \"$actual\" instead of \"$newName\"")
        ids[target] = newId
        if (wasFile) fileIds.add(target)
    }

    override fun availableSpace(): ULong {
        // Phone storage / SD card: ask the volume directly.
        if (pathIds) {
            val volume = rootId.substringBefore(':')
            val path = if (volume == "primary") Environment.getExternalStorageDirectory().path else "/storage/$volume"
            try {
                return StatFs(path).availableBytes.toULong()
            } catch (_: Exception) {
            }
        }
        // Otherwise: ask through any file we already know is in this folder.
        for (rel in fileIds) {
            val id = ids[rel] ?: continue
            try {
                resolver.openFileDescriptor(uri(id), "r")?.use { pfd ->
                    val st = Os.fstatvfs(pfd.fileDescriptor)
                    return (st.f_bavail * st.f_frsize).toULong()
                }
            } catch (_: Exception) {
            }
        }
        fail("Couldn't check the free space in ${location()}")
    }
}
