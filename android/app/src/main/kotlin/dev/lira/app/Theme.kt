package dev.lira.app

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Shapes
import androidx.compose.material3.Text
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import uniffi.lira_mobile.RecordingState

// Paleta de DESIGN.md. Los tamaños suben un punto y los controles pasan a 48 dp: aquí se toca.
val Ground = Color(0xFFF7F7F8)
val Surface = Color(0xFFFFFFFF)
val TileNeutral = Color(0xFFF0F0F3)
val Hairline = Color(0xFFE4E4E8)
val Border = Color(0xFFD4D4DA)
val Ink = Color(0xFF1C1C1F)
val Secondary = Color(0xFF5F5F68)
val Tertiary = Color(0xFF76767E)
val Accent = Color(0xFF0B63D6)
val AccentSoft = Color(0xFFE8F0FC)
val Warning = Color(0xFFA25C00)
val WarningSoft = Color(0xFFFDF3E6)
val WarningEdge = Color(0xFFF1D6AE)
val Danger = Color(0xFFC4313A)

val Control = RoundedCornerShape(8.dp)
val Container = RoundedCornerShape(10.dp)

@Composable
fun LiraTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = lightColorScheme(
            primary = Accent, onPrimary = Color.White, primaryContainer = AccentSoft, onPrimaryContainer = Ink,
            secondaryContainer = AccentSoft, onSecondaryContainer = Ink,
            background = Ground, onBackground = Ink, surface = Ground, onSurface = Ink,
            surfaceVariant = TileNeutral, onSurfaceVariant = Secondary,
            surfaceContainerLowest = Surface, surfaceContainerLow = Surface, surfaceContainer = Surface,
            surfaceContainerHigh = Surface, surfaceContainerHighest = TileNeutral,
            outline = Border, outlineVariant = Hairline, error = Danger, inverseSurface = Ink,
        ),
        typography = Typography(
            titleLarge = TextStyle(fontSize = 20.sp, lineHeight = 26.sp, fontWeight = FontWeight.SemiBold),
            bodyLarge = TextStyle(fontSize = 16.sp, lineHeight = 24.sp),
            bodyMedium = TextStyle(fontSize = 15.sp, lineHeight = 22.sp),
            bodySmall = TextStyle(fontSize = 13.sp, lineHeight = 18.sp, fontFeatureSettings = "tnum"),
            labelLarge = TextStyle(fontSize = 15.sp, fontWeight = FontWeight.Medium),
        ),
        shapes = Shapes(
            extraSmall = Container, small = Control, medium = Container, large = Container, extraLarge = Container,
        ),
        content = content,
    )
}

@Composable
fun Caption(text: String, modifier: Modifier = Modifier, color: Color = Secondary) =
    Text(text, modifier, color = color, style = MaterialTheme.typography.bodySmall)

@Composable
fun PrimaryButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    Button(onClick, modifier.heightIn(min = 48.dp), enabled, shape = Control) { Text(text) }

@Composable
fun SecondaryButton(text: String, modifier: Modifier = Modifier, enabled: Boolean = true, onClick: () -> Unit) =
    OutlinedButton(
        onClick, modifier.heightIn(min = 48.dp), enabled, shape = Control,
        colors = ButtonDefaults.outlinedButtonColors(containerColor = Surface, contentColor = Ink),
        border = BorderStroke(1.dp, Border),
    ) { Text(text) }

@Composable
fun IconAction(icon: ImageVector, label: String, tint: Color = Secondary, onClick: () -> Unit) =
    IconButton(onClick) { Icon(icon, label, tint = tint) }

/** Cabecera de todas las pantallas. `below` es la línea bajo el título; `action`, el botón de la derecha. */
@Composable
fun TopBar(
    title: String, onBack: (() -> Unit)? = null,
    below: (@Composable () -> Unit)? = null, action: @Composable () -> Unit = {},
) {
    Row(
        Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(start = if (onBack == null) 16.dp else 4.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onBack != null) IconAction(Icons.Back, "Volver", onClick = onBack)
        Column(Modifier.weight(1f)) {
            Text(title, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleLarge)
            below?.invoke()
        }
        action()
    }
}

/** Lista agrupada: título encima y caja blanca con línea fina entre filas. */
@Composable
fun Group(title: String?, rows: List<@Composable () -> Unit>) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (title != null) Text(
            title, Modifier.padding(horizontal = 4.dp), color = Secondary, fontWeight = FontWeight.Medium,
            style = MaterialTheme.typography.bodySmall,
        )
        Column(Modifier.fillMaxWidth().clip(Container).background(Surface).border(1.dp, Hairline, Container)) {
            rows.forEachIndexed { i, row ->
                if (i > 0) HorizontalDivider(color = Hairline)
                row()
            }
        }
    }
}

