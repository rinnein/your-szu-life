package `in`.rinne.your_szu_life

import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import androidx.core.content.FileProvider
import java.io.File

/** 把考试日程 `.ics` 交给系统日历应用导入。 */
object CalendarBridge {
  private const val MIME_TYPE = "text/calendar"

  /** 返回空字符串表示成功，否则是可直接展示的中文错误信息。 */
  @JvmStatic
  fun openIcs(context: Context, path: String): String {
    return try {
      val file = File(path)
      if (!file.isFile) return "日程文件不存在"

      val uri = FileProvider.getUriForFile(
        context,
        "${context.packageName}.fileprovider",
        file,
      )
      val view = Intent(Intent.ACTION_VIEW).apply {
        setDataAndType(uri, MIME_TYPE)
        addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        clipData = ClipData.newRawUri("calendar", uri)
      }
      val target = if (context.packageManager.queryIntentActivities(view, 0).isNotEmpty()) {
        Intent.createChooser(view, "添加到系统日历")
      } else {
        val share = Intent(Intent.ACTION_SEND).apply {
          type = MIME_TYPE
          putExtra(Intent.EXTRA_STREAM, uri)
          addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
          clipData = ClipData.newRawUri("calendar", uri)
        }
        Intent.createChooser(share, "分享考试日程")
      }
      target.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      target.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
      context.startActivity(target)
      ""
    } catch (error: ActivityNotFoundException) {
      "没有可用于打开日程的日历应用"
    } catch (error: Exception) {
      error.message ?: "无法打开系统日历"
    }
  }
}
