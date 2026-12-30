package dev.lira.app

import android.app.Application
import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.lira_mobile.Lira
import uniffi.lira_mobile.LiraListener
import uniffi.lira_mobile.LiveText
import uniffi.lira_mobile.RecordingState

class LiraApp : Application() {
    override fun onCreate() {
        super.onCreate()
        Hub.open(this)
    }
}

data class Progress(val label: String, val fraction: Float)

/** Estado de la app que comparten las pantallas y el servicio. Solo se toca en el hilo principal. */
object Hub : LiraListener {
    lateinit var lira: Lira
        private set
    private lateinit var app: Context
    private val main = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    /** Cambia con cada escritura en la base: las pantallas recargan lo que muestran. */
    var version by mutableIntStateOf(0)
        private set
    val progress = mutableStateMapOf<String, Progress>()

    /** Mensaje pendiente de mostrar. */
    var message by mutableStateOf<String?>(null)
    var modelsReady by mutableStateOf(true)
        private set
    var downloading by mutableStateOf(false)
        private set

    /** Grabación en curso; la escribe `RecorderService`. */
    var recording by mutableStateOf<String?>(null)
    var paused by mutableStateOf(false)
    var pauseReason by mutableStateOf<String?>(null)
    var elapsed by mutableFloatStateOf(0f)
    var level by mutableFloatStateOf(0f)

    var liveOn by mutableStateOf(false)
        private set
    val liveLines = mutableStateListOf<String>()
    var livePartial by mutableStateOf("")
        private set
    var liveStatus by mutableStateOf<String?>(null)
        private set

    fun open(app: Application) {
        this.app = app
        lira = Lira.open(app.filesDir.path, this)
        modelsReady = lira.modelsReady()
        changed()
    }

    /** Ejecuta `block` fuera del hilo principal y muestra el error si falla. */
    fun run(block: () -> Unit) {
        scope.launch {
            try {
                withContext(Dispatchers.IO) { block() }
            } catch (e: Exception) {
                message = e.message
            }
        }
    }

    fun downloadModels() {
        if (downloading) return
        downloading = true
        scope.launch {
            try {
                withContext(Dispatchers.IO) { lira.downloadModels() }
            } catch (e: Exception) {
                message = "No se pudo descargar el modelo: ${e.message}"
            }
            downloading = false
            progress.remove("")
            modelsReady = lira.modelsReady()
        }
    }

    fun resetLive(on: Boolean) {
        liveOn = on
        liveLines.clear()
        livePartial = ""
        liveStatus = if (on) "Preparando el texto en vivo…" else null
    }

    override fun changed() {
        main.post {
            version++
            scope.launch {
                val busy = withContext(Dispatchers.IO) {
                    lira.recordings("").filter {
                        it.state == RecordingState.Transcribing || it.state == RecordingState.Summarizing
                    }.map { it.id }
                }
                progress.keys.filter { it.isNotEmpty() && it !in busy }.forEach { progress.remove(it) }
                // Una transcripción también puede haber descargado el modelo.
                if (!modelsReady) modelsReady = lira.modelsReady()
                if (recording == null) RecorderService.work(app, busy.isNotEmpty())
            }
        }
    }

    override fun progress(id: String, label: String, fraction: Float) {
        main.post { progress[id] = Progress(label, fraction) }
    }

    override fun live(text: LiveText) {
        main.post {
            when (text) {
                is LiveText.Status -> liveStatus = text.text
                is LiveText.Ready -> liveStatus = null
                is LiveText.Commit -> {
                    liveLines.add(text.text)
                    livePartial = ""
                }
                is LiveText.Partial -> livePartial = text.text
            }
        }
    }

    override fun error(message: String) {
        main.post { this.message = message }
    }
}
