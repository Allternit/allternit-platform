package com.allternit.core.design

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.height
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.drawscope.withTransform
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

enum class ConnectionHardwareState { Unknown, Available, Connecting, Connected, Error }

/** Passive artwork. Existing connection actions and List/Grid/Deck controls are unchanged. */
@Composable
fun ConnectionHardware(state: ConnectionHardwareState, destination: String = "Gizzi workspace", compact: Boolean = false) {
    val c = AllternitTheme.colors
    // Compose's duration scale honors the system animation setting. No idle loop or synthetic progress.
    val progress by animateFloatAsState(
        targetValue = when (state) { ConnectionHardwareState.Connected -> 1f; ConnectionHardwareState.Connecting -> .55f; else -> 0f },
        animationSpec = spring(dampingRatio = .95f, stiffness = 440f), label = "connectionSeating",
    )
    val signal = when { state == ConnectionHardwareState.Error -> Color(0xffbe8a61); progress > 0f -> Color(0xff638fc7); else -> Color(0xff8d969e) }
    val stateLabel = when (state) { ConnectionHardwareState.Unknown -> "Status unavailable"; ConnectionHardwareState.Available -> "Not connected"; ConnectionHardwareState.Connecting -> "Connecting"; ConnectionHardwareState.Connected -> "Connected"; ConnectionHardwareState.Error -> "Connection needs attention" }
    Column(Modifier.width(if (compact) 72.dp else 100.dp).clearAndSetSemantics { contentDescription = "$stateLabel · $destination" }, horizontalAlignment = Alignment.CenterHorizontally) {
        Canvas(Modifier.width(if (compact) 40.dp else 100.dp).height(if (compact) 61.dp else 152.dp)) {
            withTransform({ scale(size.width / 100f, size.height / 152f, pivot = Offset.Zero) }) {
                val x = 50f; val y = 60f + 49f * progress
                drawRoundRect(c.fillNeutral, Offset(6f, 100f), Size(88f, 50f), CornerRadius(11f))
                drawRoundRect(c.borderSubtle, Offset(6f, 100f), Size(88f, 50f), CornerRadius(11f), style = Stroke(1f))
                val cavity = Path().apply { moveTo(34f, 98f); lineTo(66f, 98f); lineTo(66f, 108f); quadraticBezierTo(66f, 115f, 59f, 115f); lineTo(41f, 115f); quadraticBezierTo(34f, 115f, 34f, 108f); close() }
                drawPath(cavity, c.bgPrimary)
                drawCircle(c.bgPrimary, 5f, Offset(50f, 10f)); drawCircle(signal, 5f, Offset(50f, 10f), style = Stroke(1.4f))
                val cable = Path().apply { moveTo(50f, 15f); cubicTo(50f, 15f + (y - 38f) * .35f, x + 7f, 15f + (y - 38f) * .72f, x, y - 23f) }
                drawPath(cable, signal, style = Stroke(1.35f))
                clipRect(0f, 0f, 100f, 113f) {
                withTransform({ translate(x, y) }) {
                    drawRoundRect(Color(0xffbbc5ce), Offset(-4f, -23f), Size(8f, 8f), CornerRadius(2f))
                    drawRoundRect(Brush.linearGradient(listOf(Color(0xffb8c3cc), Color(0xffeef3f7), Color(0xff7c8c99)), Offset(-7f, 1f), Offset(7f, 16f)), Offset(-7f, 1f), Size(14f, 15f), CornerRadius(2f))
                    drawLine(Color(0xff778794), Offset(-4f, 7f), Offset(4f, 7f), 1f)
                    drawLine(Color(0xff778794), Offset(-4f, 11f), Offset(4f, 11f), 1f)
                    drawRoundRect(Color.Black.copy(alpha = .1f), Offset(-11f, -16f), Size(22f, 22f), CornerRadius(6f))
                    drawRoundRect(Brush.linearGradient(listOf(Color(0xffc6cdd3), Color.White, Color(0xfff1f4f6), Color(0xffb3bec7)), Offset(-11f, -18f), Offset(11f, -10f)), Offset(-11f, -18f), Size(22f, 22f), CornerRadius(6f))
                    drawRoundRect(Color(0xff8d9ba7), Offset(-11f, -18f), Size(22f, 22f), CornerRadius(6f), style = Stroke(.6f))
                    drawRoundRect(signal, Offset(-4f, -10f), Size(8f, 2f), CornerRadius(1f))
                }
                }
                // The body nests in the U recess; its metal insert is behind the front plane.
                val rim = Path().apply { moveTo(34f, 100f); lineTo(34f, 108f); quadraticBezierTo(34f, 115f, 41f, 115f); lineTo(59f, 115f); quadraticBezierTo(66f, 115f, 66f, 108f); lineTo(66f, 100f) }
                drawPath(rim, if (state == ConnectionHardwareState.Connected) signal else c.borderSubtle, style = Stroke(1.4f))

            }
        }
        Text(destination, color = c.textSecondary, fontSize = if (compact) 9.sp else 10.sp, textAlign = TextAlign.Center)
    }
}
