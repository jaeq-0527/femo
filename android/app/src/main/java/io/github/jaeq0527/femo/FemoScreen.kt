package io.github.jaeq0527.femo

import android.content.Intent
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.RadioButton
import androidx.compose.material3.RadioButtonDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.Canvas
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import kotlin.math.cos
import kotlin.math.sin
import uniffi.femo_ffi.PastRun
import androidx.compose.ui.unit.sp
import androidx.core.content.FileProvider
import uniffi.femo_ffi.RunStage

// ---------------------------------------------------------------------------
// Formatting (same as the Windows app)
// ---------------------------------------------------------------------------

fun mb(bytes: Long): String {
    val b = bytes.toDouble()
    return when {
        b >= 1_073_741_824.0 -> "%.1f GB".format(b / 1_073_741_824.0)
        b >= 100.0 * 1_048_576.0 -> "%.0f MB".format(b / 1_048_576.0)
        b >= 1_048_576.0 -> "%.1f MB".format(b / 1_048_576.0)
        else -> "%.0f KB".format(maxOf(b / 1024.0, 1.0))
    }
}

fun mb(bytes: ULong) = mb(bytes.toLong())

fun n(count: Long, one: String, many: String) = "$count ${if (count == 1L) one else many}"
fun n(count: ULong, one: String, many: String) = n(count.toLong(), one, many)


val HOW_IT_WORKS = listOf(
    "Pick your frontend's media folder: box art, screenshots, logos and so on.",
    "FEMO finds images bigger than your screen needs and suggests a size.",
    "Your originals are copied to a backup first. Nothing changes until the backup is complete.",
    "Oversized images are shrunk in place, with the same names and formats, so your frontend keeps working. Images already small enough aren't touched.",
)
const val UNDO_HINT = "To undo: delete the shrunk folder and move the backup into its place. No renaming needed."

// ---------------------------------------------------------------------------
// Screen
// ---------------------------------------------------------------------------

enum class StepState { Locked, Active, Done }

