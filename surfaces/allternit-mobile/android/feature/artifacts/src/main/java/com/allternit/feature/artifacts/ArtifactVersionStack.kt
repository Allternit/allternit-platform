package com.allternit.feature.artifacts

import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR

/*
 * A saved file with more than one version is a stack (iOS ArtifactVersionStack.swift, web
 * ArtifactVersionStack.tsx): its real preview on top, blank sheets behind. An old version's body
 * can be large, so it is never loaded just to draw it.
 */

/** The versions of a file are for its owner and its editors. */
val ArtifactSummary.isStack: Boolean get() = currentVersion > 1 && (myAccess == "owner" || myAccess == "edit")
val ArtifactSummary.versionCount: String get() = "$currentVersion versions"

/** The picture of a stack: the preview on a sheet, two blank sheets behind it. [spread] is their offset as a share of the width. */
@Composable
internal fun ArtifactStackSheets(a: ArtifactSummary, width: Dp, height: Dp, modifier: Modifier = Modifier, radius: Dp = 10.dp, angle: Float = 8f, spread: Float = 0.28f) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(radius)
    Box(modifier.clearAndSetSemantics {}, contentAlignment = Alignment.Center) {
        for (side in listOf(-1, 1)) Box(
            Modifier.rotate(angle * side).offset(x = width * spread * side.toFloat()).size(width, height).clip(shape)
                .background(c.bgPanel).background(c.fillNeutral).border(1.dp, c.borderStrong, shape),
        )
        ArtifactCardPreview(a, Modifier.size(width, height).shadow(3.dp, shape).clip(shape).background(c.bgPanel).border(1.dp, c.borderStrong, shape))
    }
}

/** The version list a stack opens, latest first. [onPick] gets null for the latest, which opens the normal way. */
@Composable
internal fun ArtifactVersionsSheet(a: ArtifactSummary, onPick: (Int?) -> Unit, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    var versions by remember(a.id) { mutableStateOf<List<ArtifactVersionInfo>?>(null) }
    var failed by remember(a.id) { mutableStateOf(false) }
    var attempt by remember { mutableIntStateOf(0) }
    LaunchedEffect(a.id, attempt) {
        failed = false
        when (val r = ArtifactsV2Client.versions(a.id)) {
            is ApiResult.Ok -> versions = r.value
            else -> failed = true
        }
    }
    LibrarySheet(a.title, "artifactVersionsSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.heightIn(max = 560.dp).verticalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, bottom = 20.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(a.versionCount, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 4.dp))
            // The latest opens while the older ones load, and when they can't.
            VersionRow(a, versions?.firstOrNull(), latest = true) { onPick(null) }
            versions.orEmpty().drop(1).forEach { v -> VersionRow(a, v, latest = false) { onPick(v.version) } }
            if (failed) Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Couldn’t load older versions.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(start = 4.dp))
                Box(Modifier.heightIn(min = 48.dp).clickable(role = Role.Button) { attempt++ }.padding(horizontal = 6.dp), contentAlignment = Alignment.Center) {
                    Text("Try again", color = c.textPrimary, fontSize = 13.sp, textDecoration = TextDecoration.Underline)
                }
            } else if (versions == null) Text("Loading older versions…", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 4.dp))
        }
    }
}

@Composable
private fun VersionRow(a: ArtifactSummary, v: ArtifactVersionInfo?, latest: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val pic = RoundedCornerShape(7.dp)
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable(role = Role.Button, onClick = onClick).padding(8.dp)
            .testTag(if (latest) "artifactVersionLatest" else "artifactVersion${v?.version}"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(11.dp),
    ) {
        if (latest) ArtifactCardPreview(a, Modifier.size(40.dp, 48.dp).clip(pic).background(c.bgPanel))
        else Box(Modifier.size(40.dp, 48.dp).clip(pic).background(c.bgPanel), contentAlignment = Alignment.Center) {
            Image(painterResource(ArtifactKinds.icon(a.kind)), null, Modifier.size(22.dp).alpha(0.75f))
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(if (latest) "Latest" else "Version ${v?.version}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            val line = listOfNotNull(v?.let(::author), relativeTime(parseTime(v?.createdAt ?: a.updatedAt)).ifEmpty { null }).joinToString(" · ")
            if (line.isNotEmpty()) Text(line, color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            v?.note?.let { Text(it, color = c.textPrimary, fontSize = 12.sp) }
        }
        Icon(painterResource(DesignR.drawable.ph_caret_right), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
    }
}

private fun author(v: ArtifactVersionInfo): String = when {
    v.botName != null -> v.botName
    v.authorId == "assistant" -> "Gizzi"
    v.authorId != null && v.authorId == (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId -> "You"
    else -> "A collaborator"
}
