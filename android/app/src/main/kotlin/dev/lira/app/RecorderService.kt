package dev.lira.app

import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioRecordingConfiguration
import android.media.MediaRecorder
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import kotlin.concurrent.thread

/**
 * Mantiene viva la app mientras se graba (tipo `microphone`) y mientras quedan transcripciones o
 * resúmenes (tipo `dataSync`).
 */
class RecorderService : Service() {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var wake: PowerManager.WakeLock
    private var mic: Mic? = null

    /** Último arranque atendido: `stopSelf` no hace nada si ya hay otro en camino. */
    private var startId = 0

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        instance = this
        val channel = NotificationChannel(CHANNEL, "Grabación", NotificationManager.IMPORTANCE_LOW)
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "lira:trabajo")
        @SuppressLint("WakelockTimeout") // Se suelta en onDestroy; una grabación no tiene límite.
        wake.acquire()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        this.startId = startId
        when (intent?.action) {
            RECORD -> record(intent.getBooleanExtra(LIVE, false))
            PAUSE -> togglePause(null)
            STOP -> stop()
            else -> {
                foreground()
                Hub.changed() // Los trabajos pudieron acabar antes de llegar aquí.
            }
        }
        return START_NOT_STICKY
    }

    private fun foreground() {
        val type = if (Hub.recording != null) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        } else {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        }
        try {
            startForeground(NOTIFICATION, notification(), type)
        } catch (_: IllegalStateException) {
            // Cupo diario de `dataSync` agotado o cambio de tipo no permitido: sigue como estaba.
        }
    }

    private fun record(live: Boolean) {
        if (Hub.recording != null) return
        try {
            // Primero el servicio en primer plano: sin él, Android no deja abrir el micrófono.
            startForeground(NOTIFICATION, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE)
            val id = Hub.lira.start(live)
            Hub.recording = id
            Hub.paused = false
            Hub.pauseReason = null
            Hub.elapsed = 0f
            Hub.resetLive(live)
        } catch (e: Exception) {
            Hub.message = "No se pudo grabar: ${e.message}"
            stopSelf(startId)
            return
        }
        try {
            mic = Mic()
        } catch (e: Exception) {
            Hub.message = "No se pudo abrir el micrófono: ${e.message}"
            stop()
            return
        }
        foreground()
    }

    private fun togglePause(reason: String?) {
        if (Hub.recording == null) return
        try {
            if (Hub.paused) {
                mic = Mic()
            } else {
                mic?.close()
                mic = null
            }
            Hub.lira.togglePause()
            Hub.paused = !Hub.paused
            Hub.pauseReason = reason
            Hub.level = 0f
        } catch (e: Exception) {
            mic?.close()
            mic = null
            Hub.message = "No se pudo reanudar: ${e.message}"
        }
        foreground()
    }

    private fun stop() {
        finish()
        // Sigue en primer plano para transcribir; `Hub.changed` lo para cuando no quede nada.
        foreground()
        Hub.changed()
    }

    private fun finish() {
        if (Hub.recording == null) return
        mic?.close()
        mic = null
        try {
            Hub.lira.stop()
        } catch (e: Exception) {
            Hub.message = "Al detener: ${e.message}"
        }
        Hub.recording = null
        Hub.level = 0f
    }

    /** Micrófono abierto: un hilo lee bloques de 100 ms y los entrega al núcleo. */
    private inner class Mic : AudioManager.AudioRecordingCallback() {
        @SuppressLint("MissingPermission") // La pantalla lo pide antes de grabar; si falta, falla abajo.
        private val rec = AudioRecord(
            MediaRecorder.AudioSource.MIC, RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT,
            // Dos segundos de margen por si el disco se atasca.
            maxOf(
                AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT),
                RATE * 4,
            ),
        )

        @Volatile
        private var open = true
        private val reader: Thread

        init {
            try {
                check(rec.state == AudioRecord.STATE_INITIALIZED) { "no está disponible" }
                rec.startRecording()
                check(rec.recordingState == AudioRecord.RECORDSTATE_RECORDING) { "otra app lo está usando" }
            } catch (e: Exception) {
                rec.release()
                throw e
            }
            rec.registerAudioRecordingCallback(mainExecutor, this)
            reader = thread(name = "lira-mic", priority = Thread.MAX_PRIORITY) { read() }
        }

        private fun read() {
            val buf = ByteArray(RATE / 10 * 2)
            while (open) {
                val n = rec.read(buf, 0, buf.size)
                if (n < 0) {
                    main.post { if (open) togglePause("En pausa: el micrófono dejó de responder") }
                    return
                }
                try {
                    val level = Hub.lira.push(buf.copyOf(n))
                    val secs = Hub.lira.elapsed().toFloat()
                    main.post {
                        if (open) {
                            Hub.level = level
                            Hub.elapsed = secs
                        }
                    }
                } catch (e: Exception) {
                    main.post {
                        if (open) {
                            Hub.message = "La grabación se detuvo: ${e.message}. Lo grabado se conserva."
                            stop()
                        }
                    }
                    return
                }
            }
        }

        /** Una llamada u otra app con prioridad deja el micrófono en silencio. */
        override fun onRecordingConfigChanged(configs: List<AudioRecordingConfiguration>) {
            val silenced = configs.any { it.clientAudioSessionId == rec.audioSessionId && it.isClientSilenced }
            if (open && silenced) togglePause("En pausa: otra app está usando el micrófono")
        }

        fun close() {
            open = false
            rec.unregisterAudioRecordingCallback(this)
            reader.join()
            rec.stop()
            rec.release()
        }
    }

    private fun notification(): Notification {
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val b = Notification.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
        // Sin esto, Android 12+ tarda hasta 10 s en mostrarla.
        if (Build.VERSION.SDK_INT >= 31) {
            b.setForegroundServiceBehavior(Notification.FOREGROUND_SERVICE_IMMEDIATE)
        }
        if (Hub.recording == null) {
            return b.setContentTitle("Procesando la grabación").setProgress(0, 0, true).build()
        }
        b.setContentTitle(if (Hub.paused) "En pausa" else "Grabando")
        if (Hub.paused) {
            b.setContentText(Hub.pauseReason ?: clock(Hub.elapsed.toDouble()))
        } else {
            b.setUsesChronometer(true).setShowWhen(true)
                .setWhen(System.currentTimeMillis() - (Hub.elapsed * 1000).toLong())
        }
        return b.addAction(action(if (Hub.paused) "Reanudar" else "Pausar", PAUSE))
            .addAction(action("Detener", STOP))
            .build()
    }

    private fun action(label: String, action: String): Notification.Action {
        val intent = Intent(this, RecorderService::class.java).setAction(action)
        val pending = PendingIntent.getService(this, 0, intent, PendingIntent.FLAG_IMMUTABLE)
        return Notification.Action.Builder(null, label, pending).build()
    }

    /** Android 15+ limita `dataSync` a 6 h al día: el trabajo sigue si la app está abierta. */
    override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

    override fun onDestroy() {
        instance = null
        finish()
        wake.release()
        super.onDestroy()
    }

    companion object {
        private var instance: RecorderService? = null

        private const val CHANNEL = "grabacion"
        private const val NOTIFICATION = 1
        private const val RATE = 16_000
        private const val RECORD = "record"
        private const val PAUSE = "pause"
        private const val STOP = "stop"
        private const val LIVE = "live"

        private fun intent(c: Context, action: String) = Intent(c, RecorderService::class.java).setAction(action)

        fun record(c: Context, live: Boolean) {
            c.startForegroundService(intent(c, RECORD).putExtra(LIVE, live))
        }

        fun togglePause(c: Context) {
            c.startService(intent(c, PAUSE))
        }

        fun stop(c: Context) {
            c.startService(intent(c, STOP))
        }

        /** Arranca o para el servicio según queden trabajos. Solo sin grabación en curso. */
        fun work(c: Context, busy: Boolean) {
            val running = instance
            if (!busy) running?.run { if (startId != 0) stopSelf(startId) }
            if (!busy || running != null) return
            try {
                c.startForegroundService(intent(c, "work"))
            } catch (_: IllegalStateException) {
                // Con la app en segundo plano no se puede arrancar; si ya corría, sigue corriendo.
            }
        }
    }
}
