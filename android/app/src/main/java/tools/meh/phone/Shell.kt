package tools.meh.phone

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import kotlinx.coroutines.delay

val LocalCovered = staticCompositionLocalOf { false }
val LocalUnderThreads = staticCompositionLocalOf { false }
val LocalBehindMenu = staticCompositionLocalOf { false }
val LocalOnCoverToasts = staticCompositionLocalOf<((Boolean) -> Unit)?> { null }
private val LocalInDrawer = staticCompositionLocalOf { false }

@Composable
fun ShowSidebarButton(backToThreads: Boolean, show: () -> Unit) {
    if (backToThreads && LocalInDrawer.current) IconButton("chevron-left", "Back to threads", action = show)
    else IconButton("panel-left", "Show the sidebar", action = show)
}

@Composable
fun Shell(gateway: Gateway) {
    val trail = rememberSaveable(saver = Trail.saver) {
        Trail(Place.first(gateway), gateway.shot in listOf(null, "sidebar", "jump", "reachability")).apply {
            if (gateway.last?.bool("covered") == false) atThreads = false
        }
    }
    val choosing = remember { Choosing(gateway) }
    val acts = remember { Acts(gateway) }
    val card = remember { ThreadCard() }
    var showsPages by rememberSaveable { mutableStateOf(false) }
    var spaceSheetPresenting by remember { mutableStateOf(false) }
    val windowFocused = LocalWindowInfo.current.isWindowFocused
    val focus = LocalFocusManager.current
    if (gateway.spaceForm != null && !spaceSheetPresenting) {
        SideEffect { spaceSheetPresenting = true }
    }
    LaunchedEffect(gateway.spaceForm == null, spaceSheetPresenting, windowFocused) {
        if (gateway.spaceForm == null && spaceSheetPresenting) {
            if (!windowFocused) delay(150)
            withFrameNanos {}
            spaceSheetPresenting = false
        }
    }
    LaunchedEffect(gateway.state, trail.place) {
        if (trail.place == Place.Empty) {
            val first = Place.first(gateway)
            if (first != Place.Empty) {
                val sidebar = trail.atThreads
                trail.go(first)
                trail.atThreads = sidebar
            }
        }
    }
    LaunchedEffect(gateway.wentOn) {
        val next = gateway.wentOn ?: return@LaunchedEffect
        gateway.wentOn = null
        val isElsewhere =
            gateway.goTo != null || gateway.goToArtifact != null || gateway.panel != null || gateway.notifications.openList
        if (isElsewhere || trail.thread.orEmpty() != next.str("from")) return@LaunchedEffect
        if (next.isNull("thread")) gateway.left = next.str("project") else trail.open(next.str("thread"))
    }
    LaunchedEffect(
        gateway.goTo, gateway.goToArtifact, gateway.startOver, gateway.left, gateway.panel, gateway.notifications.openList, gateway.html.openPrompt
    ) {
        if (gateway.notifications.openList) {
            trail.go(Place.Notifications)
            gateway.notifications.openList = false
        }
        gateway.goTo?.let {
            trail.closePanel()
            trail.open(it)
            gateway.goTo = null
        }
        gateway.goToArtifact?.let { (id, name) ->
            trail.closePanel()
            trail.go(Place.Artifact(id, name))
            gateway.goToArtifact = null
        }
        gateway.startOver?.let {
            if (it.isNotEmpty()) gateway.lastProject = it
            trail.go(Place.New)
            gateway.startOver = null
        }
        gateway.left?.let {
            if (it.isNotEmpty()) gateway.lastProject = it
            trail.leave()
            gateway.left = null
        }
        gateway.panel?.let {
            if (trail.thread != it.str("thread")) trail.open(it.str("thread"))
            trail.atThreads = false
            trail.closePanel()
            trail.opens(it)
            gateway.panel = null
        }
        gateway.html.openPrompt?.let {
            focus.clearFocus()
            trail.go(Place.New)
        }
    }
    LaunchedEffect(trail.place) {
        val id = trail.thread
        when {
            id != null -> gateway.ask("open", "thread" to id)
            trail.place != Place.Empty -> gateway.ask("close")
        }
        choosing.close()
        card.close()
        val draft = if (trail.place == Place.New) "new" else id
        if (draft != null && gateway.shot in listOf("new", "thread")) {
            val typed = gateway.typed.takeIf { gateway.shotOpens == null }
            (gateway.shotTypes ?: typed)?.let { gateway.type(draft, it) }
        }
    }
    val listed = trail.thread?.let(gateway::overview)
    LaunchedEffect(trail.thread, gateway.screens, listed) {
        val thread = trail.thread ?: return@LaunchedEffect
        if (gateway.shot == "live") {
            val screens = gateway.screens?.takeIf { it.str("thread") == thread }
            val screen = screens?.rows("open")?.firstOrNull() ?: return@LaunchedEffect
            if (trail.panel == null) trail.opens(json("panel" to "screen", "screen" to screen))
        } else if (gateway.shot == "panel") {
            if (trail.panel == null) trail.lists()
            if (listed != null && trail.panelPage == "list") trail.opensForShot(gateway.shotPanel, listed)
        }
    }
    val canOpen = if (trail.place == Place.New) gateway.start != null else gateway.models.obj(trail.thread.orEmpty()) != null
    if (gateway.shotOpens != null && canOpen) LaunchedEffect(Unit) {
        trail.thread?.let { card.openForShot(gateway, it) } ?: choosing.openForShot(gateway.shotOpens)
    }
    val signInProfile = gateway.signIn?.let { signIn ->
        gateway.state.rows("profiles").find { it.str("id") == signIn.str("profile") }
    }
    LaunchedEffect(gateway.signIn, signInProfile) {
        if (gateway.signIn != null && signInProfile == null) gateway.signIn = null
    }
    val onCoverToasts = remember(gateway) {
        { on: Boolean ->
            gateway.coveringSheets = if (on) gateway.coveringSheets + 1 else (gateway.coveringSheets - 1).coerceAtLeast(0)
        }
    }
    CompositionLocalProvider(LocalOnCoverToasts provides onCoverToasts) {
        gateway.signIn?.let { signIn ->
            if (signInProfile != null) AddProfileSheet(gateway, signInProfile, signIn.str("device").ifEmpty { null },
                dismiss = { gateway.signIn = null }, habitat = signIn.str("habitat").ifEmpty { null })
        }
        if (gateway.shot == "limits") LaunchedEffect(trail.thread) {
            gateway.showsUsage = trail.thread?.let(gateway::info)?.str("profile")
        }
        gateway.showsUsage?.let { profile ->
            UsageSheet(gateway, profile, { trail.go(Place.Settings("profile:$it")) }) { gateway.showsUsage = null }
        }
        gateway.spaceForm?.let { form ->
            SpaceFormSheet(gateway, form)
        }
        gateway.permissionSheet?.let { sheet ->
            PermissionSheet(gateway, sheet)
        }
        LaunchedEffect(gateway.hasPages) {
            if (!gateway.hasPages) showsPages = false
        }
        if (showsPages && gateway.hasPages) {
            PagesSheet(
                gateway = gateway,
                choose = { chosen ->
                    showsPages = false
                    gateway.ask("chose", "thread" to null)
                    trail.go(chosen)
                },
                dismiss = { showsPages = false }
            )
        }
        val kept = rememberSaveableStateHolder()
        trail.page?.id?.let { page -> DisposableEffect(page) { onDispose { kept.removeState(page) } } }
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val screenHeight = maxHeight
            val phone = maxWidth < 600.dp || screenHeight < 480.dp
            val talkSize = if (phone) TalkSize.onItsOwn else TalkSize.besideOthers
            val three = maxWidth >= 1080.dp
            val hasPagesSheet = showsPages && gateway.hasPages
            val hasSpaceSheet = gateway.spaceForm != null || spaceSheetPresenting
            val hasPermissionSheet = gateway.permissionSheet != null
            val isAway = phone && (trail.atThreads || trail.panel != null) || !phone && trail.expanded
            val covered = isAway || card.showsAll || gateway.showsUsage != null || hasPagesSheet || hasSpaceSheet || hasPermissionSheet
            val hasModalPanel = phone && trail.panel != null
            val hasCoveringSheet = gateway.coveringSheets > 0 || card.showsAll
            val toastsVisible = !hasCoveringSheet
            LaunchedEffect(toastsVisible) {
                gateway.setToastsVisible(toastsVisible)
            }
            DisposableEffect(Unit) {
                onDispose { gateway.setToastsVisible(false) }
            }
            LaunchedEffect(card.showsAll && isAway) {
                if (card.showsAll && isAway) {
                    trail.expanded = false
                    trail.atThreads = false
                    if (phone) trail.closePanel()
                }
            }
            LaunchedEffect(gateway.replyPickedFromPanel) {
                if (gateway.replyPickedFromPanel != null) {
                    gateway.replyPickedFromPanel = null
                    trail.expanded = false
                    if (phone) trail.closePanel()
                }
            }
            DisposableEffect(covered, trail.thread) {
                gateway.notifications.visible = trail.thread.takeUnless { covered }
                onDispose { gateway.notifications.visible = null }
            }
            LaunchedEffect(covered) {
                if (covered) focus.clearFocus()
                gateway.ask("covered", "on" to covered)
            }
            BackHandler(phone && !trail.atThreads) { trail.atThreads = true }
            BackHandler(trail.canGoBack && !(phone && trail.atThreads)) { trail.goesBack() }
            val menu = remember { FocusRequester() }
            val hasMenu = choosing.isOpen && !choosing.showsAll || card.isOpen && !card.showsAll
            CompositionLocalProvider(
                LocalCovered provides covered, LocalBehindMenu provides hasMenu, LocalTalkSize provides talkSize
            ) {
                val back = if (choosing.isOpen) choosing::back else card::back
                val isBehind = if (hasMenu) Modifier.interceptKeys(menu, back).leadsTo(menu).clearAndSetSemantics {} else Modifier
                Box(isBehind.fillMaxSize()) {
                    val openPages = {
                        focus.clearFocus()
                        showsPages = true
                    }
                    if (phone) Drawer(gateway, choosing, card, acts, trail, kept, hasPagesSheet, hasSpaceSheet, openPages)
                    else Columns(gateway, choosing, card, acts, trail, kept, three, hasPagesSheet, hasSpaceSheet, openPages)
                    if (!hasModalPanel && !hasCoveringSheet) {
                        val toastTop = Size.bar.grown + 8.dp
                        val toastMax = (screenHeight - toastTop - 80.dp).coerceAtLeast(80.dp)
                        ToastOverlay(
                            gateway = gateway,
                            alignment = if (phone) Alignment.TopCenter else Alignment.TopEnd,
                            topInset = toastTop,
                            horizontalPadding = if (phone) 16.dp else 32.dp,
                            maxHeight = if (screenHeight < 480.dp) toastMax else null,
                            modifier = Modifier.safeDrawingPadding()
                        )
                    }
                }
            }
            CompositionLocalProvider(LocalTalkSize provides talkSize) {
                ChoiceMenu(gateway, choosing, menu)
                ThreadCardOver(gateway, card, acts, menu) { trail.go(Place.Settings(it)) }
            }
            Asking(gateway, acts)
        }
    }

    val ready = when (gateway.shot) {
        "new" -> gateway.start != null || gateway.state.rows("projects").isEmpty()
        "profiles", "profile" -> gateway.usage?.bool("is_known") == true
        "limits" -> gateway.usage?.bool("is_known") == true && gateway.showsUsage != null
        "live" -> gateway.liveReady
        "panel" -> gateway.panelReady
        "page" -> if (trail.thread == null) gateway.panelReady else gateway.loaded
        "lock", "locked" -> false
        "jump" -> gateway.typed.isNullOrBlank() || gateway.found?.str("typed") == gateway.typed.trim()
        "thread", "sidebar" -> trail.thread?.let { gateway.loaded && gateway.pageWaiting[it] == "no" } ?: true
        else -> true
    }
    val offline = gateway.hasReachabilityIssue && gateway.shot in listOf("sidebar", "reachability")
    val isAsShot = (gateway.shotOpens == null || choosing.isOpen || card.isOpen) &&
        (gateway.shotTypes == null || WindowInsets.ime.getBottom(LocalDensity.current) > 0) &&
        (gateway.says == null || gateway.speech.pretended?.isHeard == true)
    ShotReady(gateway, offline || ready && isAsShot && gateway.standing == "online")
}

