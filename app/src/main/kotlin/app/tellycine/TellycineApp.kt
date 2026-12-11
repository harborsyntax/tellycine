package app.tellycine

import android.app.Activity
import android.app.Application
import android.content.Context
import android.os.Bundle
import app.tellycine.data.ProblemLog
import coil3.ImageLoader
import coil3.PlatformContext
import coil3.SingletonImageLoader
import coil3.disk.DiskCache
import coil3.disk.directory
import coil3.memory.MemoryCache
import coil3.network.okhttp.OkHttpNetworkFetcherFactory
import coil3.request.crossfade
import kotlinx.coroutines.launch

class TellycineApp : Application(), SingletonImageLoader.Factory {

    lateinit var container: AppContainer
        private set

    override fun onCreate() {
        super.onCreate()
        // First, so an error anywhere after is kept for Settings to show.
        ProblemLog.install(this)
        container = AppContainer(this)
        container.appScope.launch { container.problems.load() }
        container.syncManager.start()
        registerActivityLifecycleCallbacks(Shown(container.syncManager::setShown))
        container.tmdb.start()
    }

    override fun newImageLoader(context: PlatformContext): ImageLoader =
        ImageLoader.Builder(context)
            .components { add(OkHttpNetworkFetcherFactory(callFactory = { container.httpClient })) }
            .memoryCache { MemoryCache.Builder().maxSizePercent(context, 0.2).build() }
            .diskCache {
                DiskCache.Builder()
                    .directory(context.cacheDir.resolve("images"))
                    .maxSizeBytes(256L * 1024 * 1024)
                    .build()
            }
            .crossfade(true)
            .build()
}

val Context.container: AppContainer get() = (applicationContext as TellycineApp).container

/**
 * Says when the app comes on screen (its first screen starts) and when it goes off it (its last
 * one stops), for what's done while it's open: a screen turning round is neither.
 */
internal class Shown(private val onChange: (Boolean) -> Unit) : Application.ActivityLifecycleCallbacks {
    private var started = 0
    private var turning = false

    override fun onActivityStarted(activity: Activity) {
        if (++started == 1 && !turning) onChange(true)
        turning = false
    }

    override fun onActivityStopped(activity: Activity) {
        started--
        // It starts again straight away, turned round.
        if (activity.isChangingConfigurations) {
            turning = true
            return
        }
        if (started == 0) onChange(false)
    }

    override fun onActivityDestroyed(activity: Activity) {}
    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
}
