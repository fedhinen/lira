package dev.lira.app

import android.content.Context
import android.content.Intent
import android.media.MediaPlayer
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.lira_mobile.Detail
import uniffi.lira_mobile.Note
import uniffi.lira_mobile.RecordingState
import uniffi.lira_mobile.Summary
import uniffi.lira_mobile.SummaryItem

private val TABS = listOf("summary" to "Resumen", "notes" to "Notas", "text" to "Texto")

/** `MediaPlayer` con estado de Compose. */
private class Player(path: String) {
    private val media: MediaPlayer? = try {
        MediaPlayer().apply {
            setDataSource(path)
            prepare()
            setOnCompletionListener { playing = false }
        }
    } catch (_: Exception) {
        null // Sin audio o ilegible: el reproductor no se muestra.
    }
    val duration = (media?.duration ?: 0) / 1000f
    val ready get() = media != null && duration > 0
    var playing by mutableStateOf(false)
        private set
    var position by mutableFloatStateOf(0f)
        private set

    fun toggle() {
        val m = media ?: return
        if (playing) m.pause() else m.start()
        playing = !playing
    }

    fun seek(secs: Float) {
        media?.seekTo((secs * 1000).toLong(), MediaPlayer.SEEK_CLOSEST)
        position = secs
    }

    fun playFrom(secs: Double) {
        if (!ready) return
        seek(secs.toFloat())
        if (!playing) toggle()
    }

    fun refresh() {
        media?.let { position = it.currentPosition / 1000f }
    }

    fun release() = media?.release()
}

@Composable
fun DetailScreen(id: String, onBack: () -> Unit) {
    val loaded by produceState<Result<Detail>?>(null, id, Hub.version) {
        value = withContext(Dispatchers.IO) { runCatching { Hub.lira.detail(id) } }
    }
    LaunchedEffect(loaded) { if (loaded?.isFailure == true) onBack() }
    val d = loaded?.getOrNull() ?: return
    val player = remember(d.audioPath) { Player(d.audioPath) }
    DisposableEffect(player) { onDispose { player.release() } }
    LaunchedEffect(player.playing) {
        while (player.playing) {
            player.refresh()
            delay(200)
        }
    }
    var tab by rememberSaveable(id) { mutableStateOf(TABS[0].first) }
    var cited by remember { mutableStateOf<UInt?>(null) }
    val textList = rememberLazyListState()
    val scope = rememberCoroutineScope()
    val jump = { phrase: UInt ->
        cited = phrase
        tab = "text"
        scope.launch { textList.scrollToItem(d.phrases.indexOfFirst { it.id == phrase }.coerceAtLeast(0)) }
        Unit
    }
    var asking by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        Header(d, onBack) { asking = true }
        Column(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(12.dp)) {
            if (player.ready) PlayerBar(player)
            Problem(d) { asking = true }
            Segmented(TABS, tab) { tab = it }
        }
        Box(Modifier.weight(1f).padding(top = 12.dp)) {
            when (tab) {
                "summary" -> SummaryTab(d, jump) { asking = true }
                "notes" -> NotesTab(d, player.position) { player.playFrom(it) }
                else -> TextTab(d, player, textList, cited)
            }
        }
    }
    if (asking) SummarizeDialog(d) { asking = false }
}

