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

/**
 * Foreground service ({@code connectedDevice}) that keeps the Wireless Display HTTP/WebRTC server,
 * Wayland compositor, hardware encoder, and PipeWire audio alive while the user switches to other
 * Android apps on the phone.
 */
public final class WirelessDisplayService extends Service {
    private static final String TAG = "WirelessDisplayService";
    private static final String CHANNEL_ID = "wireless_display";
    private static final int NOTIFICATION_ID = 36301;

    static final String ACTION_UPDATE = "io.github.localdesktop.WIRELESS_SERVICE_UPDATE";
    static final String ACTION_STOP = "io.github.localdesktop.WIRELESS_SERVICE_STOP";
    static final String ACTION_SHOW_PAIRING = "io.github.localdesktop.WIRELESS_SERVICE_SHOW_PAIRING";

    static final String EXTRA_URL = "url";
    static final String EXTRA_PIN = "pin";
    static final String EXTRA_CONNECTED = "connected";
    static final String EXTRA_WIDTH = "width";
    static final String EXTRA_HEIGHT = "height";
    static final String EXTRA_AUDIO = "audio";

    private static final Object SERVICE_LOCK = new Object();
    private static boolean pendingForegroundStart;
    private static boolean stopRequested;
    private static WirelessDisplayService activeInstance;

    private WifiManager.WifiLock wifiLock;

    static void update(Context context, String url, String pin, boolean connected,
                       int width, int height, boolean audio) {
        Intent intent = new Intent(context, WirelessDisplayService.class);
        intent.setAction(ACTION_UPDATE);
        intent.putExtra(EXTRA_URL, url);
        intent.putExtra(EXTRA_PIN, pin);
        intent.putExtra(EXTRA_CONNECTED, connected);
        intent.putExtra(EXTRA_WIDTH, width);
        intent.putExtra(EXTRA_HEIGHT, height);
        intent.putExtra(EXTRA_AUDIO, audio);
        synchronized (SERVICE_LOCK) {
            stopRequested = false;
            if (Build.VERSION.SDK_INT >= 26 && activeInstance == null) {
                pendingForegroundStart = true;
            }
        }
        try {
            if (Build.VERSION.SDK_INT >= 26) {
                context.startForegroundService(intent);
            } else {
                context.startService(intent);
            }
        } catch (Throwable t) {
            synchronized (SERVICE_LOCK) {
                pendingForegroundStart = false;
            }
            Log.w(TAG, "Failed to start/update foreground service", t);
        }
    }

