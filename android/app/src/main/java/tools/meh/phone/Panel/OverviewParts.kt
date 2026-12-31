package tools.meh.phone

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size as ComposeSize
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import org.json.JSONObject

object OverviewLayout {
    val margin = 16.dp
    val width = 640.dp
    val betweenSections = 12.dp
    val underHeading = 4.dp
    val top = 8.dp
    val bottom = 24.dp
    val inset = 12.dp
    val row = 48.dp
    val iconGap = 10.dp
    val chevron = 14.dp
    val tile = 32.dp
    val tileInset = 8.dp
}

private val usualLines @Composable get() = if (LocalDensity.current.isLargeText) Int.MAX_VALUE else 1

@Composable
fun OverviewList(state: LazyListState, says: String, isLoading: Boolean, sections: OverviewSections.() -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val side = maxOf(OverviewLayout.margin, (maxWidth - OverviewLayout.width) / 2)
        LazyColumn(
            Modifier.fillMaxSize(), state,
            contentPadding = PaddingValues(start = side, end = side, bottom = OverviewLayout.bottom)
        ) {
            val all = OverviewSections(this)
            all.sections()
            if (says.isNotEmpty()) item("section:says") {
                Text(
                    says, Modifier.padding(top = all.gapAbove(), bottom = 8.dp),
                    style = Type.control, color = LocalLook.current.quiet
                )
            }
            if (isLoading) item("section:loading") { PanelLoading(Modifier.fillMaxWidth().height(OverviewLayout.row)) }
        }
    }
}

class OverviewSections(private val list: LazyListScope) {
    private var hasAny = false

    fun gapAbove() = if (hasAny) OverviewLayout.betweenSections else OverviewLayout.top

    fun section(id: String, title: String, count: Int? = null, rows: OverviewRows.() -> Unit) =
        section(id, { OverviewHeading(title, count, it.padding(bottom = OverviewLayout.underHeading)) }, rows = rows)

    fun section(
        id: String,
        heading: (@Composable (Modifier) -> Unit)?,
        roomInHeading: Dp = 0.dp,
        rows: OverviewRows.() -> Unit
    ) {
        val gap = gapAbove() - roomInHeading
        val all = OverviewRows().apply(rows).all
        if (heading != null) list.item("section:$id") {
            heading(Modifier.padding(top = gap))
        }
        all.forEachIndexed { at, (key, content) ->
            list.item(key) {
                val above = if (heading == null && at == 0) gap else 0.dp
                Box(Modifier.padding(top = above).inOverviewCard(at == 0, at == all.lastIndex)) { content() }
            }
        }
        hasAny = true
    }
}

class OverviewRows {
    val all = mutableListOf<Pair<String, @Composable () -> Unit>>()

    fun row(key: String, content: @Composable () -> Unit) {
        all += key to content
    }

    fun rows(kind: String, of: List<JSONObject>, id: String, content: @Composable (JSONObject) -> Unit) =
        of.forEach { row("$kind:" + it.str(id)) { content(it) } }
}

@Composable
fun Modifier.inOverviewCard(isFirst: Boolean, isLast: Boolean): Modifier {
    val look = LocalLook.current
    val top = if (isFirst) Rounded.card else 0.dp
    val bottom = if (isLast) Rounded.card else 0.dp
    return fillMaxWidth()
        .clip(RoundedCornerShape(top, top, bottom, bottom))
        .background(look.raise)
        .drawWithContent {
            drawContent()
            val inset = OverviewLayout.inset.toPx()
            if (!isFirst) drawRect(look.line.copy(alpha = 0.6f), Offset(inset, 0f), ComposeSize(size.width - inset * 2, 1f))
        }
}

@Composable
fun Modifier.inOverviewColumn() = fillMaxWidth()
    .wrapContentWidth()
    .widthIn(max = OverviewLayout.width + OverviewLayout.margin * 2)
    .padding(start = OverviewLayout.margin, top = OverviewLayout.top, end = OverviewLayout.margin)

@Composable
fun OverviewHeading(title: String, count: Int?, modifier: Modifier = Modifier) {
    val look = LocalLook.current
    Row(
        modifier.fillMaxWidth().semantics(mergeDescendants = true) { heading() },
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        Text(title, Modifier.alignByBaseline(), style = Type.label, color = look.quiet)
        if (count != null) {
            Text(
                count.toString(), Modifier.alignByBaseline(),
                style = Type.note.copy(fontFeatureSettings = "tnum"), color = look.faint
            )
        }
    }
}

@Composable
fun ArtifactsHeading(count: Int, archived: Int, showsArchived: Boolean, modifier: Modifier = Modifier, toggle: () -> Unit) {
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Bottom) {
        OverviewHeading(
            "Artifacts", count.takeIf { it > 0 }, Modifier.weight(1f).padding(bottom = OverviewLayout.underHeading)
        )
        Box(
            Modifier.heightIn(min = Size.row).press(action = toggle),
            contentAlignment = Alignment.BottomEnd
        ) {
            Text(
                if (showsArchived) "Hide archived" else "Show archived ($archived)",
                Modifier.padding(bottom = OverviewLayout.underHeading),
                style = Type.label, color = LocalLook.current.quiet
            )
        }
    }
}

