package dev.lira.app

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.time.LocalDate
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import uniffi.lira_mobile.Recording
import uniffi.lira_mobile.RecordingState

@Composable
fun ListScreen(onOpen: (String) -> Unit, onSettings: () -> Unit) {
    var query by rememberSaveable { mutableStateOf("") }
    val recordings by produceState<List<Recording>?>(null, query, Hub.version) {
        value = withContext(Dispatchers.IO) {
            runCatching { Hub.lira.recordings(query) }.getOrElse {
                Hub.error("No se pudo leer la lista: ${it.message}")
                emptyList()
            }
        }
    }
    val record = rememberRecord()
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("Grabaciones", Modifier.weight(1f), style = MaterialTheme.typography.titleLarge)
            IconAction(Icons.Settings, "Ajustes", onClick = onSettings)
        }
        OutlinedTextField(
            query, { query = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            placeholder = { Text("Buscar en títulos, notas y texto", color = Tertiary) },
            leadingIcon = { Icon(Icons.Search, null, tint = Secondary) },
            trailingIcon = if (query.isEmpty()) null else {
                { IconAction(Icons.Close, "Borrar búsqueda") { query = "" } }
            },
            singleLine = true, shape = Control,
        )
        LazyColumn(
            Modifier.weight(1f).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp),
        ) {
            if (!Hub.modelsReady) item { ModelBanner() }
            val list = recordings
            if (list != null && list.isEmpty()) item {
                if (query.isBlank()) EmptyState("Aún no hay grabaciones", "Pulsa el botón rojo para hacer la primera. Se transcribe en tu teléfono al terminar.")
                else EmptyState("Nada coincide", "Prueba con otra palabra. No importan las tildes.")
            }
            // Al buscar, las mejores coincidencias van primero y no se agrupan por día.
            val groups = if (query.isBlank()) list.orEmpty().groupBy { day(it) } else mapOf("Resultados" to list.orEmpty())
            items(groups.entries.filter { it.value.isNotEmpty() }.toList(), key = { it.key }) { (day, rows) ->
                Group(day, rows.map { r -> { RecordingRow(r) { onOpen(r.id) } } })
            }
            item { Box(Modifier.size(1.dp)) }
        }
        Box(Modifier.fillMaxWidth().padding(vertical = 16.dp), Alignment.Center) { RecordButton(record) }
    }
}

@Composable
private fun RecordButton(onClick: () -> Unit) {
    Box(
        Modifier.size(72.dp).border(3.dp, Border, CircleShape).padding(7.dp).clip(CircleShape).background(Danger)
            .clickable(role = Role.Button, onClick = onClick).semantics { contentDescription = "Grabar" },
        Alignment.Center,
    ) { Icon(Icons.Mic, null, tint = Color.White) }
}

@Composable
private fun ModelBanner() {
    if (Hub.downloading) {
        val p = Hub.progress[""]
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Status(Accent, "Descargando el modelo de transcripción…", pulse = true)
            LinearProgressIndicator({ p?.fraction ?: 0f }, Modifier.fillMaxWidth())
        }
    } else {
        Banner(
            "Para transcribir hace falta descargar el modelo una vez (38 MB). Después funciona sin conexión.",
            "Descargar", Hub::downloadModels,
        )
    }
}

private fun day(r: Recording): String {
    val date = zoned(r.createdAt)
    val today = LocalDate.now()
    return when (date.toLocalDate()) {
        today -> "Hoy"
        today.minusDays(1) -> "Ayer"
        else -> date.text(if (date.year == today.year) "EEEE d 'de' MMMM" else "d 'de' MMMM 'de' yyyy")
            .replaceFirstChar { it.uppercase() }
    }
}

@Composable
private fun RecordingRow(r: Recording, onClick: () -> Unit) {
    Column(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(12.dp), Arrangement.spacedBy(3.dp)) {
        Text(r.name(), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
        r.snippet?.let { Caption(it.replace('\n', ' ')) }
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
            Caption("${zoned(r.createdAt).text("HH:mm")}  ·  ${clock(r.durationSec)}", Modifier.weight(1f))
            StateLabel(r.state, Hub.progress[r.id], r.hasSummary)
        }
        (r.state as? RecordingState.TranscriptionFailed)?.let { Caption(it.message, color = Danger) }
    }
}
