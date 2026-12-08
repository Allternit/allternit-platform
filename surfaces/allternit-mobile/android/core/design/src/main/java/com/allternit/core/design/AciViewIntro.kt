package com.allternit.core.design

import androidx.annotation.DrawableRes
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.launch

/**
 * One ACI view's first-visit copy (verbatim from the polish contract INTRO_COPY, same as iOS
 * `IntroKey.copy`) and the icon its small hero shows.
 */
enum class AciViewIntro(val key: String, val eyebrow: String, val title: String, val line: String, @DrawableRes val icon: Int) {
    Browser(IntroKeys.BROWSER, "BROWSER", "Watch the agent browse.", "It opens sites, fills forms and finds answers in a real browser. Take over any time.", R.drawable.ph_globe),
    Computers(IntroKeys.COMPUTERS, "COMPUTERS", "Your agents need a computer.", "Connect this Mac, another machine or an Allternit Cloud computer. Agents work there, not on your screen.", R.drawable.ph_desktop),
    Files(IntroKeys.FILES, "FILES", "Every file your agents touch.", "Browse the files on your connected computers. Open, move and share them from here.", R.drawable.ph_folder),
    Extensions(IntroKeys.EXTENSIONS, "ACI EXTENSIONS", "Give the agent more hands.", "Install extensions for Word, Excel and other apps. The agent can then work inside them.", R.drawable.ph_puzzle_piece),
    Teach(IntroKeys.TEACH, "TEACH", "Show it a site once.", "Click through the flow while it records. It saves the path as a skill the agent can replay.", R.drawable.ph_graduation_cap),
    Meetings(IntroKeys.MEETINGS, "MEETINGS", "Gizzi joins the call.", "Paste a Meet, Zoom or Teams link. You get notes, decisions and action items after.", R.drawable.ph_video_camera),
}

/**
 * Shows [intro] as a first-visit sheet once per account (iOS `firstVisitIntro` + `ACIIntroHero`). Nothing shows
 * while signed out, and an intro already seen on this device never waits on the network.
 */
@Composable
fun AciViewIntroHost(intro: AciViewIntro, signedIn: Boolean) {
    val scope = rememberCoroutineScope()
    val store = LocalIntroSeenStore.current ?: return
    var show by remember(intro) { mutableStateOf(false) }
    LaunchedEffect(signedIn, store, intro) {
        if (!signedIn || store.isSeen(intro.key)) return@LaunchedEffect
        store.refresh()
        show = !store.isSeen(intro.key)
    }
    if (show) {
        IntroSheet(
            title = intro.title,
            line = intro.line,
            eyebrow = { BlockText(intro.eyebrow, height = 8.dp, color = PolishGlass.Coral) },
            hero = { AciViewIntroHero(intro) },
            onContinue = { show = false; scope.launch { store.markSeen(intro.key) } },
        )
    }
}

@Composable
private fun AciViewIntroHero(intro: AciViewIntro) {
    val c = AllternitTheme.colors
    val bar = PolishGlass.border()
    Row(
        Modifier.fillMaxWidth().background(if (PolishGlass.isDark()) PolishGlass.DarkTrack else PolishGlass.GreyTrack).padding(18.dp),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier.size(64.dp).clip(RoundedCornerShape(16.dp)).background(c.bgPrimary).border(1.dp, bar, RoundedCornerShape(16.dp)),
            contentAlignment = Alignment.Center,
        ) { Icon(painterResource(intro.icon), null, tint = c.textPrimary, modifier = Modifier.size(26.dp)) }
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            BlockText(intro.eyebrow, height = 8.dp)
            Box(Modifier.fillMaxWidth().height(7.dp).clip(CircleShape).background(bar))
            Box(Modifier.width(90.dp).height(7.dp).clip(CircleShape).background(bar))
        }
    }
}