@Composable
private fun Header(d: Detail, onBack: () -> Unit, onSummarize: () -> Unit) {
    val context = LocalContext.current
    val r = d.recording
    var menu by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    val busy = r.state == RecordingState.Transcribing || r.state == RecordingState.Summarizing
    val subtitle = "${zoned(r.createdAt).text("d 'de' MMMM, HH:mm")}  ·  ${clock(r.durationSec)}"
    // El avance sustituye a la fecha: la cabecera no cambia de alto.
    TopBar(r.name(), onBack, below = { if (busy) StateLabel(r.state, Hub.progress[r.id]) else Caption(if (r.title.isNullOrBlank()) clock(r.durationSec) else subtitle) }) {
        Box {
            IconAction(Icons.More, "Más acciones") { menu = true }
            DropdownMenu(menu, { menu = false }) {
                val item = @Composable { label: String, enabled: Boolean, action: () -> Unit ->
                    DropdownMenuItem({ Text(label) }, enabled = enabled, onClick = {
                        menu = false
                        action()
                    })
                }
                item("Renombrar", true) { renaming = true }
                item(if (r.hasSummary) "Resumir de nuevo" else "Resumir", !busy && d.phrases.isNotEmpty(), onSummarize)
                item("Transcribir de nuevo", !busy) { Hub.run { Hub.lira.transcribe(r.id) } }
                item("Compartir texto", !busy) {
                    Hub.run { shareText(context, r.id, r.name(), subtitle) }
                }
                item("Compartir audio", true) { Hub.run { shareAudio(context, d.audioPath, r.name()) } }
                DropdownMenuItem({ Text("Eliminar", color = Danger) }, enabled = !busy, onClick = {
                    menu = false
                    deleting = true
                })
            }
        }
    }
    if (renaming) TextDialog("Renombrar", "Título", r.name(), "Guardar", { renaming = false }) {
        if (it.isNotBlank()) Hub.run { Hub.lira.setTitle(r.id, it) }
    }
    if (deleting) AlertDialog(
        { deleting = false },
        title = { Text("¿Eliminar la grabación?", style = MaterialTheme.typography.titleLarge) },
        text = { Text("Se borra todo: audio, texto, notas y resumen. No se puede deshacer.") },
        confirmButton = {
            TextButton({
                deleting = false
                Hub.run { Hub.lira.delete(r.id) } // Al recargar no existe y se vuelve a la lista.
            }) { Text("Eliminar", color = Danger) }
        },
        dismissButton = { TextButton({ deleting = false }) { Text("Cancelar") } },
    )
}

/** Nombre de archivo a partir del título, sin caracteres que otras apps rechacen. */
private fun fileName(title: String, ext: String) =
    title.replace(Regex("[\\\\/:*?\"<>|\\p{Cntrl}]"), "-").take(80).trim() + ext

private fun share(c: Context, uri: Uri, type: String) {
    val send = Intent(Intent.ACTION_SEND).setType(type).putExtra(Intent.EXTRA_STREAM, uri)
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
    send.clipData = android.content.ClipData.newRawUri(null, uri)
    c.startActivity(Intent.createChooser(send, null))
}

private fun shareText(c: Context, id: String, title: String, subtitle: String) {
    val dir = File(c.cacheDir, "export").apply {
        deleteRecursively()
        mkdirs()
    }
    val file = File(dir, fileName(title, ".md"))
    file.writeText(Hub.lira.exportMarkdown(id, title, subtitle))
    share(c, FileProvider.getUriForFile(c, "dev.lira.app.files", file), "text/markdown")
}

private fun shareAudio(c: Context, path: String, title: String) =
    share(c, FileProvider.getUriForFile(c, "dev.lira.app.files", File(path), fileName(title, ".wav")), "audio/x-wav")

