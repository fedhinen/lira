package dev.lira.app

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp

private val PROVIDERS = listOf("openai" to "OpenAI", "anthropic" to "Anthropic", "bedrock" to "Bedrock")
private val LANGUAGES = listOf("auto" to "Automático", "es" to "Español", "en" to "Inglés")

fun providerName(id: String) = PROVIDERS.first { it.first == id }.second

private fun set(key: String, value: String) = Hub.run { Hub.lira.setSetting(key, value) }

@Composable
fun SettingsScreen(onBack: () -> Unit) {
    var provider by remember { mutableStateOf(Hub.lira.provider(null).id) }
    var language by remember { mutableStateOf(Hub.lira.setting("language") ?: "auto") }
    var live by remember { mutableStateOf(Hub.lira.setting("live") == "on") }
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(4.dp), verticalAlignment = Alignment.CenterVertically) {
            IconAction(Icons.Back, "Volver", onClick = onBack)
            Text("Ajustes", style = MaterialTheme.typography.titleLarge)
        }
        Column(Modifier.verticalScroll(rememberScrollState()).padding(16.dp), Arrangement.spacedBy(28.dp)) {
            Section("Resumen", "Quién genera el título y el resumen cuando lo pides.") {
                Segmented(PROVIDERS, provider) {
                    provider = it
                    set("provider", it)
                }
                key(provider) { ProviderFields(provider) }
            }
            Section("Grabación", "Al detener, el audio se transcribe en tu teléfono. El idioma se aplica a las grabaciones nuevas.") {
                Segmented(LANGUAGES, language) {
                    language = it
                    set("language", it)
                }
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Column(Modifier.weight(1f)) {
                        Text("Texto en vivo", style = MaterialTheme.typography.labelLarge)
                        Caption("Muestra el texto mientras grabas. Gasta más batería.")
                    }
                    Switch(live, {
                        live = it
                        set("live", if (it) "on" else "off")
                    })
                }
            }
            Caption("El audio no sale de tu teléfono. Al resumir, la transcripción y tus notas se envían a ${providerName(provider)}.")
        }
    }
}

@Composable
private fun ProviderFields(id: String) {
    val context = LocalContext.current
    val saved = remember { Hub.lira.provider(id) }
    var model by remember { mutableStateOf(saved.model) }
    var limit by remember { mutableStateOf(saved.contextLimit.toString()) }
    var region by remember { mutableStateOf(saved.region) }
    var key by remember { mutableStateOf("") }
    var hasKey by remember { mutableStateOf(Keys.has(context, id)) }
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                key, { key = it }, Modifier.weight(1f), label = { Text(if (id == "bedrock") "API key de Bedrock" else "Clave de API") },
                placeholder = { Text("Pega la clave", color = Tertiary) }, singleLine = true, shape = Control,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            )
            SecondaryButton("Guardar", enabled = key.isNotBlank()) {
                try {
                    Keys.set(context, id, key)
                    key = ""
                    hasKey = true
                } catch (e: Exception) {
                    Hub.message = "No se pudo guardar la clave: ${e.message}"
                }
            }
        }
        if (hasKey) Status(Success, "Clave guardada y cifrada en el teléfono") else Status(Warning, "Falta la clave")
        Field("Modelo", model) {
            model = it
            set("model.$id", it.trim())
        }
        if (id == "openai" && model.isBlank()) Status(Warning, "Escribe el modelo que quieres usar")
        if (id == "bedrock") {
            Field("Región (p. ej. us-east-1)", region) {
                region = it
                set("aws_region", it.trim())
            }
        }
        Field("Límite de contexto (tokens)", limit, KeyboardType.Number) {
            limit = it.filter(Char::isDigit)
            set("context_limit.$id", limit)
        }
    }
}

@Composable
private fun Field(label: String, value: String, type: KeyboardType = KeyboardType.Ascii, onChange: (String) -> Unit) =
    OutlinedTextField(
        value, onChange, Modifier.fillMaxWidth(), label = { Text(label) }, singleLine = true, shape = Control,
        keyboardOptions = KeyboardOptions(keyboardType = type, autoCorrectEnabled = false),
    )

@Composable
private fun Section(title: String, help: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Column {
            Text(title, style = MaterialTheme.typography.labelLarge)
            Caption(help)
        }
        content()
    }
}

@Composable
fun Segmented(options: List<Pair<String, String>>, selected: String, onSelect: (String) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        options.forEachIndexed { i, (id, label) ->
            SegmentedButton(
                id == selected, { onSelect(id) }, SegmentedButtonDefaults.itemShape(i, options.size, Control), icon = {},
            ) { Text(label, maxLines = 1, style = MaterialTheme.typography.bodySmall) }
        }
    }
}
