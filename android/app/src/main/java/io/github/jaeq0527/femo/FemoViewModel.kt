package io.github.jaeq0527.femo

import android.app.Application
import android.content.Context
import android.content.Intent
import android.hardware.display.DisplayManager
import android.net.Uri
import android.os.SystemClock
import android.view.Display
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.femo_ffi.FemoFfiException
import uniffi.femo_ffi.PastRun
import uniffi.femo_ffi.PreviewInfo
import uniffi.femo_ffi.ProgressListener
import uniffi.femo_ffi.RunResult
import uniffi.femo_ffi.RunStage
import uniffi.femo_ffi.ScannedFolder
import uniffi.femo_ffi.SizeOption
import uniffi.femo_ffi.SizeSummary

enum class Busy { Idle, Scanning, Previewing, Running }

sealed interface SizeChoice {
    data class Suggested(val size: Int) : SizeChoice
    data object Custom : SizeChoice
}

/** Same steps as the Windows app: folder, size, backup, preview + shrink. */
class FemoViewModel(app: Application) : AndroidViewModel(app) {
    private val ctx get() = getApplication<Application>()

    /** App-private logs folder: README, CSV and journal for every run. */
    val historyDir: File = File(app.filesDir, "logs").apply { mkdirs() }

    private val prefs = app.getSharedPreferences("femo", Context.MODE_PRIVATE)

    var busy by mutableStateOf(Busy.Idle); private set

    /** "How it works": opens by itself on the very first launch, then only from "?". */
    var showHelp by mutableStateOf(!prefs.getBoolean("help_seen", false)); private set

    // 1. Media folder
    var media by mutableStateOf<SafTree?>(null); private set
    var mediaLabel by mutableStateOf(""); private set
    var scanned by mutableStateOf<ScannedFolder?>(null); private set
    var scanSeconds by mutableStateOf(0.0); private set

    // 2. Size. The screen is detected; the user can change it (e.g. for another device).
    val detected: Pair<Int, Int> = detectScreen()
    var screenW by mutableStateOf(detected.first.takeIf { it > 0 }?.toString() ?: ""); private set
    var screenH by mutableStateOf(detected.second.takeIf { it > 0 }?.toString() ?: ""); private set
    var size by mutableStateOf<SizeChoice?>(null); private set
    var customSize by mutableStateOf(""); private set

    // 3. Backup
    var backup by mutableStateOf<SafTree?>(null); private set
    var backupLabel by mutableStateOf(""); private set
    var skipBackup by mutableStateOf(false); private set
    var showSkipDialog by mutableStateOf(false)

    // 4. Preview / run
    var preview by mutableStateOf<PreviewInfo?>(null); private set
    var confirmRun by mutableStateOf(false)
    var stage by mutableStateOf(RunStage.BACKING_UP); private set
    var done by mutableStateOf(0L); private set
    var total by mutableStateOf(0L); private set
    var result by mutableStateOf<RunResult?>(null); private set
    var runError by mutableStateOf<String?>(null); private set

    var error by mutableStateOf<String?>(null); private set
    var interrupted by mutableStateOf<List<PastRun>>(emptyList()); private set
    var logToShow by mutableStateOf<Pair<String, String>?>(null) // title, text

    init {
        viewModelScope.launch(Dispatchers.IO) {
            val found = runCatching { uniffi.femo_ffi.interruptedRuns(historyDir.path) }.getOrDefault(emptyList())
            withContext(Dispatchers.Main) { interrupted = found }
        }
        // Bring back the folders from last time, if FEMO can still use them.
        viewModelScope.launch {
            val (m, b) = withContext(Dispatchers.IO) {
                usable(prefs.getString(KEY_MEDIA, null)) to usable(prefs.getString(KEY_BACKUP, null))
            }
            b?.let { useBackup(it) }
            m?.let { openMedia(it) }
        }
    }

    /** Past runs list; `null` = closed. */
    var pastRuns by mutableStateOf<List<PastRun>?>(null); private set

    fun openPastRuns() {
        viewModelScope.launch {
            pastRuns = withContext(Dispatchers.IO) {
                runCatching { uniffi.femo_ffi.pastRuns(historyDir.path) }.getOrDefault(emptyList())
            }
        }
    }

    fun closePastRuns() {
        pastRuns = null
    }

    fun openHelp() {
        showHelp = true
    }

    fun closeHelp() {
        showHelp = false
        prefs.edit().putBoolean("help_seen", true).apply()
    }

    /** A remembered folder, if access is still granted and it still exists. */
    private fun usable(saved: String?): Uri? {
        val uri = saved?.let(Uri::parse) ?: return null
        val granted = ctx.contentResolver.persistedUriPermissions.any {
            it.uri == uri && it.isReadPermission && it.isWritePermission
        }
        if (!granted) return null
        return if (runCatching { SafTree(ctx, uri).exists("") }.getOrDefault(false)) uri else null
    }

    /** Save the choice for next time, and let go of the folder it replaces. */
    private fun remember(key: String, uri: Uri) {
        val old = prefs.getString(key, null)?.let(Uri::parse)
        prefs.edit().putString(key, uri.toString()).apply()
        val other = prefs.getString(if (key == KEY_MEDIA) KEY_BACKUP else KEY_MEDIA, null)?.let(Uri::parse)
        if (old != null && old != uri && old != other) {
            val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            runCatching { ctx.contentResolver.releasePersistableUriPermission(old, flags) }
        }
    }

    private fun detectScreen(): Pair<Int, Int> = runCatching {
        val d = ctx.getSystemService(DisplayManager::class.java).getDisplay(Display.DEFAULT_DISPLAY)
        d.mode.physicalWidth to d.mode.physicalHeight
    }.getOrDefault(0 to 0)

