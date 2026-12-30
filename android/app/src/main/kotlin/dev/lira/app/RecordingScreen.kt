package dev.lira.app

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.lira_mobile.Note

@Composable
fun RecordingScreen(id: String) {
    val context = LocalContext.current
    val notes by produceState(emptyList<Note>(), id, Hub.version) {
        value = withContext(Dispatchers.IO) { runCatching { Hub.lira.detail(id).notes }.getOrDefault(value) }
    }
    var draft by rememberSaveable { mutableStateOf("") }
    var tab by rememberSaveable { mutableStateOf("live") }
    var draftAt by rememberSaveable { mutableFloatStateOf(0f) }
    // La nota lleva el momento en que se empezó a escribir.
    val save = {
        if (draft.isNotBlank()) {
            val note = Note(draftAt.toDouble(), draft.trim())
            draft = ""
            Hub.run { Hub.lira.addNote(id, note) }
        }
    }
    Column(Modifier.fillMaxSize().padding(16.dp), Arrangement.spacedBy(16.dp)) {
        Column(Modifier.fillMaxWidth(), Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally) {
            Status(if (Hub.paused) Warning else Danger, Hub.pauseReason ?: if (Hub.paused) "En pausa" else "Grabando", !Hub.paused)
            // El tiempo es lo único que hay que leer desde lejos: excede los 20 px de DESIGN.md.
            Text(clock(Hub.elapsed.toDouble()), fontSize = 48.sp, style = MaterialTheme.typography.titleLarge.copy(fontFeatureSettings = "tnum", lineHeight = 56.sp))
            Level()
        }
        if (Hub.liveOn) Segmented(listOf("live" to "En vivo", "notes" to if (notes.isEmpty()) "Notas" else "Notas (${notes.size})"), tab) { tab = it }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            if (Hub.liveOn && tab == "live") LiveTab() else NotesTab(notes)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                draft,
                {
                    if (draft.isBlank()) draftAt = Hub.elapsed
                    draft = it
                },
                Modifier.weight(1f), placeholder = { Text("Escribe una nota", color = Tertiary) }, maxLines = 4, shape = Control,
            )
            IconAction(Icons.Add, "Añadir nota", if (draft.isBlank()) Tertiary else Accent, save)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            SecondaryButton(if (Hub.paused) "Reanudar" else "Pausar", Modifier.weight(1f)) { RecorderService.togglePause(context) }
            PrimaryButton("Detener", Modifier.weight(1f)) {
                save()
                RecorderService.stop(context)
            }
        }
    }
}

// Las dos listas van al revés: se quedan en lo último sin mover a quien subió a leer.
@Composable
private fun LiveTab() {
    val lines = Hub.liveLines
    val style = MaterialTheme.typography.bodyLarge
    LazyColumn(Modifier.fillMaxSize(), reverseLayout = true, verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.Top)) {
        item(key = "partial") {
            val waiting = if (lines.isEmpty() && Hub.livePartial.isEmpty()) "Escuchando…" else ""
            Text(Hub.liveStatus ?: Hub.livePartial.ifEmpty { waiting }, color = Tertiary, style = style)
        }
        items(lines.size, key = { lines.size - 1 - it }) { Text(lines[lines.size - 1 - it], style = style) }
    }
}

@Composable
private fun NotesTab(notes: List<Note>) {
    if (notes.isEmpty()) Caption("Aún no hay notas.")
    LazyColumn(Modifier.fillMaxSize(), reverseLayout = true, verticalArrangement = Arrangement.spacedBy(10.dp, Alignment.Top)) {
        items(notes.asReversed()) { n ->
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Caption(clock(n.at), Modifier.padding(top = 3.dp), Tertiary)
                Text(n.text, style = MaterialTheme.typography.bodyLarge)
            }
        }
    }
}

@Composable
private fun Level() {
    // Raíz cuadrada: la voz normal ronda el 10 % del máximo y así se ve moverse.
    val level by animateFloatAsState(kotlin.math.sqrt(Hub.level), label = "nivel")
    Box(Modifier.fillMaxWidth(0.6f).height(4.dp).clip(Control).background(Hairline)) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(level.coerceIn(0f, 1f)).background(Ink))
    }
}