@Composable
fun OverviewChevron() = Icon("chevron-right", OverviewLayout.chevron, LocalLook.current.faint)

@Composable
fun OverviewRow(
    icon: String,
    name: String,
    about: String = "",
    note: String = "",
    counts: Counts? = null,
    isNew: Boolean = false,
    hasFailed: Boolean = false,
    isQuiet: Boolean = false,
    press: () -> Unit
) {
    val look = LocalLook.current
    Row(
        Modifier.fillMaxWidth().heightIn(min = OverviewLayout.row).press(action = press)
            .padding(horizontal = OverviewLayout.inset, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(OverviewLayout.iconGap)
    ) {
        Box(Modifier.width(Size.markColumn), contentAlignment = Alignment.Center) { Icon(icon, Size.icon, look.quiet) }
        val names = @Composable {
            Text(
                name,
                style = Type.sans(Size.body, if (isQuiet) FontWeight.Normal else FontWeight.Medium),
                color = if (isQuiet) look.quiet else look.text,
                maxLines = usualLines, overflow = TextOverflow.Ellipsis
            )
            if (about.isNotEmpty()) {
                Text(about, style = Type.label, color = look.quiet, maxLines = usualLines, overflow = TextOverflow.Ellipsis)
            }
        }
        if (LocalDensity.current.isLargeText) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) { names() }
        } else {
            SharesItsRoom(Modifier.weight(1f), nameAndAbout = names)
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            if (hasFailed) Dot(look.failed, Modifier.semantics { contentDescription = "Failed" })
            if (isNew) Dot(look.news, Modifier.semantics { contentDescription = "New" })
            if (note.isNotEmpty()) Text(note, style = Type.note, color = look.faint, maxLines = 1)
            counts?.let { LineCounts(it) }
            OverviewChevron()
        }
    }
}

@Composable
fun SubthreadPanelRow(row: JSONObject, turnIndex: Int, turnCount: Int, press: () -> Unit) {
    val look = LocalLook.current
    val group = row.str("group")
    val isDone = group == "done" && row.str("state") != "failed"
    val asks = if (group == "needs_you") row.str("asks") else ""
    val age = row.str("age")
    val said = listOf(row.str("title"), asks, row.str("says"), age).filter { it.isNotEmpty() }.joinToString(", ")
    Row(
        Modifier.fillMaxWidth()
            .heightIn(min = OverviewLayout.row)
            .press(action = press)
            .semantics(mergeDescendants = true) { contentDescription = said }
            .padding(horizontal = OverviewLayout.inset, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(OverviewLayout.iconGap)
    ) {
        StateMark(row.str("state"), row.bool("working"), turnIndex, turnCount, Size.markColumn)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                row.str("title"),
                style = Type.sans(Size.body, if (isDone) FontWeight.Normal else FontWeight.Medium),
                color = if (isDone) look.quiet else look.text,
                maxLines = usualLines, overflow = TextOverflow.Ellipsis
            )
            if (asks.isNotEmpty()) {
                Text(
                    asks, style = Type.label, color = look.quiet,
                    maxLines = if (LocalDensity.current.isLargeText) Int.MAX_VALUE else 2, overflow = TextOverflow.Ellipsis
                )
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
            row.obj("pr")?.let { PullRequestIcon(it) }
            if (age.isNotEmpty()) {
                Text(age, style = Type.note.copy(fontFeatureSettings = "tnum"), color = look.faint, maxLines = 1)
            }
            OverviewChevron()
        }
    }
}

@Composable
fun ArtifactRow(artifact: JSONObject, press: () -> Unit) {
    val look = LocalLook.current
    val isArchived = artifact.bool("archived")
    val hasErrors = artifact.bool("has_errors") && !isArchived
    val version = artifact.optInt("version", 0).takeIf { it > 0 }?.let { "v$it" }.orEmpty()
    val about = listOf(
        if (hasErrors) "Error" else "", if (isArchived) "Archived" else "",
        artifact.str("scope"), version, artifact.str("when")
    ).filter { it.isNotEmpty() }.joinToString(" · ")
    Row(
        Modifier.fillMaxWidth()
            .heightIn(min = OverviewLayout.row)
            .press(action = press)
            .padding(start = OverviewLayout.tileInset, top = 5.dp, end = OverviewLayout.inset, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(OverviewLayout.iconGap)
    ) {
        Box(
            Modifier.size(OverviewLayout.tile).clip(RoundedCornerShape(Rounded.small)).background(look.raise2),
            contentAlignment = Alignment.Center
        ) { Icon(artifact.str("icon"), Size.icon, if (isArchived) look.faint else look.quiet) }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(
                artifact.str("name"),
                style = Type.sans(Size.body, FontWeight.Medium),
                color = if (isArchived) look.faint else look.text,
                maxLines = usualLines, overflow = TextOverflow.Ellipsis
            )
            Text(
                about,
                style = Type.label,
                color = if (hasErrors) look.failed else if (isArchived) look.faint else look.quiet,
                maxLines = usualLines, overflow = TextOverflow.Ellipsis
            )
        }
        OverviewChevron()
    }
}
