package com.allternit.feature.shell

import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.DialogWindowProvider
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import com.allternit.core.auth.AppLock
import com.allternit.core.design.AProtocolMark
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics

/**
 * The app lock cover (Shell IA D2-13g; iOS twin D2-13f, AppLockScreen): the A:// mark and one Unlock button, nothing
 * of the app behind it. It is a full-screen dialog window, so it also covers a sheet or dialog that was open when the
 * app locked, and its window is FLAG_SECURE (no screenshot, a blank recents thumbnail). It asks once when it appears
 * and each time the app comes back while locked; after a cancel the owner taps Unlock. Back does nothing.
 */
@Composable
internal fun AppLockScreen() {
    val locked by AppLock.locked.collectAsState()
    if (!locked) return
    val activity = LocalContext.current as? ComponentActivity
    val message by AppLock.message.collectAsState()
    DisposableEffect(activity) {
        // Added while the activity is resumed, the observer gets onResume at once (the lifecycle replays it).
        val observer = object : DefaultLifecycleObserver {
            override fun onResume(owner: LifecycleOwner) {
                activity?.let { AppLock.unlockOnce(it) }
            }
        }
        activity?.lifecycle?.addObserver(observer)
        onDispose { activity?.lifecycle?.removeObserver(observer) }
    }
    Dialog(
        onDismissRequest = {},
        properties = DialogProperties(
            usePlatformDefaultWidth = false,
            decorFitsSystemWindows = false,
            dismissOnBackPress = false,
            dismissOnClickOutside = false,
        ),
    ) {
        val window = (LocalView.current.parent as? DialogWindowProvider)?.window
        SideEffect {
            window?.let { w ->
                w.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
                w.setDimAmount(0f)
            }
        }
        val c = AllternitTheme.colors
        val view = LocalView.current
        Box(
            Modifier.fillMaxSize().background(c.bgPrimary).testTag("appLockCover"),
            contentAlignment = Alignment.Center,
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                AProtocolMark(height = 28.dp)
                Box(
                    modifier = Modifier.padding(top = 32.dp).height(44.dp)
                        .clip(CircleShape).background(c.bgPanel)
                        .border(BorderStroke(1.dp, c.borderSubtle), CircleShape)
                        .clickable(role = Role.Button) {
                            Haptics.perform(view, Haptics.Kind.Tap)
                            activity?.let { AppLock.unlock(it) }
                        }
                        .padding(horizontal = 24.dp)
                        .testTag("appLockUnlock"),
                    contentAlignment = Alignment.Center,
                ) { Text("Unlock", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
                message?.let {
                    Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(top = 12.dp))
                }
            }
        }
    }
}