@Composable
private fun PlayerBar(p: Player) {
    Row(
        Modifier.fillMaxWidth().clip(Container).background(Surface).border(1.dp, Hairline, Container).padding(end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconAction(if (p.playing) Icons.Pause else Icons.Play, if (p.playing) "Pausar" else "Reproducir", Ink, p::toggle)
        Slider(p.position.coerceIn(0f, p.duration), p::seek, Modifier.weight(1f), valueRange = 0f..p.duration)
        Caption("${clock(p.position.toDouble())} / ${clock(p.duration.toDouble())}", Modifier.padding(start = 10.dp))
    }
}

@Composable
private fun Problem(d: Detail, onSummarize: () -> Unit) {
    when (val s = d.recording.state) {
        is RecordingState.TranscriptionFailed -> Banner("No se pudo transcribir: ${s.message}", "Reintentar") {
            Hub.run { Hub.lira.transcribe(d.recording.id) }
        }
        is RecordingState.SummaryFailed -> Banner("No se pudo resumir: ${s.message}", "Reintentar", onSummarize)
        else -> {}
    }
}

@Composable
private fun SummarizeDialog(d: Detail, onClose: () -> Unit) {
    val context = LocalContext.current
    val provider = remember { Hub.lira.provider(null).id }
    TextDialog(
        if (d.recording.hasSummary) "Resumir de nuevo" else "Resumir",
        "Instrucciones (opcional)", "", "Resumir", onClose,
        help = "La transcripción y tus notas se envían a ${providerName(provider)}.",
    ) { instructions ->
        Hub.run { Hub.lira.summarize(d.recording.id, Keys.get(context, provider), instructions) }
    }
}

@Composable
private fun SummaryTab(d: Detail, onCite: (UInt) -> Unit, onSummarize: () -> Unit) {
    val s = d.summary
    // Numeradas por primera aparición, en el orden en que se pintan.
    val cites = remember(d) {
        val ids = d.phrases.map { it.id }.toSet()
        val all = s?.run { actionItems + decisions + keyPoints }.orEmpty()
        all.flatMap { it.citations }.filter { it in ids }.distinct().withIndex().associate { it.value to it.index + 1 }
    }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(20.dp)) {
        if (s == null) item {
            when {
                d.recording.state == RecordingState.Summarizing ->
                    EmptyState("Resumiendo…", "Puedes salir de la app.")
                d.phrases.isEmpty() && d.recording.state == RecordingState.Ready ->
                    EmptyState("No se detectó voz", "No hay nada que resumir.")
                d.phrases.isEmpty() -> EmptyState("Aún no hay resumen", "Primero hace falta la transcripción.")
                else -> EmptyState("Aún no hay resumen", "Saca las tareas, las decisiones y los puntos clave.") {
                    PrimaryButton("Resumir", onClick = onSummarize)
                }
            }
        } else {
            item { Text(s.text, style = MaterialTheme.typography.bodyLarge) }
            if (s.actionItems.isNotEmpty()) item { Actions(d, s, cites, onCite) }
            for ((title, list) in listOf("Decisiones" to s.decisions, "Puntos clave" to s.keyPoints)) {
                if (list.isNotEmpty()) item {
                    Group(title, list.map { i ->
                        {
                            val first = i.citations.firstOrNull { it in cites }
                            val open = if (first == null) Modifier else Modifier.clickable(onClickLabel = "Ir a la frase") { onCite(first) }
                            Column(Modifier.fillMaxWidth().then(open).padding(12.dp)) { Item(i, cites, onCite) }
                        }
                    })
                }
            }
        }
        item { Box(Modifier.padding(bottom = 24.dp)) }
    }
}

@Composable
private fun Actions(d: Detail, s: Summary, cites: Map<UInt, Int>, onCite: (UInt) -> Unit) {
    Group("Tareas", s.actionItems.mapIndexed { i, a ->
        {
            val done = i.toUInt() in d.done
            Row(
                Modifier.toggleable(done, role = Role.Checkbox) { checked ->
                    val next = if (checked) d.done + i.toUInt() else d.done - i.toUInt()
                    Hub.run { Hub.lira.setDone(d.recording.id, next) }
                }.padding(12.dp),
                Arrangement.spacedBy(12.dp), Alignment.CenterVertically,
            ) {
                Checkbox(done, null)
                Column(Modifier.weight(1f)) { Item(a, cites, onCite, done) }
            }
        }
    })
}

@Composable
private fun Item(i: SummaryItem, cites: Map<UInt, Int>, onCite: (UInt) -> Unit, done: Boolean = false) {
    Text(
        i.text, color = if (done) Tertiary else Ink, style = MaterialTheme.typography.bodyMedium,
        textDecoration = if (done) TextDecoration.LineThrough else null,
    )
    i.owner?.let { Caption(it) }
    val shown = i.citations.filter { it in cites }.distinct()
    if (shown.isNotEmpty()) FlowRow {
        shown.forEach { id ->
            Box(
                Modifier.widthIn(min = 40.dp).clickable(onClickLabel = "Ir a la frase", role = Role.Button) { onCite(id) }
                    .padding(vertical = 8.dp),
            ) {
                Text(
                    "${cites[id]}", Modifier.widthIn(min = 28.dp).clip(Control).background(TileNeutral).padding(horizontal = 8.dp, vertical = 3.dp),
                    color = Secondary, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodySmall,
                )
            }
        }
    }
}

