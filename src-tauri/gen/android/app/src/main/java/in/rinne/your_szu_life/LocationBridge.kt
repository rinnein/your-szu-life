package `in`.rinne.your_szu_life

import android.Manifest
import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import java.lang.ref.WeakReference
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Android 原生 GPS 定位桥：直接通过 [LocationManager] 发起定位请求。
 *
 * 优先监听 [LocationManager.GPS_PROVIDER] 唤起硬件 GNSS，同时在室内信号弱时允许
 * Fused/Network 定位在短暂等待 GPS 后兜底；返回的坐标为 WGS-84，由 Rust 侧统一转换。
 */
object LocationBridge {
  private const val MIN_TIMEOUT_MS = 5_000L
  private const val MAX_TIMEOUT_MS = 30_000L
  private const val GPS_GRACE_MS = 5_000L

  @Volatile private var applicationContext: Context? = null
  @Volatile private var activity: WeakReference<Activity> = WeakReference(null)
  @Volatile private var activeCancel: Runnable? = null

  @JvmStatic external fun nativeLocationResult(status: String, payload: String)

  @JvmStatic
  fun bindActivity(activity: Activity) {
    this.applicationContext = activity.applicationContext
    this.activity = WeakReference(activity)
  }

  @JvmStatic
  fun unbindActivity(activity: Activity) {
    if (this.activity.get() === activity) {
      this.activity = WeakReference(null)
    }
  }

  @JvmStatic
  fun requestCurrentLocation(timeoutMs: Long) {
    runCatching {
          val context = applicationContext ?: return fail("应用上下文不可用")
          val current = activity.get() ?: return fail("当前没有可用的界面")
          if (current.isFinishing) return fail("界面正在关闭")
          val effectiveTimeout = timeoutMs.coerceIn(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
          current.runOnUiThread {
            runCatching {
                  ensurePermissionThenLocate(context, current, effectiveTimeout)
                }
                .onFailure { fail("启动定位失败：${it.message ?: "未知错误"}") }
          }
        }
        .onFailure { fail("启动定位失败：${it.message ?: "未知错误"}") }
  }

  private fun ensurePermissionThenLocate(
      context: Context,
      current: Activity,
      timeoutMs: Long,
  ) {
    val hasFine = hasPermission(context, Manifest.permission.ACCESS_FINE_LOCATION)
    if (hasFine) {
      startLocationRequest(context, timeoutMs)
      return
    }
    val host = current as? WryActivity
    if (host == null || host.isFinishing) {
      if (hasPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION)) {
        startLocationRequest(context, timeoutMs)
      } else {
        fail("未授予定位权限，请在系统设置中允许位置权限")
      }
      return
    }
    val permissions =
        arrayOf(
            Manifest.permission.ACCESS_FINE_LOCATION,
            Manifest.permission.ACCESS_COARSE_LOCATION,
        )
    host.requestPermissions(permissions) {
      val fineNow = hasPermission(context, Manifest.permission.ACCESS_FINE_LOCATION)
      val coarseNow = hasPermission(context, Manifest.permission.ACCESS_COARSE_LOCATION)
      if (!fineNow && !coarseNow) {
        fail("未授予定位权限，请在系统设置中允许位置权限")
      } else {
        startLocationRequest(context, timeoutMs)
      }
    }
  }