@Composable
fun FemoScreen(vm: FemoViewModel) {
    val p = LocalPalette.current
    val context = LocalContext.current
    val idle = vm.busy == Busy.Idle

    val pickMedia = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let(vm::pickMedia)
    }
    val pickBackup = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri ->
        uri?.let(vm::pickBackup)
    }
    val scope = rememberCoroutineScope()

    // Don't let Back close the app in the middle of a run.
    BackHandler(enabled = vm.busy == Busy.Running) {}

    val scanned = vm.scanned
    val haveScan = scanned != null && scanned.imageCount() > 0uL
    val haveSize = haveScan && vm.targetSize() != null
    val haveBackupChoice = haveSize && (vm.backup != null || vm.skipBackup)

    val s1 = if (haveScan) StepState.Done else StepState.Active
    val s2 = when { !haveScan -> StepState.Locked; haveSize -> StepState.Done; else -> StepState.Active }
    val s3 = when { !haveSize -> StepState.Locked; haveBackupChoice -> StepState.Done; else -> StepState.Active }
    val s4 = when { !haveBackupChoice -> StepState.Locked; vm.result != null -> StepState.Done; else -> StepState.Active }

    Box(
        Modifier
            .fillMaxSize()
            .background(p.page)
            .windowInsetsPadding(WindowInsets.safeDrawing),
        contentAlignment = Alignment.TopCenter,
    ) {
        Column(
            Modifier
                .widthIn(max = 720.dp)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Header(onHistory = vm::openPastRuns, onHelp = vm::openHelp)

            if (vm.interrupted.isNotEmpty()) InterruptedBanner(vm)

            // 1. Media folder
            StepCard(1, "Choose your media folder", s1) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    SecondaryButton(if (vm.media == null) "Choose folder…" else "Change folder…", enabled = idle) { pickMedia.launch(null) }
                }
                if (vm.mediaLabel.isNotEmpty()) Body(vm.mediaLabel, color = p.weak)
                when {
                    vm.busy == Busy.Scanning -> Working("Reading image sizes…")
                    scanned != null && scanned.imageCount() > 0uL -> Body(
                        "Found ${n(scanned.imageCount(), "image", "images")} (${mb(scanned.imageBytes())}) " +
                            "in %.1f s.".format(vm.scanSeconds),
                    )
                    scanned != null -> Body("No images found in this folder. Is it the right one?", color = p.warn)
                }
                if (scanned != null && scanned.skippedCount() > 0uL) {
                    Small("${n(scanned.skippedCount(), "file is", "files are")} left as-is (GIF, animated or unreadable).")
                }
            }

            // 2. Size
            StepCard(2, "Choose a size", s2) {
                Body("Your handheld's screen resolution:")
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    NumberField(vm.screenW, "width", Modifier.width(110.dp)) { vm.setScreen(it, vm.screenH) }
                    Body("by")
                    NumberField(vm.screenH, "height", Modifier.width(110.dp)) { vm.setScreen(vm.screenW, it) }
                    Body("pixels")
                }
                if (vm.detected.first > 0 && vm.screenW == vm.detected.first.toString() && vm.screenH == vm.detected.second.toString()) {
                    Small("Detected from this device. Change it if you're preparing art for another one.")
                }
                Small("Images are shrunk to fit inside a square box; their shape is kept.")
                val options = vm.suggestions()
                if (options.isEmpty()) {
                    Small("Suggested sizes appear here once you type both numbers. Or enter your own size below.")
                }
                for (o in options) {
                    val px = o.size.toInt()
                    val sum = vm.summary(px)
                    ChoiceRow(
                        selected = vm.size == SizeChoice.Suggested(px),
                        enabled = idle,
                        title = "${o.label} ($px px)${if (o.recommended) ", recommended" else ""}",
                        detail = sum?.let { "${it.overCount} to shrink, ${mb(it.totalBytes)} to an ESTIMATED ${mb(it.estimatedTotalAfter)}" },
                    ) { vm.chooseSize(SizeChoice.Suggested(px)) }
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    RadioButton(
                        selected = vm.size == SizeChoice.Custom,
                        onClick = { vm.chooseSize(SizeChoice.Custom) },
                        enabled = idle,
                        colors = RadioButtonDefaults.colors(selectedColor = p.accent),
                    )
                    Body("Custom:")
                    Spacer(Modifier.width(8.dp))
                    NumberField(vm.customSize, "e.g. 480", Modifier.width(110.dp)) { vm.setCustom(it) }
                    Spacer(Modifier.width(8.dp))
                    Body("pixels")
                }
                if (vm.size == SizeChoice.Custom) {
                    vm.targetSize()?.let { px ->
                        vm.summary(px)?.let {
                            Small("${it.overCount} to shrink, ${mb(it.totalBytes)} to an ESTIMATED ${mb(it.estimatedTotalAfter)}", Modifier.padding(start = 48.dp))
                        }
                    }
                }
                Small("Sizes after shrinking are estimates; the real result is shown when it's done.")
                Small("Smaller saves more space; art may look soft if shown full-screen.")
            }

            // 3. Backup
            StepCard(3, "Back up your originals", s3) {
                if (!vm.skipBackup) {
                    Body("FEMO copies the whole folder here first, before changing anything.")
                    SecondaryButton(if (vm.backup == null) "Choose backup location…" else "Change backup location…", enabled = idle) {
                        scope.launch {
                            val start = withContext(Dispatchers.IO) { backupPickerStart(context) }
                            pickBackup.launch(start)
                        }
                    }
                    if (vm.backupLabel.isNotEmpty()) Body(vm.backupLabel, color = p.weak)
                    if (vm.backup == null) {
                        Small("Opens in Download/$BACKUPS_FOLDER: just tap \"Use this folder\". Or pick another folder, like one on your SD card.")
                    }
                    Small(
                        "Skip backup",
                        Modifier
                            .clickable(enabled = idle) { vm.showSkipDialog = true }
                            .padding(vertical = 6.dp),
                    )
                } else {
                    Body("Backup skipped: originals can't be restored.", color = p.danger)
                    SecondaryButton("Make a backup after all", enabled = idle) { vm.undoSkip() }
                }
            }

            // 4. Preview and shrink
            StepCard(4, "Preview and shrink", s4) {
                val pv = vm.preview
                if (pv == null && idle && vm.result == null) PrimaryButton("Preview") { vm.startPreview() }
                if (vm.busy == Busy.Previewing) Working("Checking every file and the free space…")
                if (pv != null) {
                    Body("${n(pv.shrinkCount, "image", "images")} will be shrunk; " +
                        "${n(pv.fileCount - pv.shrinkCount, "other file", "other files")} stay as they are.")
                    Body("Folder: ${mb(pv.totalBytes)} now, ESTIMATED ${mb(pv.estimatedAfter)} after.")
                    Body("Free space: ${mb(pv.spaceNeeded)} needed, ${mb(pv.spaceAvailable)} available. OK")
                    val b = pv.backupFolder
                    if (b != null) {
                        Body("Your folder will be shrunk. A full backup is saved first to:\n${vm.backupLabel}/$b")
                    } else {
                        Body("Your folder will be shrunk WITHOUT a backup. Originals can't be restored.", color = p.danger)
                    }
                    if (idle) PrimaryButton("Shrink images") { vm.confirmRun = true }
                }
                if (vm.busy == Busy.Running) {
                    val what = if (vm.stage == RunStage.BACKING_UP) "Backing up" else "Shrinking"
                    val frac = if (vm.total > 0) vm.done.toFloat() / vm.total else 0f
                    Body("$what: ${vm.done} of ${vm.total} ${if (vm.stage == RunStage.BACKING_UP) "files" else "images"}")
                    LinearProgressIndicator(
                        progress = { frac },
                        modifier = Modifier.fillMaxWidth().height(8.dp),
                        color = p.accent,
                        trackColor = p.accentSoft,
                    )
                    Small("Keep FEMO open and the device charged. If it's interrupted, your backup stays safe.")
                }
            }

            ResultPanel(vm)

            vm.error?.let { Body(it, color = p.danger) }
            Spacer(Modifier.height(24.dp))
        }
    }

    if (vm.showHelp) HowItWorks(vm::closeHelp)
    vm.pastRuns?.let { PastRuns(vm, it) }

    // "Skip backup?" warning. "Go back" is the safe, highlighted choice.
    if (vm.showSkipDialog) {
        AlertDialog(
            onDismissRequest = { vm.showSkipDialog = false },
            title = { Text("Skip backup?", style = Type.heading) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Body("Your original images will be replaced and can't be restored.")
                    Body("Only skip if you already have a copy or don't have enough space.")
                }
            },
            confirmButton = { PrimaryButton("Go back") { vm.showSkipDialog = false } },
            dismissButton = { TextButton(onClick = { vm.confirmSkip() }) { Text("Skip anyway", style = Type.body, color = p.danger) } },
            containerColor = p.card,
        )
    }

    // Final confirmation before changing anything.
    if (vm.confirmRun) {
        val b = vm.preview?.backupFolder
        AlertDialog(
            onDismissRequest = { vm.confirmRun = false },
            title = { Text("Shrink images now?", style = Type.heading) },
            text = {
                Body(
                    if (b != null) "A full backup is saved to\n${vm.backupLabel}/$b\nand then your folder is shrunk."
                    else "Your folder will be shrunk without a backup.",
                )
            },
            confirmButton = { PrimaryButton("Shrink") { vm.startRun() } },
            dismissButton = { TextButton(onClick = { vm.confirmRun = false }) { Text("Cancel", style = Type.body) } },
            containerColor = p.card,
        )
    }

    // Log viewer, with sharing (for help or bug reports).
    vm.logToShow?.let { (name, text) ->
        val runId = name.removePrefix("FEMO-run-").substringBefore("-README")
        AlertDialog(
            onDismissRequest = { vm.logToShow = null },
            title = { Text("Log", style = Type.heading) },
            text = {
                Box(Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState())) {
                    Text(text, style = Type.small.copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace), color = p.text)
                }
            },
            confirmButton = { TextButton(onClick = { vm.logToShow = null }) { Text("Close", style = Type.body) } },
            dismissButton = {
                TextButton(onClick = {
                    val uris = ArrayList(vm.logFiles(runId).map {
                        FileProvider.getUriForFile(context, "${context.packageName}.logs", it)
                    })
                    val send = Intent(Intent.ACTION_SEND_MULTIPLE).apply {
                        type = "text/*"
                        putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
                        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    }
                    context.startActivity(Intent.createChooser(send, "Share FEMO log"))
                }) { Text("Share", style = Type.body) }
            },
            containerColor = p.card,
        )
    }
}

