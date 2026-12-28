package tools.meh.phone

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import kotlinx.coroutines.launch

private const val outOfViewAfter = 1000L

@Composable
fun PairScreen(gateway: Gateway, onBack: (() -> Unit)? = null) {
    val look = LocalLook.current
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    val device = deviceKind()
    val camera = context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
    val still = LocalStill.current
    var pasting by rememberSaveable { mutableStateOf(!camera || still || gateway.invited != null) }
    var link by remember { mutableStateOf("") }
    var pairing by remember { mutableStateOf(false) }
    var trouble by remember { mutableStateOf<String?>(null) }
    val removed = gateway.standing == "removed" || gateway.isRemoved
    val how = if (pasting) {
        "On your computer, open Settings, then Devices, then Add device. Choose Phone, copy the link and paste it here."
    } else {
        "On your computer, open Settings, then Devices, then Add device, and choose Phone. Point the camera at the code it shows."
    }

    fun pair(asked: String) {
        if (pairing || asked.isBlank()) return
        val trimmed = asked.trim()
        val uri = Uri.parse(trimmed)
        focus.clearFocus()
        gateway.invited = null
        trouble = null
        pairing = true
        gateway.scope.launch {
            try {
                if (uri.scheme == "meh" && uri.host == "demo") {
                    val scenario = uri.path.orEmpty().trim('/').ifEmpty { "typical" }
                    gateway.enterDemo(scenario)
                } else {
                    val name = Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
                        ?.takeIf { it.isNotBlank() } ?: Build.MODEL
                    gateway.request(json(
                        "ask" to "pair", "link" to trimmed, "code" to "",
                        "name" to name, "model" to Build.MODEL
                    ))
                }
            } catch (error: kotlinx.coroutines.CancellationException) {
                throw error
            } catch (error: Exception) {
                trouble = error.message ?: "Couldn't pair this $device."
            } finally {
                pairing = false
            }
        }
    }

    LaunchedEffect(gateway.invited) { gateway.invited?.let { pair(it) } }

    Box(Modifier.fillMaxSize().background(look.ink).verticalScroll(rememberScrollState()), Alignment.TopCenter) {
        Column(
            Modifier.widthIn(max = 440.dp).fillMaxWidth().padding(start = 24.dp, end = 24.dp, top = if (onBack == null) 40.dp else 12.dp, bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(20.dp)
        ) {
            if (onBack != null) {
                Row(
                    Modifier.heightIn(min = Size.row).press(action = onBack),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon("chevron-left", Size.iconAlone, look.quiet)
                    Text("Back", style = Type.sans(Size.control, FontWeight.Medium), color = look.quiet)
                }
            }
            Text("meh", Modifier.semantics { heading() }, style = Type.name.copy(fontSize = 44.sp), color = look.text)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(if (removed) "Pair it again" else "Pair this $device", style = Type.pageTitle, color = look.text)
                val explanation = if (removed && gateway.why.isNotEmpty()) {
                    val lead = if (gateway.why.endsWith(".")) gateway.why else "${gateway.why}."
                    "$lead $how"
                } else {
                    how
                }
                Text(
                    explanation,
                    style = Type.reading, color = look.quiet, lineHeight = 24.sp
                )
            }
            if (!pasting) Viewfinder(pairing) { pair(it) }
            (trouble ?: gateway.startError)?.let { FailedLine(it) }
            if (pasting) {
                LinkField(link, { link = it }) { pair(link) }
                val enabled = !pairing && link.isNotBlank()
                Box(
                    Modifier.fillMaxWidth().heightIn(min = Size.row).press(enabled) { pair(link) }
                        .background(if (enabled || pairing) look.text else look.raise3, RoundedCornerShape(Rounded.control)),
                    contentAlignment = Alignment.Center
                ) {
                    Text(
                        if (pairing) "Pairing" else "Pair",
                        style = Type.sans(Size.control, FontWeight.SemiBold),
                        color = if (enabled || pairing) look.ink else look.faint
                    )
                }
            }
            if (camera) {
                QuietButton(if (pasting) "Scan the code instead" else "Paste a link instead") {
                    pasting = !pasting
                    trouble = null
                }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon("lock", modifier = Modifier.padding(top = 1.dp))
                Text(
                    "Whoever opens meh on this $device can then run things on your devices.",
                    style = Type.control, color = look.text
                )
            }
        }
    }
}

@Composable
fun QuietButton(words: String, action: () -> Unit) {
    Box(Modifier.heightIn(min = Size.row).press(action = action), contentAlignment = Alignment.CenterStart) {
        Text(words, style = Type.control, color = LocalLook.current.quiet)
    }
}