    private fun message(e: Throwable): String = when (e) {
        is FemoFfiException.Failed -> e.reason
        else -> e.message ?: e.toString()
    }

    private fun keepAccess(uri: Uri) {
        val flags = Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        runCatching { ctx.contentResolver.takePersistableUriPermission(uri, flags) }
    }

    /** Anything changed: the old preview/result no longer applies. */
    private fun invalidate() {
        preview = null
        result = null
        runError = null
        error = null
    }

    fun dismissInterrupted() {
        interrupted = emptyList()
    }

    // ---- 1. Media folder -------------------------------------------------

    fun pickMedia(uri: Uri) {
        keepAccess(uri)
        remember(KEY_MEDIA, uri)
        openMedia(uri)
    }

    private fun openMedia(uri: Uri) {
        val tree = SafTree(ctx, uri)
        media = tree
        mediaLabel = tree.location()
        scanned = null
        size = null
        invalidate()
        busy = Busy.Scanning
        viewModelScope.launch {
            val start = SystemClock.elapsedRealtime()
            val r = withContext(Dispatchers.IO) { runCatching { uniffi.femo_ffi.scanFolder(tree) } }
            scanSeconds = (SystemClock.elapsedRealtime() - start) / 1000.0
            r.onSuccess { scanned = it }.onFailure { error = message(it) }
            busy = Busy.Idle
        }
    }

    // ---- 2. Size ---------------------------------------------------------

    private fun px(s: String): Int? = s.trim().toIntOrNull()?.takeIf { it > 0 }
    private fun digits(s: String) = s.filter { it.isDigit() }.take(5)

    fun setScreen(w: String, h: String) {
        screenW = digits(w)
        screenH = digits(h)
        if (size is SizeChoice.Suggested) size = null
        invalidate()
    }

    fun suggestions(): List<SizeOption> {
        val w = px(screenW) ?: return emptyList()
        val h = px(screenH) ?: return emptyList()
        return uniffi.femo_ffi.suggestSizes(w.toUInt(), h.toUInt())
    }

    fun chooseSize(choice: SizeChoice) {
        size = choice
        invalidate()
    }

    fun setCustom(text: String) {
        customSize = digits(text)
        size = SizeChoice.Custom
        invalidate()
    }

    /** The size in pixels, once one is chosen (custom needs at least 16 px). */
    fun targetSize(): Int? = when (val s = size) {
        is SizeChoice.Suggested -> s.size
        SizeChoice.Custom -> px(customSize)?.takeIf { it >= 16 }
        null -> null
    }

    fun summary(sizePx: Int): SizeSummary? = scanned?.summary(sizePx.toUInt())

    // ---- 3. Backup -------------------------------------------------------

    fun pickBackup(uri: Uri) {
        keepAccess(uri)
        remember(KEY_BACKUP, uri)
        useBackup(uri)
    }

    private fun useBackup(uri: Uri) {
        val tree = SafTree(ctx, uri)
        backup = tree
        backupLabel = tree.location()
        skipBackup = false
        invalidate()
    }

    fun confirmSkip() {
        showSkipDialog = false
        skipBackup = true
        backup = null
        backupLabel = ""
        invalidate()
    }

    fun undoSkip() {
        skipBackup = false
        invalidate()
    }

    // ---- 4. Preview and shrink ---------------------------------------------

    fun startPreview() {
        val m = media ?: return
        val px = targetSize() ?: return
        val b = backup
        invalidate()
        busy = Busy.Previewing
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) {
                runCatching { uniffi.femo_ffi.preview(m, if (skipBackup) null else b, historyDir.path, px.toUInt()) }
            }
            r.onSuccess { preview = it }.onFailure { error = message(it) }
            busy = Busy.Idle
        }
    }

    fun startRun() {
        val m = media ?: return
        val px = targetSize() ?: return
        val b = if (skipBackup) null else backup
        confirmRun = false
        result = null
        runError = null
        stage = if (b != null) RunStage.BACKING_UP else RunStage.SHRINKING
        done = 0
        total = 0
        busy = Busy.Running
        val listener = object : ProgressListener {
            override fun onProgress(stage: RunStage, done: ULong, total: ULong) {
                viewModelScope.launch(Dispatchers.Main) {
                    this@FemoViewModel.stage = stage
                    this@FemoViewModel.done = done.toLong()
                    this@FemoViewModel.total = total.toLong()
                }
            }
        }
        viewModelScope.launch {
            val r = withContext(Dispatchers.IO) {
                runCatching { uniffi.femo_ffi.run(m, b, historyDir.path, px.toUInt(), listener) }
            }
            r.onSuccess { result = it }.onFailure { runError = message(it) }
            preview = null
            busy = Busy.Idle
            // Rescan so the numbers reflect the shrunk folder.
            runCatching { scanned = withContext(Dispatchers.IO) { uniffi.femo_ffi.scanFolder(m) } }
        }
    }

    // ---- Logs ----------------------------------------------------------------

    fun showLog(readmeName: String) {
        val f = File(historyDir, readmeName)
        logToShow = readmeName to (runCatching { f.readText() }.getOrElse { "Couldn't open the log: ${it.message}" })
    }

    /** Log files for a run (README + CSV), for sharing. */
    fun logFiles(runId: String): List<File> =
        historyDir.listFiles { f -> f.name.startsWith("FEMO-run-$runId-") && !f.name.endsWith(".json") }
            ?.sortedBy { it.name } ?: emptyList()

    private companion object {
        const val KEY_MEDIA = "media_folder"
        const val KEY_BACKUP = "backup_folder"
    }
}