  @SuppressLint("MissingPermission")
  private fun startLocationRequest(context: Context, timeoutMs: Long) {
    activeCancel?.run()
    activeCancel = null

    val manager =
        context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
            ?: return fail("当前设备不支持定位服务")

    if (!isLocationServiceEnabled(manager)) {
      return fail("系统定位服务已关闭，请先开启系统定位开关")
    }

    val hasFine = hasPermission(context, Manifest.permission.ACCESS_FINE_LOCATION)
    val providers = runCatching { manager.allProviders }.getOrDefault(emptyList())
    val gpsEnabled =
        hasFine &&
            providers.contains(LocationManager.GPS_PROVIDER) &&
            isProviderEnabledSafe(manager, LocationManager.GPS_PROVIDER)
    val fusedEnabled =
        Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
            providers.contains(LocationManager.FUSED_PROVIDER) &&
            isProviderEnabledSafe(manager, LocationManager.FUSED_PROVIDER)
    val networkEnabled =
        providers.contains(LocationManager.NETWORK_PROVIDER) &&
            isProviderEnabledSafe(manager, LocationManager.NETWORK_PROVIDER)

    val fallbackProvider =
        when {
          fusedEnabled -> LocationManager.FUSED_PROVIDER
          networkEnabled -> LocationManager.NETWORK_PROVIDER
          else -> null
        }

    if (!gpsEnabled && fallbackProvider == null) {
      return fail("没有可用的定位源，请开启 GPS 或网络定位")
    }

    val handler = Handler(Looper.getMainLooper())
    val finished = AtomicBoolean(false)
    val startTimeMs = System.currentTimeMillis()
    var bestFallback: Location? = null
    var graceScheduled = false
    var gpsListener: LocationListener? = null
    var fallbackListener: LocationListener? = null
    var timeoutRunnable: Runnable? = null
    var graceRunnable: Runnable? = null

    fun cleanup() {
      timeoutRunnable?.let { handler.removeCallbacks(it) }
      graceRunnable?.let { handler.removeCallbacks(it) }
      gpsListener?.let { runCatching { manager.removeUpdates(it) } }
      fallbackListener?.let { runCatching { manager.removeUpdates(it) } }
      activeCancel = null
    }

    fun finishSuccess(location: Location) {
      if (!finished.compareAndSet(false, true)) return
      cleanup()
      nativeLocationResult("ok", locationToJson(location))
    }

    fun finishError(message: String) {
      if (!finished.compareAndSet(false, true)) return
      cleanup()
      fail(message)
    }

    activeCancel = Runnable { finishError("定位已取消") }

    val mainTimeout = Runnable {
      val fallback = bestFallback
      if (fallback != null) {
        finishSuccess(fallback)
      } else {
        finishError("GPS 定位超时，请移至窗边或室外后重试")
      }
    }
    timeoutRunnable = mainTimeout
    handler.postDelayed(mainTimeout, timeoutMs)

    if (gpsEnabled) {
      val listener =
          createListener { location ->
            if (isValidCoordinates(location)) {
              finishSuccess(location)
            }
          }
      gpsListener = listener
      runCatching {
            manager.requestLocationUpdates(
                LocationManager.GPS_PROVIDER,
                0L,
                0f,
                listener,
                Looper.getMainLooper(),
            )
          }
          .onFailure {
            gpsListener = null
            if (fallbackProvider == null) {
              finishError("无法启动 GPS 定位：${it.message ?: "未知错误"}")
              return
            }
          }
    }

    if (fallbackProvider != null) {
      val listener =
          createListener { location ->
            if (!isValidCoordinates(location)) return@createListener
            if (gpsListener == null) {
              finishSuccess(location)
              return@createListener
            }
            val currentBest = bestFallback
            if (currentBest == null || betterAccuracy(location, currentBest)) {
              bestFallback = location
            }
            if (!graceScheduled) {
              graceScheduled = true
              val elapsed = System.currentTimeMillis() - startTimeMs
              val delay = minOf(GPS_GRACE_MS, maxOf(0L, timeoutMs - elapsed))
              val grace = Runnable {
                val chosen = bestFallback
                if (chosen != null) {
                  finishSuccess(chosen)
                }
              }
              graceRunnable = grace
              handler.postDelayed(grace, delay)
            }
          }
      fallbackListener = listener
      runCatching {
            manager.requestLocationUpdates(
                fallbackProvider,
                0L,
                0f,
                listener,
                Looper.getMainLooper(),
            )
          }
          .onFailure {
            fallbackListener = null
            if (gpsListener == null) {
              finishError("无法启动定位服务：${it.message ?: "未知错误"}")
              return
            }
          }
    }
  }

  private fun createListener(onUpdate: (Location) -> Unit): LocationListener =
      object : LocationListener {
        override fun onLocationChanged(location: Location) {
          onUpdate(location)
        }

        @Deprecated("Deprecated in Java")
        @Suppress("OVERRIDE_DEPRECATION")
        override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) = Unit

        override fun onProviderEnabled(provider: String) = Unit

        override fun onProviderDisabled(provider: String) = Unit
      }

  private fun isLocationServiceEnabled(manager: LocationManager): Boolean {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
      return runCatching { manager.isLocationEnabled }.getOrDefault(true)
    }
    return isProviderEnabledSafe(manager, LocationManager.GPS_PROVIDER) ||
        isProviderEnabledSafe(manager, LocationManager.NETWORK_PROVIDER)
  }

  private fun isProviderEnabledSafe(manager: LocationManager, provider: String): Boolean =
      runCatching { manager.isProviderEnabled(provider) }.getOrDefault(false)

  private fun hasPermission(context: Context, permission: String): Boolean =
      context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

  private fun isValidCoordinates(location: Location): Boolean =
      location.latitude.isFinite() &&
          location.longitude.isFinite() &&
          location.latitude in -90.0..90.0 &&
          location.longitude in -180.0..180.0

  private fun betterAccuracy(candidate: Location, existing: Location): Boolean {
    if (!candidate.hasAccuracy()) return false
    if (!existing.hasAccuracy()) return true
    return candidate.accuracy < existing.accuracy
  }

  private fun locationToJson(location: Location): String {
    val provider = location.provider ?: "unknown"
    val accuracy =
        if (location.hasAccuracy() && location.accuracy.isFinite()) {
          location.accuracy.toString()
        } else {
          "null"
        }
    return buildString {
      append("{\"latitude\":")
      append(location.latitude)
      append(",\"longitude\":")
      append(location.longitude)
      append(",\"accuracyM\":")
      append(accuracy)
      append(",\"provider\":")
      append(jsonQuote(provider))
      append(",\"isWgs84\":true}")
    }
  }

  private fun jsonQuote(value: String): String =
      buildString(value.length + 2) {
        append('"')
        value.forEach { character ->
          when (character) {
            '\\' -> append("\\\\")
            '"' -> append("\\\"")
            '\n' -> append("\\n")
            '\r' -> append("\\r")
            '\t' -> append("\\t")
            else -> {
              if (character.code < 0x20) {
                append("\\u")
                append(character.code.toString(16).padStart(4, '0'))
              } else {
                append(character)
              }
            }
          }
        }
        append('"')
      }

  private fun fail(message: String) {
    nativeLocationResult("error", message)
  }
}
