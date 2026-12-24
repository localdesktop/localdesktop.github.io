package io.github.localdesktop;

import android.Manifest;
import android.app.Activity;
import android.app.NotificationManager;
import android.content.ActivityNotFoundException;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageManager;
import android.hardware.usb.UsbManager;
import android.icu.util.ULocale;
import android.media.MediaRouter2;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.os.storage.StorageManager;
import android.os.storage.StorageVolume;
import android.provider.Settings;
import android.text.TextUtils;
import android.view.InputDevice;
import android.view.KeyCharacterMap;
import android.view.KeyEvent;

import java.io.File;
import java.net.InetAddress;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** What Linux can use of Android once the user agrees: see {@code Bridge} in {@code bridges.rs}. */
final class Bridges {
    /** The pages where the user lets us use Android's files. */
    static final String FILES = Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION
            + " " + Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION
            + " " + Settings.ACTION_APPLICATION_DETAILS_SETTINGS;

    private static boolean watches;
    private static boolean watchesNetwork;
    /** When Linux needed something that Android asked the user about. */
    private static long needed;

    private Bridges() {}

    /**
     * The state of each of these bridges, some letters of the keyboard, and the folder and name of
     * each SD card and USB stick, with null characters in between.
     */
    static String read(Activity activity, String bridges) {
        List<String> list = new ArrayList<>();
        for (String bridge : bridges.split(" ")) {
            list.add(String.valueOf(state(activity, bridge)));
        }
        list.add(keyboardLetters());
        addVolumes(activity, list);
        return TextUtils.join("\0", list);
    }

    /** What the first real keyboard types next to L, next to P, and with Shift on the 3. */
    private static String keyboardLetters() {
        StringBuilder letters = new StringBuilder();
        for (int id : InputDevice.getDeviceIds()) {
            InputDevice device = InputDevice.getDevice(id);
            if (Build.VERSION.SDK_INT < 33 || !KeyboardShortcutsPrompt.isKeyboard(device)) {
                continue;
            }
            for (int[] key : new int[][] {{KeyEvent.KEYCODE_SEMICOLON, 0},
                    {KeyEvent.KEYCODE_LEFT_BRACKET, 0}, {KeyEvent.KEYCODE_3, KeyEvent.META_SHIFT_ON}}) {
                int code = device.getKeyCodeForKeyLocation(key[0]);
                int letter = device.getKeyCharacterMap().get(code, key[1]);
                letters.appendCodePoint(
                        letter == 0 ? ' ' : letter & KeyCharacterMap.COMBINING_ACCENT_MASK);
            }
            break;
        }
        return letters.toString();
    }

    /** What Android asks the user for. Null if it has a page of its settings for that instead. */
    private static String permission(String bridge) {
        switch (bridge) {
            case "Microphone":
                return Manifest.permission.RECORD_AUDIO;
            case "Camera":
                return Manifest.permission.CAMERA;
            case "Notify":
                return Build.VERSION.SDK_INT >= 33 ? Manifest.permission.POST_NOTIFICATIONS : null;
            case "Files":
                return Build.VERSION.SDK_INT < 30
                        ? Manifest.permission.WRITE_EXTERNAL_STORAGE
                        : null;
            default:
                return null;
        }
    }

    /** 1 if it is on, 0 if it is off, and -1 if there is nothing to choose. */
    static int state(Activity activity, String bridge) {
        PackageManager has = activity.getPackageManager();
        String permission = permission(bridge);
        boolean on;
        if (bridge.equals("Microphone") && !has.hasSystemFeature(PackageManager.FEATURE_MICROPHONE)
                || bridge.equals("Camera")
                        && !has.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
                || bridge.equals("Keyboard") && KeyboardShortcutsPrompt.CAPTURE != null) {
            return -1;
        } else if (permission != null) {
            on = activity.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED;
        } else if (bridge.equals("Files")) {
            on = Environment.isExternalStorageManager();
        } else if (bridge.equals("Notify")) {
            on = activity.getSystemService(NotificationManager.class).areNotificationsEnabled();
        } else {
            on = KeyboardShortcutsPrompt.isServiceEnabled(activity);
        }
        return on ? 1 : 0;
    }

