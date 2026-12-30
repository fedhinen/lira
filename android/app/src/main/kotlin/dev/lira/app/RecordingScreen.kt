package dev.lira.app

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth(),
            state = rememberLazyListState().also { state ->
                LaunchedEffect(Hub.liveLines.size, notes.size) {
                    state.scrollToItem(Int.MAX_VALUE)
                }
            },
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            itemsIndexed(notes) { _, n ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Caption(clock(n.at), color = Tertiary)
                    Text(n.text, style = MaterialTheme.typography.bodyMedium)
                }
            }
            if (Hub.liveOn) item {
                Column(Modifier.fillMaxWidth().clip(Container).background(Surface).border(1.dp, Hairline, Container).padding(12.dp), Arrangement.spacedBy(6.dp)) {
                    Caption("Texto en vivo (vista previa)")
                    Hub.liveLines.takeLast(LIVE_LINES).forEach { Text(it, style = MaterialTheme.typography.bodyMedium) }
                    if (Hub.livePartial.isNotEmpty()) Text(Hub.livePartial, color = Tertiary, style = MaterialTheme.typography.bodyMedium)
                    val waiting = if (Hub.liveLines.isEmpty() && Hub.livePartial.isEmpty()) "Escuchando…" else null
                    (Hub.liveStatus ?: waiting)?.let { Caption(it) }
                }
            }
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

/** El texto completo llega al detener; en vivo basta con lo último. */
private const val LIVE_LINES = 30

@Composable
private fun Level() {
    // Raíz cuadrada: la voz normal ronda el 10 % del máximo y así se ve moverse.
    val level by animateFloatAsState(kotlin.math.sqrt(Hub.level), label = "nivel")
    Box(Modifier.fillMaxWidth(0.6f).height(4.dp).clip(Control).background(Hairline)) {
        Box(Modifier.fillMaxHeight().fillMaxWidth(level.coerceIn(0f, 1f)).background(Ink))
    }
}