@Composable
private fun ResultPanel(vm: FemoViewModel) {
    val p = LocalPalette.current
    vm.result?.let { r ->
        Card {
            Text("Done", style = Type.heading, color = p.ok)
            Body("Shrunk ${n(r.shrunk, "image", "images")}. Folder: ${mb(r.bytesBefore)} to ${mb(r.bytesAfter)} (actual).")
            if (r.keptOriginal > 0uL) {
                Body("${n(r.keptOriginal, "image", "images")} kept at original size (shrinking would have made " +
                    "${if (r.keptOriginal == 1uL) "it" else "them"} bigger).")
            }
            if (r.unreadable > 0uL) {
                Body("${n(r.unreadable, "image", "images")} couldn't be read and ${if (r.unreadable == 1uL) "was" else "were"} left as is.")
            }
            if (r.failed > 0uL) Body("${n(r.failed, "image", "images")} couldn't be written. See the log.", color = p.danger)
            val b = r.backupFolder
            if (b != null) {
                Body("Backup: ${vm.backupLabel}/$b")
                Small("To undo: delete the shrunk folder and move the backup into its place. No renaming needed.")
            } else {
                Body("No backup was made.")
            }
            SecondaryButton("Open log") { vm.showLog(r.readmeName) }
        }
    }
    vm.runError?.let { e ->
        Card {
            Body("The run failed: $e", color = p.danger)
            Small("Your originals are untouched until the backup is complete. The log has the details.")
        }
    }
}

