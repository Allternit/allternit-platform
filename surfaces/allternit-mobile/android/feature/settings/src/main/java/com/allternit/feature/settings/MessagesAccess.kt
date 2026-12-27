package com.allternit.feature.settings

import android.content.Intent
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.feature.delivery.OwnTexts

/** Device Access > Messages: a task's texts from this phone's own number. Only this switch turns it on. */
@Composable
internal fun MessagesAccess() {
    val context = LocalContext.current
    var on by remember { mutableStateOf(OwnTexts.isOn(context)) }
    var refused by remember { mutableStateOf(false) }
    // Coming back from Android's settings may have changed any of the lines below.
    var seen by remember { mutableIntStateOf(0) }
    val owner = LocalLifecycleOwner.current
    DisposableEffect(owner) {
        val watch = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_RESUME) { on = OwnTexts.isOn(context); seen++ } }
        owner.lifecycle.addObserver(watch)
        onDispose { owner.lifecycle.removeObserver(watch) }
    }
    val send = remember(seen, on) { OwnTexts.allowed(context, OwnTexts.SEND) }
    val replies = remember(seen, on) { OwnTexts.allowed(context, OwnTexts.REPLIES) }
    val sim = remember(seen, on) { OwnTexts.sim(context) != null }
    val helper = remember(seen, on) { OwnTexts.helperInstalled(context) }

    fun turnOn() { OwnTexts.turnOn(context); on = true; refused = false }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        if (OwnTexts.allowed(context, OwnTexts.SEND)) turnOn() else refused = true
        seen++
    }
    SCard(Modifier.padding(top = 8.dp)) {
        SToggleRow("Messages", "deviceAccess_messages", on, detail = "Let your tasks text from this phone's number. You read each text and say yes before it goes out.", onChange = { next ->
            when {
                !next -> { OwnTexts.turnOff(context); on = false }
                send && replies -> turnOn()
                else -> ask.launch(arrayOf(OwnTexts.SEND, OwnTexts.REPLIES))
            }
        })
        SDivider()
        SRow(
            when {
                !on && refused -> "Android doesn't allow Allternit to send texts."
                !on -> "Off."
                !send -> "Android doesn't allow Allternit to send texts."
                !sim -> "No SIM is set for texts. Choose one in Android's settings."
                !helper -> "On. The Allternit helper isn't on this phone yet, so your computer can't reach it."
                !replies -> "On. Tasks can't see replies, because Android doesn't allow it yet."
                else -> "On. Tasks see replies only from people they texted."
            },
            "deviceAccess_messages_status", chevron = false,
        )
        if (refused || (on && (!send || !replies))) {
            SDivider()
            SRow("Open Android's settings for Allternit", "deviceAccess_messages_settings", onClick = {
                runCatching { context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null))) }
            })
        }
    }
}