    /** Lets the user turn it on, or off again. */
    static void ask(Activity activity, String bridge) {
        String permission = permission(bridge);
        if (permission != null && state(activity, bridge) != 1) {
            BridgeActivity.ask(activity, permission);
        } else if (bridge.equals("Files")) {
            open(activity, FILES);
        } else if (bridge.equals("Keyboard")) {
            KeyboardShortcutsPrompt.show(activity, true);
        } else {
            open(activity, (bridge.equals("Notify") ? Settings.ACTION_APP_NOTIFICATION_SETTINGS + " " : "")
                    + Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
        }
    }

    /**
     * A Linux program needs it now. Returns whether Android asks the user, which it doesn't while
     * another question is open. That one takes the focus a moment later.
     */
    static synchronized boolean need(Activity activity, String bridge) {
        long now = SystemClock.uptimeMillis();
        if (now - needed < 1000 || !ExternalDisplay.hasFocus(activity)) {
            return false;
        }
        needed = now;
        // Not `ask`: who said no twice would get Android's settings with every call.
        activity.requestPermissions(new String[] {permission(bridge)}, 0);
        return true;
    }

    /** Opens the first of these pages of Android that there is: see {@code Door}. */
    static void open(Activity activity, String pages) {
        Uri app = Uri.fromParts("package", activity.getPackageName(), null);
        for (String page : (pages + " " + Settings.ACTION_SETTINGS).split(" ")) {
            if (page.equals("output")) {
                if (Build.VERSION.SDK_INT >= 34
                        && MediaRouter2.getInstance(activity).showSystemOutputSwitcher()) {
                    return;
                }
                continue;
            }
            Intent intent = new Intent(page);
            if (page.equals(Intent.ACTION_APPLICATION_PREFERENCES)) {
                intent.setPackage(activity.getPackageName());
            }
            intent.putExtra(Settings.EXTRA_APP_PACKAGE, activity.getPackageName());
            // Some are about one app, and the others don't know what to do with it.
            for (Uri data : new Uri[] {app, null}) {
                try {
                    activity.startActivity(intent.setData(data));
                    return;
                } catch (ActivityNotFoundException | SecurityException e) {
                    // The next one.
                }
            }
        }
    }

    private static void addVolumes(Activity activity, List<String> list) {
        StorageManager storage = activity.getSystemService(StorageManager.class);
        for (StorageVolume volume : storage.getStorageVolumes()) {
            String state = volume.getState();
            if (volume.isPrimary() || !Environment.MEDIA_MOUNTED.equals(state)
                    && !Environment.MEDIA_MOUNTED_READ_ONLY.equals(state)) {
                continue;
            }
            File folder = Build.VERSION.SDK_INT >= 30
                    ? volume.getDirectory()
                    : new File("/storage", String.valueOf(volume.getUuid()));
            if (folder == null) {
                continue;
            }
            list.add(folder.getPath());
            list.add(volume.getDescription(activity));
        }
    }

    /**
     * What Linux may call Android's language: with its script and region, without the script, a
     * language of that region, and that language where most people speak it.
     */
    static String languages(Activity activity) {
        Locale first = activity.getResources().getConfiguration().getLocales().get(0);
        ULocale own = ULocale.forLocale(first);
        String region = "_" + own.getCountry();
        // Empty if it is the usual one there.
        String script = ULocale.minimizeSubtags(own).getDisplayScript(ULocale.ENGLISH);
        ULocale.Builder there = new ULocale.Builder().setRegion(own.getCountry());
        ULocale.Builder home = new ULocale.Builder().setLocale(own).setRegion("");
        return own.getLanguage() + region + "@" + script.toLowerCase(Locale.ROOT)
                + "," + own.getLanguage() + region
                + "," + ULocale.addLikelySubtags(there.build()).getLanguage() + region
                + "," + own.getLanguage() + "_" + ULocale.addLikelySubtags(home.build()).getCountry();
    }

    /** Tells Linux which name servers this network has, and each other one that follows. */
    static synchronized void watchNetwork(Activity activity) {
        if (watchesNetwork) {
            return;
        }
        watchesNetwork = true;
        System.loadLibrary("localdesktop");
        ConnectivityManager networks = activity.getSystemService(ConnectivityManager.class);
        networks.registerDefaultNetworkCallback(new ConnectivityManager.NetworkCallback() {
            @Override
            public void onLinkPropertiesChanged(Network network, LinkProperties link) {
                StringBuilder lines = new StringBuilder();
                for (InetAddress server : link.getDnsServers()) {
                    lines.append("nameserver ").append(server.getHostAddress()).append('\n');
                }
                // A VPN without its own uses those of the network below it.
                if (lines.length() == 0) {
                    return;
                }
                if (link.getDomains() != null) {
                    lines.append("search ").append(link.getDomains().replace(',', ' ')).append('\n');
                }
                nativeOnNetwork(lines.toString());
            }
        });
    }

    /** Tells when something changes that nobody clicked on. */
    static void watch(Activity activity) {
        watchNetwork(activity);
        nativeOnChanged();
        LinuxFiles.changed(activity);
        if (watches) {
            return;
        }
        watches = true;
        Controllers.watch(activity);
        IntentFilter volumes = new IntentFilter(Intent.ACTION_MEDIA_MOUNTED);
        volumes.addAction(Intent.ACTION_MEDIA_EJECT);
        volumes.addAction(Intent.ACTION_MEDIA_UNMOUNTED);
        volumes.addDataScheme("file");
        IntentFilter apps = new IntentFilter(Intent.ACTION_PACKAGE_ADDED);
        apps.addAction(Intent.ACTION_PACKAGE_REMOVED);
        apps.addDataScheme("package");
        IntentFilter others = new IntentFilter(Intent.ACTION_TIMEZONE_CHANGED);
        others.addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED);
        others.addAction(UsbManager.ACTION_USB_DEVICE_DETACHED);
        final Handler later = new Handler(Looper.getMainLooper());
        BroadcastReceiver receiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                nativeOnChanged();
                if (intent.hasExtra(UsbManager.EXTRA_DEVICE)) {
                    // Android mounts a stick soon after, and tells apps only of cards.
                    later.postDelayed(new Runnable() {
                        @Override
                        public void run() {
                            nativeOnChanged();
                        }
                    }, 5000);
                }
            }
        };
        for (IntentFilter filter : new IntentFilter[] {volumes, apps, others}) {
            activity.getApplicationContext().registerReceiver(receiver, filter);
        }
    }

    private static native void nativeOnChanged();

    private static native void nativeOnNetwork(String servers);
}
