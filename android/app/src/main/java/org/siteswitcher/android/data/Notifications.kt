package org.siteswitcher.android.data

import android.Manifest
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.content.ContextCompat
import org.siteswitcher.android.MainActivity
import org.siteswitcher.android.R
import org.siteswitcher.android.ui.AppLang
import org.siteswitcher.android.ui.UiLocale

/**
 * Posts lightweight Android notifications when a background or non-active Site account
 * finishes generating a reply or needs tool permission approval.
 */
object SiteNotificationHelper {
    const val CHANNEL_ID = "site_status_alerts"
    const val EXTRA_ACCOUNT_ID = "extra_account_id"

    fun ensureChannel(context: Context, locale: UiLocale) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as? NotificationManager ?: return
        val name = AppLang.tr(locale, "Site 回复完成与权限提醒", "Site Task & Approval Alerts", "Site 응답 및 권한 승인 알림", "Уведомления о задачах и одобрении Site")
        val desc = AppLang.tr(
            locale,
            "后台 Site 账号回答完成或需要批准工具权限时发送提醒",
            "Notifies when a Site account finishes responding or needs tool approval.",
            "Site 계정의 응답이 완료되거나 도구 권한 승인이 필요할 때 알립니다.",
            "Уведомляет, когда фоновый аккаунт Site завершил ответ или требует одобрения инструмента.",
        )
        val ch = NotificationChannel(CHANNEL_ID, name, NotificationManager.IMPORTANCE_DEFAULT).apply {
            description = desc
        }
        nm.createNotificationChannel(ch)
    }

    fun hasNotificationPermission(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) return true
        return ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.POST_NOTIFICATIONS,
        ) == PackageManager.PERMISSION_GRANTED
    }

    fun notifyAccountEvent(
        context: Context,
        accountId: String,
        alias: String,
        isApproval: Boolean,
        locale: UiLocale,
    ) {
        if (!hasNotificationPermission(context)) return
        ensureChannel(context, locale)
        val title = if (isApproval) {
            AppLang.tr(locale, "「$alias」等待批准工具权限", "$alias needs permission approval", "「$alias」 권한 승인 필요", "«$alias» ожидает одобрения инструмента")
        } else {
            AppLang.tr(locale, "「$alias」已回复完成", "$alias finished replying", "「$alias」 응답 완료", "«$alias» завершил ответ")
        }
        val body = if (isApproval) {
            AppLang.tr(locale, "点击直达该账号查看并确认授权", "Tap to open SiteSwitcher and review the request.", "눌러서 SiteSwitcher를 열고 권한 요청을 확인하세요.", "Нажмите, чтобы открыть SiteSwitcher и проверить запрос.")
        } else {
            AppLang.tr(locale, "点击直接切回该账号查看最新回复", "Tap to return to this account's conversation.", "눌러서 해당 계정의 대화로 돌아가 최신 응답을 확인하세요.", "Нажмите, чтобы перейти к диалогу этого аккаунта.")
        }
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(EXTRA_ACCOUNT_ID, accountId)
        }
        val reqCode = (accountId.hashCode() and 0x7FFFFFFF)
        val piFlags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        val pendingIntent = PendingIntent.getActivity(context, reqCode, intent, piFlags)

        val notif = NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_site)
            .setContentTitle(title)
            .setContentText(body)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_DEFAULT)
            .setContentIntent(pendingIntent)
            .build()

        try {
            NotificationManagerCompat.from(context).notify(reqCode, notif)
        } catch (_: SecurityException) {
            // Permission revoked at runtime
        }
    }
}
