package io.github.localdesktop;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ComponentName;
import android.content.DialogInterface;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Bundle;
import android.provider.Settings;
import android.view.InputDevice;
import android.view.Window;
import android.view.WindowManager;

import java.lang.reflect.Method;

public final class KeyboardShortcutsPrompt {
    /**
     * Since Android 16 QPR2 a window gets all keys if it wants to, and nobody has to be asked. The
     * SDK we build with may not know it yet.
     */
    static final Method CAPTURE = findCapture();

    private KeyboardShortcutsPrompt() {}

    private static Method findCapture() {
        try {
            return WindowManager.LayoutParams.class.getMethod("setKeyboardCaptureEnabled", boolean.class);
        } catch (NoSuchMethodException e) {
            return null;
        }
    }

    static void capture(Window window) {
        if (CAPTURE == null) {
            return;
        }
        WindowManager.LayoutParams attributes = window.getAttributes();
        try {
            CAPTURE.invoke(attributes, true);
        } catch (ReflectiveOperationException e) {
            return;
        }
        window.setAttributes(attributes);
    }

    /** Asks only once, unless the user `wants` it: then it is about turning it off too. */
    public static void show(final Activity activity, final boolean wants) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (CAPTURE != null) {
                    return;
                }
                SharedPreferences prefs =
                    activity.getSharedPreferences("keyboard_shortcuts", Activity.MODE_PRIVATE);
                boolean enabled = isServiceEnabled(activity);
                if (wants && enabled) {
                    activity.startActivity(accessibilitySettings(activity));
                } else if (wants || !enabled && hasPhysicalKeyboard() && !prefs.getBoolean("answered", false)) {
                    prefs.edit().putBoolean("answered", true).apply();
                    ask(activity);
                }
            }
        });
    }

    private static void ask(final Activity activity) {
        CharSequence app = activity.getApplicationInfo().loadLabel(activity.getPackageManager());
        new AlertDialog.Builder(activity, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle("Use Alt+Tab on the desktop?")
            .setMessage("Turn on " + app + " in Android's accessibility settings: it then gets all keys you "
                + "press, uses them only on the desktop, and never stores or sends them.")
            .setCancelable(false)
            .setPositiveButton("Turn on", new DialogInterface.OnClickListener() {
                @Override
                public void onClick(DialogInterface dialog, int which) {
                    activity.startActivity(accessibilitySettings(activity));
                }
            })
            .setNegativeButton("Not now", null)
            .show();
    }

    /** Unlike the configuration, this already knows about a keyboard that just connected. */
    private static boolean hasPhysicalKeyboard() {
        for (int id : InputDevice.getDeviceIds()) {
            if (isKeyboard(InputDevice.getDevice(id))) {
                return true;
            }
        }
        return false;
    }

    static boolean isKeyboard(InputDevice device) {
        return device != null && !device.isVirtual()
                && device.getKeyboardType() == InputDevice.KEYBOARD_TYPE_ALPHABETIC;
    }

    /**
     * Android's accessibility settings, asked to highlight our service. Apps cannot open the
     * service's own page; Settings apps that don't know the highlight extras just ignore them.
     */
    private static Intent accessibilitySettings(Activity activity) {
        String key = new ComponentName(activity, KeyboardAccessibilityService.class).flattenToString();
        Bundle args = new Bundle();
        args.putString(":settings:fragment_args_key", key);
        return new Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
            .putExtra(":settings:fragment_args_key", key)
            .putExtra(":settings:show_fragment_args", args);
    }

    static boolean isServiceEnabled(Activity activity) {
        String enabled = Settings.Secure.getString(
            activity.getContentResolver(), Settings.Secure.ENABLED_ACCESSIBILITY_SERVICES);
        String service = new ComponentName(activity, KeyboardAccessibilityService.class).flattenToString();
        return enabled != null && enabled.contains(service);
    }
}
