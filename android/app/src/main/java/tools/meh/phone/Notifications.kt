package tools.meh.phone

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.RemoteViews
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.*
import androidx.core.app.NotificationCompat
import androidx.core.content.edit
import org.json.JSONObject

private const val channel = "threads"
private const val threadsKey = "tools.meh.phone.threads"
private const val signInKey = "tools.meh.phone.signIn"

class Notifications(private val gateway: Gateway) {
    private val context = gateway.context
    private val center = context.getSystemService(NotificationManager::class.java)
    var openList by mutableStateOf(false)
    var visible: String? = null
    var pending by mutableStateOf<JSONObject?>(null)
        private set

    init {
        center.createNotificationChannel(NotificationChannel(channel, "Threads", NotificationManager.IMPORTANCE_DEFAULT))
    }

    fun clear() {
        pending = null
        openList = false
        gateway.goTo = null
        center.cancelAll()
    }

    fun cancelAnswer() {
        pending = null
    }

    fun refresh() {
        val unread = gateway.state.rows("unread").map { it.str("thread") }.toSet()
        val signIns = gateway.state.strings("sign_ins")
        for (item in center.activeNotifications) {
            val to = item.notification.extras.getString(signInKey)
            if (to != null && to !in signIns) center.cancel(item.tag, item.id)
            val threads = item.notification.extras.getStringArray(threadsKey) ?: continue
            if (threads.none(unread::contains)) center.cancel(item.tag, item.id)
        }
    }

    private fun action(intent: Intent) = PendingIntent.getActivity(
        context, 0, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
    )

    private val isAllowed get() = center.areNotificationsEnabled() &&
        center.getNotificationChannel(channel)?.importance != NotificationManager.IMPORTANCE_NONE

    var isDenied by mutableStateOf(false)
        private set

    fun sayIfAllowed() {
        val allowed = isAllowed
        val asked = context.getSharedPreferences("phone", Context.MODE_PRIVATE).getBoolean("askedToNotify", false)
        isDenied = !allowed && (Build.VERSION.SDK_INT < 33 || asked)
        gateway.ask("may_notify", "on" to allowed)
    }

    fun alertToSignIn(event: JSONObject) {
        if (!isAllowed || gateway.isShutOut || gateway.lock.active) return
        val to = event.str("to")
        val route = Uri.Builder().scheme("meh").authority("sign-in").appendPath(to).build()
        val note = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle(event.str("title"))
            .setContentIntent(action(Intent(context, AnswerActivity::class.java).setData(route)))
            .setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .addExtras(Bundle().apply { putString(signInKey, to) })
        center.notify("sign-in $to", 0, note.build())
    }

    fun alertAboutDevice(event: JSONObject) {
        if (!isAllowed || gateway.isShutOut || gateway.lock.active) return
        val device = event.str("device")
        val body = event.str("text")
        val route = Intent(context, AnswerActivity::class.java).setData(Uri.parse("meh://notifications"))
        val note = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle(event.str("title").ifBlank { "meh" })
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(action(route))
            .setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
        center.notify("device $device ${event.str("title").hashCode()}", 0, note.build())
    }

    fun alert(event: JSONObject) {
        if (!isAllowed || gateway.isShutOut) return
        val threads = event.strings("threads")
        val thread = threads.firstOrNull() ?: return
        if (threads.size == 1 && visible == thread && gateway.lock.active) return
        val route = if (threads.size == 1) {
            Intent(context, MainActivity::class.java).setData(Uri.parse("meh://thread/$thread"))
        } else {
            Intent(context, AnswerActivity::class.java).setData(Uri.parse("meh://notifications"))
        }
        val body = event.str("text")
        val id = "$thread ${event.str("why")} ${body.hashCode()}"
        val note = NotificationCompat.Builder(context, channel)
            .setSmallIcon(R.drawable.notification)
            .setContentTitle(event.str("title").ifBlank { "meh" })
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(action(route))
            .setAutoCancel(true)
            .setVisibility(NotificationCompat.VISIBILITY_PRIVATE)
            .addExtras(Bundle().apply { putStringArray(threadsKey, threads.toTypedArray()) })
        val question = event.str("question")
        if (question.isNotEmpty()) {
            val choices = event.strings("choices").take(4)
            val rows = if (choices.size == 4) RemoteViews(context.packageName, R.layout.answers) else null
            val buttons = listOf(R.id.first, R.id.second, R.id.third, R.id.fourth)
            for ((index, text) in choices.withIndex()) {
                val uri = Uri.Builder().scheme("meh").authority("answer").appendPath(thread)
                    .appendPath(question).appendPath(index.toString()).build()
                val answer = action(Intent(context, AnswerActivity::class.java).setData(uri)
                    .putExtra("text", text).putExtra("notification", id))
                if (rows == null) {
                    note.addAction(NotificationCompat.Action.Builder(null, text, answer)
                        .setAuthenticationRequired(true).build())
                } else {
                    rows.setTextViewText(buttons[index], text)
                    rows.setOnClickPendingIntent(buttons[index], answer)
                }
            }
            if (rows != null) {
                rows.setTextViewText(R.id.question, body)
                note.setCustomBigContentView(rows).setStyle(NotificationCompat.DecoratedCustomViewStyle())
            }
        }
        center.notify(id, 0, note.build())
    }

    fun respond(intent: Intent) {
        if (gateway.isShutOut) return
        val uri = intent.data ?: return
        if (uri.host == "notifications") {
            gateway.ask("chose")
            openList = true
            return
        }
        if (uri.host == "sign-in") {
            gateway.signIn(uri.lastPathSegment ?: return)
            return
        }
        if (uri.host != "answer" || uri.pathSegments.size != 3) return
        val (thread, question) = uri.pathSegments
        val text = intent.getStringExtra("text") ?: return
        center.cancel(intent.getStringExtra("notification"), 0)
        pending = json("ask" to "answer", "thread" to thread, "question" to question, "text" to text)
        gateway.ask("chose", "thread" to thread)
        gateway.goTo = thread
    }
}

class AnswerActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (savedInstanceState == null && intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY == 0) {
            (application as Meh).gateway(intent).notifications.respond(intent)
            startActivity(Intent(this, MainActivity::class.java))
        }
        finish()
    }
}

@Composable
fun NotificationAccess(gateway: Gateway) {
    val notifications = gateway.notifications
    val pending = notifications.pending
    LaunchedEffect(pending) {
        if (pending != null && gateway.lock.active && pending === notifications.pending) {
            notifications.cancelAnswer()
            gateway.ask(pending)
        }
    }
    if (Build.VERSION.SDK_INT >= 33 && gateway.shot == null && gateway.standing == Standing.Online) {
        val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { notifications.sayIfAllowed() }
        LaunchedEffect(Unit) {
            val context = gateway.context
            val prefs = context.getSharedPreferences("phone", Context.MODE_PRIVATE)
            if (!prefs.getBoolean("askedToNotify", false) &&
                context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) {
                prefs.edit { putBoolean("askedToNotify", true) }
                permission.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }
}