    static void stopService(Context context) {
        WirelessDisplayService instance;
        boolean waitForStart;
        synchronized (SERVICE_LOCK) {
            stopRequested = true;
            instance = activeInstance;
            waitForStart = pendingForegroundStart;
        }
        if (instance != null) {
            // Stop cleanly from inside the service rather than racing an external stopService().
            instance.releaseWifiLock();
            instance.stopForegroundCompat();
            instance.stopSelf();
            return;
        }
        if (waitForStart) {
            // startForegroundService() is in flight: let onStartCommand() call startForeground()
            // first so Android 12+ never raises ForegroundServiceDidNotStartInTimeException.
            return;
        }
        try {
            context.stopService(new Intent(context, WirelessDisplayService.class));
        } catch (Throwable t) {
            Log.w(TAG, "Failed to stop foreground service", t);
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        String action = intent != null ? intent.getAction() : null;
        if (ACTION_SHOW_PAIRING.equals(action)) {
            WirelessDisplay.bringToFrontAndShowPairing(this);
            return START_NOT_STICKY;
        }

        String url = intent != null ? intent.getStringExtra(EXTRA_URL) : "";
        String pin = intent != null ? intent.getStringExtra(EXTRA_PIN) : "";
        boolean connected = intent != null && intent.getBooleanExtra(EXTRA_CONNECTED, false);
        int width = intent != null ? intent.getIntExtra(EXTRA_WIDTH, 0) : 0;
        int height = intent != null ? intent.getIntExtra(EXTRA_HEIGHT, 0) : 0;
        boolean audio = intent != null && intent.getBooleanExtra(EXTRA_AUDIO, false);

        // Always fulfill startForeground() when started via startForegroundService(), even if a
        // stop was requested while the start intent was queued.
        Notification notification = buildNotification(url, pin, connected, width, height, audio);
        try {
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(
                        NOTIFICATION_ID,
                        notification,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
            } else {
                startForeground(NOTIFICATION_ID, notification);
            }
        } catch (Throwable t) {
            Log.w(TAG, "startForeground failed", t);
        }

        boolean shouldStopNow;
        synchronized (SERVICE_LOCK) {
            pendingForegroundStart = false;
            activeInstance = this;
            shouldStopNow = stopRequested || ACTION_STOP.equals(action);
        }

        if (ACTION_STOP.equals(action)) {
            WirelessDisplay.stopFromUi(this);
        }

        if (shouldStopNow || !WirelessDisplay.isRunning()) {
            releaseWifiLock();
            stopForegroundCompat();
            stopSelf();
            return START_NOT_STICKY;
        }

        if (connected) {
            acquireWifiLock();
        } else {
            releaseWifiLock();
        }

        return START_NOT_STICKY;
    }

    @Override
    public void onDestroy() {
        synchronized (SERVICE_LOCK) {
            if (activeInstance == this) {
                activeInstance = null;
            }
            pendingForegroundStart = false;
        }
        releaseWifiLock();
        super.onDestroy();
    }

    private void stopForegroundCompat() {
        stopForeground(STOP_FOREGROUND_REMOVE);
    }

    private Notification buildNotification(String url, String pin, boolean connected,
                                           int width, int height, boolean audio) {
        ensureChannel();
        Notification.Builder builder = Build.VERSION.SDK_INT >= 26
                ? new Notification.Builder(this, CHANNEL_ID)
                : new Notification.Builder(this);

        String title = connected
                ? "Wireless display connected"
                : "Wireless display ready";
        String text;
        if (connected) {
            String res = (width > 0 && height > 0) ? (width + "×" + height) : "Active";
            text = res + (audio ? " • Video + Audio" : " • Video") + " • Tap for pairing";
        } else if (url != null && !url.isEmpty()) {
            text = "Open " + url + " • PIN " + pin;
        } else {
            text = "PIN " + pin + " • Connect Wi-Fi or hotspot";
        }

        int piFlags = PendingIntent.FLAG_UPDATE_CURRENT;
        if (Build.VERSION.SDK_INT >= 23) {
            piFlags |= PendingIntent.FLAG_IMMUTABLE;
        }

        Intent showIntent = new Intent(this, WirelessDisplayService.class);
        showIntent.setAction(ACTION_SHOW_PAIRING);
        PendingIntent showPi = PendingIntent.getService(this, 1, showIntent, piFlags);

        Intent stopIntent = new Intent(this, WirelessDisplayService.class);
        stopIntent.setAction(ACTION_STOP);
        PendingIntent stopPi = PendingIntent.getService(this, 2, stopIntent, piFlags);

        int icon = getApplicationInfo().icon;
        builder.setSmallIcon(icon != 0 ? icon : android.R.drawable.stat_sys_data_bluetooth)
                .setContentTitle(title)
                .setContentText(text)
                .setStyle(new Notification.BigTextStyle().bigText(text))
                .setOngoing(true)
                .setContentIntent(showPi)
                .addAction(new Notification.Action.Builder((Icon) null, "Pairing & QR", showPi).build())
                .addAction(new Notification.Action.Builder((Icon) null, "Stop", stopPi).build());

        return builder.build();
    }

    private void ensureChannel() {
        if (Build.VERSION.SDK_INT < 26) {
            return;
        }
        NotificationManager nm = (NotificationManager) getSystemService(Context.NOTIFICATION_SERVICE);
        if (nm == null || nm.getNotificationChannel(CHANNEL_ID) != null) {
            return;
        }
        NotificationChannel channel = new NotificationChannel(
                CHANNEL_ID,
                "Wireless display",
                NotificationManager.IMPORTANCE_LOW);
        channel.setDescription("Shows the local URL and pairing PIN while Wireless Display is active.");
        channel.setShowBadge(false);
        nm.createNotificationChannel(channel);
    }

    @SuppressWarnings("deprecation")
    private synchronized void acquireWifiLock() {
        if (wifiLock != null && wifiLock.isHeld()) {
            return;
        }
        try {
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(Context.WIFI_SERVICE);
            if (wm == null) {
                return;
            }
            int mode = Build.VERSION.SDK_INT >= 29
                    ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                    : WifiManager.WIFI_MODE_FULL_HIGH_PERF;
            wifiLock = wm.createWifiLock(mode, "LocalDesktop:WirelessDisplay");
            wifiLock.setReferenceCounted(false);
            wifiLock.acquire();
        } catch (Throwable t) {
            Log.d(TAG, "Unable to acquire low-latency Wi-Fi lock", t);
        }
    }

    private synchronized void releaseWifiLock() {
        if (wifiLock != null) {
            try {
                if (wifiLock.isHeld()) {
                    wifiLock.release();
                }
            } catch (Throwable ignored) {}
            wifiLock = null;
        }
    }
}