@Composable
private fun Drawer(
    gateway: Gateway,
    choosing: Choosing,
    card: ThreadCard,
    acts: Acts,
    trail: Trail,
    kept: SaveableStateHolder,
    showsPages: Boolean,
    hasSpaceSheet: Boolean,
    showPages: () -> Unit
) {
    val look = LocalLook.current
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val pixels = with(LocalDensity.current) { maxWidth.toPx().coerceAtLeast(1f) }
        val out = trail.atThreads
        var dragged by remember { mutableStateOf<Float?>(null) }
        val shown by animateFloatAsState(
            dragged ?: if (out) 1f else 0f,
            tween(if (LocalStill.current || dragged != null) 0 else Motion.usual, easing = Motion.curve)
        )
        val drag = Modifier.draggable(
            rememberDraggableState { delta ->
                dragged = ((dragged ?: shown) + delta / pixels).coerceIn(0f, 1f)
            },
            Orientation.Horizontal,
            onDragStopped = { speed ->
                val predicted = (dragged ?: shown) + 0.2f * speed / pixels
                trail.atThreads = predicted > if (out) 2f / 3f else 1f / 3f
                dragged = null
            }
        )
        val hidden = if (out || trail.panel != null) Modifier.clearAndSetSemantics {} else Modifier
        Box(hidden.fillMaxSize().safeDrawingPadding()) {
            CompositionLocalProvider(LocalInDrawer provides true, LocalUnderThreads provides out) {
                MainPane(gateway, choosing, card, trail, kept) { trail.atThreads = true }
            }
        }
        val isHtml = trail.page?.takeIf { trail.place is Place.Page }?.let { gateway.look(it.now) }?.bool("html") == true
        val strip = if (isHtml) Modifier.safeDrawingPadding().height(Size.bar) else Modifier.fillMaxHeight()
        Spacer(strip.width(16.dp).then(drag))
        if (shown > 0f) {
            Spacer(Modifier.fillMaxSize().background(look.deep.copy(alpha = shown * if (look.isDark) 0.6f else 0.4f)))
            Box(
                Modifier.offset { IntOffset(((shown - 1) * pixels).roundToInt(), 0) }
                    .fillMaxSize().background(look.rail).then(drag)
                    .safeDrawingPadding().padding(horizontal = 8.dp)
            ) {
                Sidebar(gateway, acts, trail, showsPages, showPages)
            }
        }
        if (trail.panel != null) {
            Sheet(trail::closePanel, large = true, handle = false, hasPages = true) {
                Box(Modifier.fillMaxWidth().fillMaxHeight(0.94f)) { SidePanel(gateway, card, trail, false, showsPages, hasSpaceSheet) }
            }
        }
    }
}

