package dev.lira.app

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import java.time.Instant
import java.time.ZoneId
import java.time.ZonedDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent { LiraTheme { App() } }
    }
}

private const val HOME = ""
private const val SETTINGS = "settings"

@Composable
private fun App() {
    /** Vacía (lista), `SETTINGS` o el id de una grabación. */
    var route by rememberSaveable { mutableStateOf(HOME) }
    var shown by rememberSaveable { mutableStateOf<String?>(null) }
    var skipped by remember { mutableStateOf(Hub.lira.setting("setup") != null) }
    val recording = Hub.recording
    // Al empezar se abre la pantalla de grabar; al detener, la grabación recién hecha.
    LaunchedEffect(recording) {
        if (recording != null) shown = recording
        else shown?.let {
            route = it
            shown = null
        }
    }
    val snackbar = remember { SnackbarHostState() }
    LaunchedEffect(Hub.message) {
        Hub.message?.let {
            snackbar.showSnackbar(it, "Cerrar", duration = SnackbarDuration.Long)
            Hub.message = null
        }
    }
    Box(Modifier.fillMaxSize().background(Ground).safeDrawingPadding()) {
        when {
            recording != null -> RecordingScreen(recording)
            !Hub.modelsReady && !skipped -> SetupScreen {
                skipped = true
                Hub.run { Hub.lira.setSetting("setup", "skipped") }
            }
            route == HOME -> ListScreen(onOpen = { route = it }, onSettings = { route = SETTINGS })
            else -> {
                BackHandler { route = HOME }
                if (route == SETTINGS) SettingsScreen { route = HOME } else DetailScreen(route) { route = HOME }
            }
        }
        SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter)) {
            Snackbar(it, containerColor = Ink, contentColor = Surface, actionColor = AccentSoft, shape = Container)
        }
    }
}

/** Pide lo que falte y empieza a grabar. Sin permiso de notificaciones se graba igual. */
@Composable
fun rememberRecord(): () -> Unit {
    val context = LocalContext.current
    var denied by remember { mutableStateOf(false) }
    val record = { RecorderService.record(context, Hub.lira.setting("live") == "on") }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        if (granted(context, Manifest.permission.RECORD_AUDIO)) record() else denied = true
    }
    if (denied) {
        AlertDialog(
            onDismissRequest = { denied = false },
            title = { Text("Falta el permiso del micrófono", style = MaterialTheme.typography.titleLarge) },
            text = { Text("Actívalo en Permisos → Micrófono.") },
            confirmButton = {
                TextButton({
                    denied = false
                    val app = Uri.fromParts("package", context.packageName, null)
                    context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app))
                }) { Text("Abrir ajustes") }
            },
            dismissButton = { TextButton({ denied = false }) { Text("Cancelar") } },
        )
    }
    return {
        val wanted = buildList {
            add(Manifest.permission.RECORD_AUDIO)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
        }
        if (granted(context, Manifest.permission.RECORD_AUDIO)) record() else ask.launch(wanted.toTypedArray())
    }
}

private fun granted(c: Context, permission: String) =
    c.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

private val ES = Locale.forLanguageTag("es")

fun zoned(createdAt: Long): ZonedDateTime = Instant.ofEpochSecond(createdAt).atZone(ZoneId.systemDefault())

fun ZonedDateTime.text(pattern: String): String = format(DateTimeFormatter.ofPattern(pattern, ES))

/** `mm:ss`, o `h:mm:ss` desde la hora. */
fun clock(secs: Double): String {
    val s = secs.coerceAtLeast(0.0).toInt()
    return if (s >= 3600) "%d:%02d:%02d".format(s / 3600, s / 60 % 60, s % 60) else "%02d:%02d".format(s / 60, s % 60)
}

/** Título guardado o, si no tiene, uno a partir de la fecha. */
fun uniffi.lira_mobile.Recording.name(): String =
    title?.takeIf { it.isNotBlank() } ?: "Grabación del ${zoned(createdAt).text("d MMM, HH:mm")}"