@Composable
fun EmptyState(title: String, text: String, action: @Composable ColumnScope.() -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().clip(Container).background(Surface).border(1.dp, Hairline, Container)
            .padding(horizontal = 24.dp, vertical = 48.dp),
        Arrangement.spacedBy(8.dp), Alignment.CenterHorizontally,
    ) {
        Text(title, style = MaterialTheme.typography.labelLarge)
        Text(
            text, color = Secondary, style = MaterialTheme.typography.bodySmall,
            textAlign = androidx.compose.ui.text.style.TextAlign.Center,
        )
        action()
    }
}

@Composable
fun Banner(text: String, action: String?, onClick: () -> Unit = {}) {
    Column(
        Modifier.fillMaxWidth().clip(Container).background(WarningSoft).border(1.dp, WarningEdge, Container)
            .padding(12.dp),
        Arrangement.spacedBy(8.dp),
    ) {
        Text(text, style = MaterialTheme.typography.bodyMedium)
        if (action != null) SecondaryButton(action, onClick = onClick)
    }
}

/** Punto de color y palabra. Solo para lo que está en curso o hay que atender. */
@Composable
fun Status(color: Color, text: String, pulse: Boolean = false) {
    Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
        val alpha = if (pulse) {
            rememberInfiniteTransition(label = "pulso").animateFloat(
                1f, 0.35f, infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "pulso",
            ).value
        } else {
            1f
        }
        Box(Modifier.size(7.dp).alpha(alpha).background(color, CircleShape))
        Caption(text, color = if (color == Tertiary) Secondary else color)
    }
}

@Composable
fun StateLabel(state: RecordingState, progress: Progress?) = when (state) {
    RecordingState.Recording -> Status(Danger, "Grabando", pulse = true)
    RecordingState.Paused -> Status(Warning, "En pausa")
    RecordingState.Transcribing -> Status(
        Accent,
        progress?.let { "${it.label} ${(it.fraction * 100).toInt()} %" } ?: "En cola",
        pulse = true,
    )
    RecordingState.Summarizing -> Status(Accent, "Resumiendo…", pulse = true)
    RecordingState.Ready -> {}
    is RecordingState.TranscriptionFailed -> Status(Danger, "Sin transcribir")
    is RecordingState.SummaryFailed -> Status(Danger, "Sin resumir")
}

/** Iconos de trazo en un viewBox de 24. */
object Icons {
    private fun icon(name: String, vararg paths: String, filled: Boolean = false): ImageVector =
        ImageVector.Builder(name, 24.dp, 24.dp, 24f, 24f).apply {
            for (p in paths) addPath(
                addPathNodes(p),
                fill = if (filled) SolidColor(Color.Black) else null,
                stroke = SolidColor(Color.Black), strokeLineWidth = 1.6f,
                strokeLineCap = StrokeCap.Round, strokeLineJoin = StrokeJoin.Round,
            )
        }.build()

    val Play = icon("play", "M7 4.5L19 12L7 19.5Z", filled = true)
    val Pause = icon("pause", "M7 5H9V19H7Z", "M15 5H17V19H15Z", filled = true)
    val Stop = icon("stop", "M6 6H18V18H6Z", filled = true)
    val Mic = icon("mic", "M12 3A3 3 0 0 1 15 6V11A3 3 0 0 1 9 11V6A3 3 0 0 1 12 3Z", "M5 11A7 7 0 0 0 19 11", "M12 18V21")
    val Search = icon("search", "M11 4A7 7 0 1 1 11 18A7 7 0 1 1 11 4Z", "M16 16L20.5 20.5")
    val Settings = icon("settings", "M4 7H12M18 7H20M4 17H6M12 17H20", "M15 4.5A2.5 2.5 0 1 1 15 9.5A2.5 2.5 0 1 1 15 4.5Z", "M9 14.5A2.5 2.5 0 1 1 9 19.5A2.5 2.5 0 1 1 9 14.5Z")
    val Back = icon("back", "M19 12H5M11 6L5 12L11 18")
    val More = icon("more", "M12 5V5.01M12 12V12.01M12 19V19.01")
    val Close = icon("close", "M6 6L18 18M18 6L6 18")
    val Add = icon("add", "M12 5V19M5 12H19")
}