@Composable
private fun Columns(
    gateway: Gateway,
    choosing: Choosing,
    card: ThreadCard,
    acts: Acts,
    trail: Trail,
    kept: SaveableStateHolder,
    three: Boolean,
    showsPages: Boolean,
    hasSpaceSheet: Boolean,
    showPages: () -> Unit
) {
    val look = LocalLook.current
    val focus = LocalFocusManager.current
    val hasList = !trail.expanded && !trail.listHidden && (three || trail.panel == null)
    BoxWithConstraints(Modifier.fillMaxSize().background(look.rail)) {
        val width = (maxWidth * 0.37f).coerceIn(280.dp, 320.dp) - 16.dp
        val rest = maxWidth - 32.dp - if (hasList) width + 16.dp else 0.dp
        val column = ReadingColumn.within(if (trail.panel != null && !trail.expanded) (rest - 16.dp) / 2 else rest)
        Row(
            Modifier.fillMaxSize().safeDrawingPadding().padding(horizontal = 16.dp),
            horizontalArrangement = Arrangement.spacedBy(16.dp)
        ) {
            if (hasList) {
                Box(Modifier.width(width).padding(bottom = column.besideGround)) {
                    Sidebar(gateway, acts, trail, showsPages, showPages) {
                        focus.clearFocus()
                        trail.listHidden = true
                    }
                }
            }
            val pane = Modifier.weight(1f).fillMaxHeight().clip(RoundedCornerShape(Rounded.popup)).background(look.ink)
            if (!trail.expanded) Box(pane) {
                MainPane(gateway, choosing, card, trail, kept, if (hasList) null else {
                    {
                        if (!three) trail.closePanel()
                        trail.listHidden = false
                    }
                })
            }
            if (trail.panel != null) Box(pane) { SidePanel(gateway, card, trail, true, showsPages, hasSpaceSheet) }
        }
    }
}

