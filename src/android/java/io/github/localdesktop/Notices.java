package io.github.localdesktop;

import android.app.Activity;
import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.os.Build;
import android.service.notification.StatusBarNotification;

import java.util.UUID;

/** Notifications of Linux apps, for Android to show while nobody sees the desktop. */
final class Notices {
    private static final String TAG = "linux";

    /** Where the intent has the id. No other app knows, so none can click on something. */
    static final String ID = UUID.randomUUID().toString();

    private Notices() {}

    /** The bear alone: Android fills the icon of the app with one color, and only a disc is left. */
    static int icon(Context context) {
        return context.getResources()
                .getIdentifier("ic_launcher_foreground", "mipmap", context.getPackageName());
    }

    static void show(Activity activity, int id, String app, String title, String body) {
        NotificationManager manager = activity.getSystemService(NotificationManager.class);
        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= 26) {
            manager.createNotificationChannel(new NotificationChannel(
                    TAG, "Linux apps", NotificationManager.IMPORTANCE_DEFAULT));
            builder = new Notification.Builder(activity, TAG);
        } else {
            builder = new Notification.Builder(activity);
        }
        Intent click = new Intent(Intent.ACTION_MAIN)
                .setClass(activity, BridgeActivity.class)
                .putExtra(ID, id);
        int flags = PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT;
        manager.notify(TAG, id, builder.setSmallIcon(icon(activity))
                .setSubText(app)
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(new Notification.BigTextStyle().bigText(body))
                .setContentIntent(PendingIntent.getActivity(activity, id, click, flags))
                .setAutoCancel(true)
                .build());
    }

    static void hide(Activity activity, int id) {
        activity.getSystemService(NotificationManager.class).cancel(TAG, id);
    }

    /** They are on the desktop too. */
    static void clear(Activity activity) {
        NotificationManager manager = activity.getSystemService(NotificationManager.class);
        for (StatusBarNotification it : manager.getActiveNotifications()) {
            if (TAG.equals(it.getTag())) {
                manager.cancel(TAG, it.getId());
            }
        }
    }
}