@Composable
private fun NotesTab(d: Detail, position: Float, onPlay: (Double) -> Unit) {
    /** Índice de la nota que se edita; `d.notes.size` es una nueva. */
    var editing by remember { mutableStateOf<Int?>(null) }
    LazyColumn(Modifier.fillMaxSize().padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
        item {
            if (d.notes.isEmpty()) EmptyState("Sin notas", "Lo que anotes pesa más en el resumen.")
            else Group(null, d.notes.mapIndexed { i, n ->
                {
                    Row(Modifier.clickable(onClickLabel = "Editar") { editing = i }, verticalAlignment = Alignment.CenterVertically) {
                        TextButton({ onPlay(n.at) }) { Text(clock(n.at)) }
                        Text(n.text, Modifier.weight(1f).padding(end = 12.dp, top = 12.dp, bottom = 12.dp), style = MaterialTheme.typography.bodyMedium)
                    }
                }
            })
        }
        item { SecondaryButton("Añadir nota") { editing = d.notes.size } }
    }
    editing?.let { i ->
        val old = d.notes.getOrNull(i)
        TextDialog(
            if (old == null) "Nueva nota" else "Editar nota", "Nota", old?.text.orEmpty(), "Guardar", { editing = null },
            help = if (old == null) "Se guarda en ${clock(position.toDouble())}." else "Déjala vacía para borrarla.",
        ) { text ->
            val rest = d.notes.filterIndexed { j, _ -> j != i }
            val note = Note(old?.at ?: position.toDouble(), text.trim())
            val notes = if (text.isBlank()) rest else (rest + note).sortedBy { it.at }
            Hub.run { Hub.lira.setNotes(d.recording.id, notes) }
        }
    }
}

@Composable
private fun TextTab(d: Detail, player: Player, state: LazyListState, cited: UInt?) {
    if (d.phrases.isEmpty()) {
        Box(Modifier.padding(horizontal = 16.dp)) {
            when (d.recording.state) {
                RecordingState.Transcribing -> EmptyState("Transcribiendo…", "Puedes salir de la app.")
                is RecordingState.TranscriptionFailed -> EmptyState("Sin transcripción", "El audio está guardado.")
                else -> EmptyState("No se detectó voz", "El audio está guardado.")
            }
        }
        return
    }
    LazyColumn(Modifier.fillMaxSize(), state) {
        items(d.phrases, key = { it.id.toInt() }) { p ->
            val now = player.playing && player.position >= p.start && player.position < p.end
            Row(
                Modifier.fillMaxWidth().background(if (now || p.id == cited) AccentSoft else Ground)
                    .clickable(onClickLabel = "Reproducir desde aquí") { player.playFrom(p.start) }
                    .padding(horizontal = 16.dp, vertical = 10.dp),
                Arrangement.spacedBy(12.dp),
            ) {
                Caption(clock(p.start), Modifier.padding(top = 3.dp), Tertiary)
                Text(p.text, style = MaterialTheme.typography.bodyLarge)
            }
        }
    }
}

@Composable
private fun TextDialog(
    title: String, label: String, initial: String, action: String, onClose: () -> Unit,
    help: String? = null, onDone: (String) -> Unit,
) {
    var text by rememberSaveable { mutableStateOf(initial) }
    AlertDialog(
        onClose,
        title = { Text(title, style = MaterialTheme.typography.titleLarge) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth(), label = { Text(label) }, maxLines = 6, shape = Control)
                help?.let { Caption(it) }
            }
        },
        confirmButton = {
            TextButton({
                onClose()
                onDone(text)
            }) { Text(action) }
        },
        dismissButton = { TextButton(onClose) { Text("Cancelar") } },
    )
}