@Composable
private fun SidePanel(
    gateway: Gateway,
    card: ThreadCard,
    trail: Trail,
    wide: Boolean,
    showsPages: Boolean,
    hasSpaceSheet: Boolean
) {
    val thread = trail.thread ?: return
    val expand: (() -> Unit)? = if (wide) ({ trail.expanded = !trail.expanded }) else null
    val showMessage = { if (wide) trail.expanded = false else trail.closePanel() }
    val covered = !wide && trail.atThreads || card.showsAll || gateway.showsUsage != null || showsPages || hasSpaceSheet || gateway.permissionSheet != null
    CompositionLocalProvider(LocalCovered provides covered) {
        PanelPane(gateway, thread, trail, expand, isModal = !wide, showMessage)
    }
}

@Composable
private fun MainPane(
    gateway: Gateway, choosing: Choosing, card: ThreadCard, trail: Trail, kept: SaveableStateHolder, showSidebar: (() -> Unit)?
) {
    val look = LocalLook.current
    when (val place = trail.place) {
        is Place.Thread -> ThreadScreen(gateway, card, place.id, trail, showSidebar)
        Place.New -> NewThreadScreen(gateway, choosing, showSidebar, trail::open)
        is Place.Settings -> SettingsScreen(gateway, showSidebar, place.route, trail::open) {
            trail.go(Place.Page(it))
        }
        Place.Notifications -> NotificationsScreen(gateway, showSidebar, trail::open)
        is Place.Page -> trail.page?.let { page ->
            kept.SaveableStateProvider(page.id) { PageScreen(gateway, trail, showSidebar) }
        }
        is Place.Artifact -> ArtifactPage(
            gateway = gateway,
            thread = null,
            artifactId = place.id,
            initialName = place.name,
            header = AroundPanel(
                isExpanded = true,
                expand = null,
                back = showSidebar,
                close = { showSidebar?.invoke() }
            ),
            onStartThread = { project ->
                if (!project.isNullOrEmpty()) {
                    gateway.lastProject = project
                    gateway.ask("compose", "project" to project)
                }
                trail.go(Place.New)
            }
        )
        Place.Empty -> Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
            if (showSidebar != null) {
                Box(Modifier.align(Alignment.Start)) { ShowSidebarButton(backToThreads = false, showSidebar) }
            }
            Spacer(Modifier.weight(1f))
            val words = when {
                !gateway.state.bool("synced") -> "Waiting for ${gateway.name.ifEmpty { "your gateway" }}."
                gateway.state.obj("threads")?.length() == 0 -> "No threads yet."
                else -> gateway.state.str("all_quiet")
            }
            Text(words, color = look.text, style = Type.greeting.copy(fontSize = Size.title))
            if (gateway.canOperate) {
                Spacer(Modifier.height(14.dp))
                Text("New thread", Modifier.background(look.raise2, RoundedCornerShape(Rounded.control))
                    .press { trail.go(Place.New) }.padding(14.dp), color = look.text, style = Type.control)
            }
            Spacer(Modifier.weight(1f))
        }
    }
}