@Composable
private fun LinkField(link: String, change: (String) -> Unit, submit: () -> Unit) {
    val look = LocalLook.current
    var focused by remember { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text("Link", style = Type.sans(Size.note, FontWeight.SemiBold), color = look.quiet)
        BasicTextField(
            link, change,
            Modifier.fillMaxWidth().height(Size.row).onFocusChanged { focused = it.isFocused }
                .background(if (focused && look.isDark) look.raise3 else look.raise2, RoundedCornerShape(Rounded.control))
                .padding(horizontal = 12.dp).semantics { contentDescription = "Link" },
            singleLine = true,
            textStyle = Type.control.copy(color = look.text),
            cursorBrush = SolidColor(look.text),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { submit() }),
            decorationBox = { field ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (link.isEmpty()) {
                        Text("meh://pair/192.168.1.20:7433/#K7Q4M2", style = Type.control, color = look.quiet, maxLines = 1)
                    }
                    field()
                }
            }
        )
    }
}

@Composable
private fun Viewfinder(pairing: Boolean, scan: (String) -> Unit) {
    val context = LocalContext.current
    val look = LocalLook.current
    val permission = Manifest.permission.CAMERA
    fun granted() = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED
    var allowed by remember { mutableStateOf(if (granted()) true else null) }
    val request = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { allowed = it }
    LaunchedEffect(Unit) { if (allowed == null) request.launch(permission) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) {
        if (allowed != null) allowed = granted()
    }
    if (allowed == null) {
        Spacer(Modifier.fillMaxWidth().aspectRatio(1f))
        return
    }
    if (allowed == false) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                "meh can't use the camera. Allow it in Settings, or paste the link instead.",
                style = Type.control, color = look.text
            )
            QuietButton("Open Settings") {
                val app = Uri.parse("package:${context.packageName}")
                context.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, app))
            }
        }
        return
    }

    val owner = LocalLifecycleOwner.current
    val preview = remember(context) {
        PreviewView(context).apply { implementationMode = PreviewView.ImplementationMode.COMPATIBLE }
    }
    var failed by remember { mutableStateOf(false) }
    if (failed) {
        FailedLine("Couldn't open the camera. Paste the link instead.")
        return
    }
    Box(
        Modifier.fillMaxWidth().aspectRatio(1f).clip(RoundedCornerShape(Rounded.control))
            .semantics { contentDescription = if (pairing) "Pairing" else "Camera, looking for the code" },
        contentAlignment = Alignment.Center
    ) {
        AndroidView(factory = { preview }, modifier = Modifier.fillMaxSize())
        if (pairing) {
            Spacer(Modifier.matchParentSize().background(look.deep.copy(alpha = 0.7f)))
            Text("Pairing", style = Type.heading, color = look.text)
        }
    }
    val onLink by rememberUpdatedState(scan)
    DisposableEffect(owner, preview) {
        val ready = ProcessCameraProvider.getInstance(context)
        val executor = Executors.newSingleThreadExecutor()
        val camera = Preview.Builder().build().also { it.surfaceProvider = preview.surfaceProvider }
        val frames = ImageAnalysis.Builder().setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST).build()
        var provider: ProcessCameraProvider? = null
        var disposed = false
        var previous: String? = null
        var seenAt = 0L
        val reader = QRCodeReader()
        frames.setAnalyzer(executor) { image ->
            val link = image.use { reader.find(it) }
            if (link != null && link.startsWith("meh://pair/") && '#' in link) {
                val now = SystemClock.elapsedRealtime()
                val isNew = link != previous || now - seenAt > outOfViewAfter
                previous = link
                seenAt = now
                if (isNew) context.mainExecutor.execute { if (!disposed) onLink(link) }
            }
        }
        ready.addListener({
            if (!disposed) try {
                val available = ready.get()
                provider = available
                val lens = if (available.hasCamera(CameraSelector.DEFAULT_BACK_CAMERA)) {
                    CameraSelector.DEFAULT_BACK_CAMERA
                } else CameraSelector.DEFAULT_FRONT_CAMERA
                available.bindToLifecycle(owner, lens, camera, frames)
            } catch (_: Exception) {
                failed = true
            }
        }, context.mainExecutor)
        onDispose {
            disposed = true
            frames.clearAnalyzer()
            provider?.unbind(camera, frames)
            executor.shutdown()
        }
    }
}

private fun QRCodeReader.find(image: ImageProxy): String? {
    val plane = image.planes.first()
    val bytes = ByteArray(plane.buffer.remaining())
    plane.buffer.get(bytes)
    val source = PlanarYUVLuminanceSource(bytes, plane.rowStride, image.height, 0, 0, image.width, image.height, false)
    return try {
        decode(BinaryBitmap(HybridBinarizer(source))).text
    } catch (_: ReaderException) {
        null
    } finally {
        reset()
    }
}
