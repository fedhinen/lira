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
import androidx.compose.foundation.layout.height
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
import androidx.compose.material3.TextButton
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
        TopBar("Grabaciones") { IconAction(Icons.Settings, "Ajustes", onClick = onSettings) }
        OutlinedTextField(
            query, { query = it }, Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
            placeholder = { Text("Buscar", color = Tertiary) },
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
            val list = recordings
            if (list != null && list.isEmpty()) item {
                if (query.isBlank()) EmptyState("Aún no hay grabaciones", "Pulsa el botón rojo para empezar.")
                else EmptyState("Nada coincide", "Prueba con otra palabra.")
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

/** Primera ejecución: descargar el modelo o dejarlo para después. */
@Composable
fun SetupScreen(onSkip: () -> Unit) {
    Column(Modifier.fillMaxSize()) {
        TopBar("Prepara la transcripción")
        Column(Modifier.padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
            Text(
                "Lira transcribe en tu teléfono con un modelo de 38\u00A0MB. Se descarga una vez y funciona sin conexión.",
                Modifier.padding(bottom = 16.dp), style = MaterialTheme.typography.bodyLarge,
            )
            // El avance ocupa el sitio del botón: nada se mueve.
            Box(Modifier.fillMaxWidth().height(56.dp), Alignment.Center) {
                if (Hub.downloading) {
                    LinearProgressIndicator(
                        { Hub.progress[""]?.fraction ?: 0f },
                        Modifier.fillMaxWidth().semantics { contentDescription = "Descargando el modelo" },
                    )
                } else {
                    PrimaryButton("Descargar", Modifier.fillMaxWidth(), onClick = Hub::downloadModels)
                }
            }
            TextButton(onSkip, Modifier.fillMaxWidth()) { Text("Ahora no") }
        }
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
            StateLabel(r.state, Hub.progress[r.id])
        }
    }
}