@Composable
private fun InterruptedBanner(vm: FemoViewModel) {
    val p = LocalPalette.current
    Card {
        Text("A previous run didn't finish", style = Type.bold, color = p.warn)
        for (r in vm.interrupted) {
            Body("${r.mediaName} (${r.started}): stopped while ${r.stage} (${r.done} of ${r.total} ${r.unit}).")
            r.backup?.let { Body("Your full backup is in: $it") }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            vm.interrupted.firstOrNull()?.let { r -> SecondaryButton("Open log") { vm.showLog(r.readmeName) } }
            SecondaryButton("Dismiss") { vm.dismissInterrupted() }
        }
    }
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

@Composable
private fun Header(onHistory: () -> Unit, onHelp: () -> Unit) {
    val p = LocalPalette.current
    Row(Modifier.fillMaxWidth().padding(bottom = 4.dp), verticalAlignment = Alignment.Top) {
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text("FEMO", style = Type.title, color = p.accent)
            Text("FRONTEND MEDIA OPTIMIZER", style = Type.tagline, color = p.weak)
            Small("Shrink frontend artwork so it fits your handheld's screen.")
        }
        HistoryButton(onHistory)
        HelpButton(onHelp)
    }
}

/** Round clock-with-arrow button (like a browser's history): opens Past runs. */
@Composable
private fun HistoryButton(onClick: () -> Unit) {
    val p = LocalPalette.current
    Box(
        Modifier
            .size(44.dp)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "Past runs" },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(32.dp).border(2.dp, p.accent, CircleShape).background(p.accentSoft, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Canvas(Modifier.size(18.dp)) { drawHistoryIcon(p.accent) }
        }
    }
}

/** Clock face as an arc with a gap at the upper left, arrowhead turning back in
 *  time, and two clock hands. */
