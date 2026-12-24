package io.github.localdesktop;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.graphics.drawable.Icon;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.util.Log;

import java.util.List;

/**
 * Foreground service ({@code connectedDevice}) that keeps the Wireless Display HTTP/WebRTC server,
 * Wayland compositor, hardware encoder, and sound alive while the user switches to other
 * Android apps on the phone.
 */
public final class WirelessDisplayService extends Service {
    private static final String TAG = "WirelessDisplayService";
    private static final String CHANNEL_ID = "wireless_display";
    private static final int NOTIFICATION_ID = 36301;
    private static final String ACTION_STOP = "io.github.localdesktop.WIRELESS_SERVICE_STOP";

    private static WirelessDisplayService activeInstance;

    private WifiManager.WifiLock wifiLock;

    /** Start, update or end it, after the wireless display changed. */
    static void update(Context context) {
        if (activeInstance != null) {
            activeInstance.refresh();
            return;
        }
        if (!WirelessDisplay.running) {
            return;
        }
        Intent intent = new Intent(context, WirelessDisplayService.class);
        try {
            if (Build.VERSION.SDK_INT >= 26) {
                context.startForegroundService(intent);
            } else {
                context.startService(intent);
            }
        } catch (IllegalStateException e) {
            Log.w(TAG, "Android doesn't let us start in the background", e);
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        activeInstance = this;
        if (ACTION_STOP.equals(intent.getAction())) {
            WirelessDisplay.nativeStop();
        }
        refresh();
        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        end();
        super.onDestroy();
    }

    private void refresh() {
        // First, even if there is nothing left to do: Android ends apps that start a foreground
        // service without this.
        if (Build.VERSION.SDK_INT >= 29) {
            startForeground(NOTIFICATION_ID, buildNotification(),
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
        } else {
            startForeground(NOTIFICATION_ID, buildNotification());
        }
        if (WirelessDisplay.running) {
            holdWifi(WirelessDisplay.clientConnected);
        } else {
            end();
        }
    }

    private void end() {
        if (activeInstance == this) {
            activeInstance = null;
        }
        holdWifi(false);
        stopForeground(STOP_FOREGROUND_REMOVE);
        stopSelf();
    }

    private Notification buildNotification() {
        Notification.Builder builder;
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationChannel channel = new NotificationChannel(
                    CHANNEL_ID, "Wireless display", NotificationManager.IMPORTANCE_LOW);
            channel.setShowBadge(false);
            getSystemService(NotificationManager.class).createNotificationChannel(channel);
            builder = new Notification.Builder(this, CHANNEL_ID);
        } else {
            builder = new Notification.Builder(this);
        }

        String text;
        if (WirelessDisplay.clientConnected) {
            text = WirelessDisplay.streamSize() + (WirelessDisplay.audioActive ? " • Video + Audio" : " • Video");
        } else {
            List<String> urls = WirelessDisplay.urls();
            text = urls.isEmpty()
                    ? "PIN " + WirelessDisplay.pairingPin + " • Connect Wi-Fi or hotspot"
                    : "Open " + urls.get(0) + " • PIN " + WirelessDisplay.pairingPin;
        }

        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        Intent stop = new Intent(this, WirelessDisplayService.class).setAction(ACTION_STOP);
        PendingIntent stopPi = PendingIntent.getService(this, 0, stop, PendingIntent.FLAG_IMMUTABLE);
        return builder.setSmallIcon(getApplicationInfo().icon)
                .setContentTitle(WirelessDisplay.clientConnected
                        ? "Wireless display connected" : "Wireless display ready")
                .setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .setOngoing(true)
                .setContentIntent(PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE))
                .addAction(new Notification.Action.Builder((Icon) null, "Stop", stopPi).build())
                .build();
    }

    @SuppressWarnings("deprecation")
    private void holdWifi(boolean hold) {
        if (hold == (wifiLock != null)) {
            return;
        }
        if (!hold) {
            wifiLock.release();
            wifiLock = null;
            return;
        }
        WifiManager wifi = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
        if (wifi != null) {
            wifiLock = wifi.createWifiLock(Build.VERSION.SDK_INT >= 29
                    ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                    : WifiManager.WIFI_MODE_FULL_HIGH_PERF, "LocalDesktop:WirelessDisplay");
            wifiLock.acquire();
        }
    }
}
