package tools.meh.phone

import android.content.Context
import android.content.Intent
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.*
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first

internal class BackgroundDelivery(private val gateway: Gateway, private val testing: Boolean) {
    private val work by lazy { WorkManager.getInstance(gateway.context) }
    private val name = "deliver-outbox"
    private val waiting = MutableStateFlow<Boolean?>(null)
    private var staying: Job? = null
    var present = false
        private set
    val awake get() = present || staying?.isActive == true

    fun standing() {
        waiting.value = gateway.canLookAgain && gateway.outboxWaiting > 0
    }

    fun front() {
        present = true
        staying?.cancel()
        if (!testing) work.cancelUniqueWork(name)
    }

    fun back() {
        present = false
        staying = gateway.scope.launch {
            val stays = launch { delay(20_000) }
            val pending = withTimeoutOrNull(20_000) { waiting.first { it == true } }
            if (pending == true) {
                val persist = !testing && !gateway.isDemo
                if (persist) schedule()
                val drained = drain()
                if (persist && drained) work.cancelUniqueWork(name)
            }
            stays.join()
            gateway.ask("falls_asleep")
        }
    }

    private fun schedule() {
        val request = OneTimeWorkRequestBuilder<DeliverOutbox>()
            .setConstraints(Constraints.Builder().setRequiredNetworkType(NetworkType.CONNECTED).build())
            .setInitialDelay(1, TimeUnit.MINUTES)
            .build()
        work.enqueueUniqueWork(name, ExistingWorkPolicy.KEEP, request)
    }

    private suspend fun drain() = withTimeoutOrNull(25_000) {
        if (waiting.first { it != null } == true) {
            gateway.lookAgain()
            waiting.first { it == false }
        }
        true
    } ?: false

    suspend fun retry(): Boolean {
        if (present || gateway.isDemo) return true
        if (awake || testing || gateway.phone == 0L) return false
        staying = currentCoroutineContext().job
        return try {
            drain()
        } finally {
            if (!present) gateway.ask("falls_asleep")
        }
    }
}

class DeliverOutbox(context: Context, parameters: WorkerParameters) : CoroutineWorker(context, parameters) {
    override suspend fun doWork() = withContext(Dispatchers.Main.immediate) {
        val gateway = (applicationContext as Meh).gateway(Intent())
        if (gateway.delivery.retry()) Result.success() else Result.retry()
    }
}