private fun DrawScope.drawHistoryIcon(color: Color) {
    val w = size.minDimension * 0.13f
    val r = size.minDimension / 2 - w
    val c = center
    // Angles: 0 = 3 o'clock, increasing clockwise. Gap from 180° to 240°.
    drawArc(
        color, startAngle = 240f, sweepAngle = 300f, useCenter = false,
        topLeft = Offset(c.x - r, c.y - r), size = Size(r * 2, r * 2),
        style = Stroke(width = w, cap = StrokeCap.Round),
    )
    // Arrowhead at the 240° end, pointing back (anticlockwise).
    val a = Math.toRadians(240.0)
    val tip = Offset(c.x + r * cos(a).toFloat(), c.y + r * sin(a).toFloat())
    val dir = Offset(sin(a).toFloat(), -cos(a).toFloat()) // anticlockwise tangent
    val side = Offset(-dir.y, dir.x)
    val len = r * 0.55f
    val head = Path().apply {
        moveTo(tip.x + dir.x * len * 0.6f, tip.y + dir.y * len * 0.6f)
        lineTo(tip.x - dir.x * len * 0.4f + side.x * len * 0.55f, tip.y - dir.y * len * 0.4f + side.y * len * 0.55f)
        lineTo(tip.x - dir.x * len * 0.4f - side.x * len * 0.55f, tip.y - dir.y * len * 0.4f - side.y * len * 0.55f)
        close()
    }
    drawPath(head, color)
    // Hands: 12 o'clock and about 4 o'clock.
    drawLine(color, c, Offset(c.x, c.y - r * 0.55f), strokeWidth = w, cap = StrokeCap.Round)
    drawLine(color, c, Offset(c.x + r * 0.4f, c.y + r * 0.25f), strokeWidth = w, cap = StrokeCap.Round)
}

/** Every run, newest first, with its result and log. */
@Composable
private fun PastRuns(vm: FemoViewModel, runs: List<PastRun>) {
    val p = LocalPalette.current
    AlertDialog(
        onDismissRequest = vm::closePastRuns,
        title = { Text("Past runs", style = Type.heading) },
        text = {
            if (runs.isEmpty()) {
                Body("No runs yet. Each run's log shows up here.")
            } else {
                Column(Modifier.heightIn(max = 460.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    for (r in runs) {
                        Column(
                            Modifier
                                .fillMaxWidth()
                                .border(1.dp, p.cardStroke, RoundedCornerShape(10.dp))
                                .padding(10.dp),
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text("${r.started.take(16)}  ·  ${r.mediaName}", style = Type.bold, color = p.text)
                            val (line, colour) = when {
                                r.interrupted -> "Didn't finish (stopped while ${r.stage})." to p.warn
                                r.error != null -> "Failed: ${r.error}" to p.danger
                                else -> (r.result ?: "Completed.") to p.text
                            }
                            Text(line, style = Type.small, color = colour)
                            Text(if (r.backup != null) "Backup made" else "No backup", style = Type.small, color = p.weak)
                            TextButton(onClick = { vm.showLog(r.readmeName) }) { Text("Open log", style = Type.body, color = p.accent) }
                        }
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = vm::closePastRuns) { Text("Close", style = Type.body) } },
        containerColor = p.card,
    )
}

/** Round "?" button: opens "How it works". */
@Composable
private fun HelpButton(onClick: () -> Unit) {
    val p = LocalPalette.current
    Box(
        Modifier
            .size(44.dp) // comfortable touch target
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "How it works" },
        contentAlignment = Alignment.Center,
    ) {
        Box(
            Modifier.size(32.dp).border(2.dp, p.accent, CircleShape).background(p.accentSoft, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Text("?", style = Type.heading.copy(fontSize = 14.sp), color = p.accent)
        }
    }
}

/** What FEMO does, in four steps. Same text as the Windows app. */
@Composable
private fun HowItWorks(onClose: () -> Unit) {
    val p = LocalPalette.current
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("How it works", style = Type.heading) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                for ((i, line) in HOW_IT_WORKS.withIndex()) {
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("${i + 1}", style = Type.bold, color = p.accent)
                        Body(line)
                    }
                }
                Small(UNDO_HINT)
            }
        },
        confirmButton = { PrimaryButton("Got it", onClose) },
        containerColor = p.card,
    )
}

@Composable
private fun StepCard(number: Int, title: String, state: StepState, content: @Composable () -> Unit) {
    val p = LocalPalette.current
    val stroke = if (state == StepState.Active) BorderStroke(1.5.dp, p.accent) else BorderStroke(1.dp, p.cardStroke)
    Column(
        Modifier
            .fillMaxWidth()
            .border(stroke, RoundedCornerShape(12.dp))
            .background(p.card, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Badge(number, state)
            Text(title, style = Type.heading, color = if (state == StepState.Locked) p.weak else p.text)
        }
        if (state != StepState.Locked) content()
    }
}

/** Numbered circle: outline when locked, accent when active, filled when done. */
@Composable
private fun Badge(number: Int, state: StepState) {
    val p = LocalPalette.current
    val (fill, ring, text) = when (state) {
        StepState.Locked -> Triple(Color.Transparent, p.weak, p.weak)
        StepState.Active -> Triple(p.accentSoft, p.accent, p.accent)
        StepState.Done -> Triple(p.accent, p.accent, Color.White)
    }
    Box(
        Modifier.size(28.dp).border(2.dp, ring, CircleShape).background(fill, CircleShape),
        contentAlignment = Alignment.Center,
    ) {
        Text(number.toString(), style = Type.bold.copy(fontSize = Type.small.fontSize), color = text)
    }
}

@Composable
private fun Card(content: @Composable () -> Unit) {
    val p = LocalPalette.current
    Column(
        Modifier
            .fillMaxWidth()
            .border(1.dp, p.cardStroke, RoundedCornerShape(12.dp))
            .background(p.card, RoundedCornerShape(12.dp))
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) { content() }
}

@Composable
private fun ChoiceRow(selected: Boolean, enabled: Boolean, title: String, detail: String?, onClick: () -> Unit) {
    val p = LocalPalette.current
    Row(
        Modifier
            .fillMaxWidth()
            .selectable(selected = selected, enabled = enabled, role = Role.RadioButton, onClick = onClick)
            .padding(vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        RadioButton(selected = selected, onClick = null, enabled = enabled, colors = RadioButtonDefaults.colors(selectedColor = p.accent))
        Spacer(Modifier.width(12.dp))
        Column {
            Text(title, style = Type.body, color = p.text)
            detail?.let { Text(it, style = Type.small, color = p.weak) }
        }
    }
}

@Composable
private fun NumberField(value: String, hint: String, modifier: Modifier = Modifier, onChange: (String) -> Unit) {
    val p = LocalPalette.current
    OutlinedTextField(
        value = value,
        onValueChange = onChange,
        modifier = modifier,
        singleLine = true,
        textStyle = Type.body.copy(color = p.text),
        placeholder = { Text(hint, style = Type.body, color = p.weak) },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
        colors = OutlinedTextFieldDefaults.colors(
            focusedBorderColor = p.accent,
            unfocusedBorderColor = p.cardStroke,
            focusedContainerColor = p.field,
            unfocusedContainerColor = p.field,
            cursorColor = p.accent,
        ),
    )
}

@Composable
private fun PrimaryButton(text: String, onClick: () -> Unit) {
    val p = LocalPalette.current
    Button(
        onClick = onClick,
        colors = ButtonDefaults.buttonColors(containerColor = p.accent, contentColor = Color.White),
        shape = RoundedCornerShape(8.dp),
    ) { Text(text, style = Type.bold) }
}

@Composable
private fun SecondaryButton(text: String, enabled: Boolean = true, onClick: () -> Unit) {
    val p = LocalPalette.current
    OutlinedButton(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(8.dp),
        border = BorderStroke(1.dp, p.cardStroke),
        colors = ButtonDefaults.outlinedButtonColors(containerColor = p.accentSoft, contentColor = p.text),
    ) { Text(text, style = Type.body) }
}

@Composable
private fun Working(text: String) {
    val p = LocalPalette.current
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = p.accent)
        Body(text)
    }
}

@Composable
private fun Body(text: String, color: Color? = null) {
    Text(text, style = Type.body, color = color ?: LocalPalette.current.text)
}

@Composable
private fun Small(text: String, modifier: Modifier = Modifier) {
    Text(text, style = Type.small, color = LocalPalette.current.weak, modifier = modifier, textAlign = TextAlign.Start)
}
